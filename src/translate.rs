//! Языковые модели Mozilla для перевода на компьютере и DeepL со своим ключом.
//!
//! Сам перевод моделями идёт в окне (ui/translator), письма никуда не отправляются.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::http;

const CATALOG: &str = "https://firefox.settings.services.mozilla.com/v1/buckets/main/collections/translations-models/records";
pub const FILES: &str = "https://firefox-settings-attachments.cdn.mozilla.net/";
const KINDS: &[&str] = &["model", "lex", "vocab", "srcvocab", "trgvocab"];
const WEEK: Duration = Duration::from_secs(7 * 24 * 3600);

/// Пара языков -> {"version", "files": {вид: {"url", "size", "hash"}}}
pub type Catalog = BTreeMap<String, Value>;

fn is_language(code: &str) -> bool {
    let letters = |s: &str, max| (2..=max).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic());
    match code.split_once('-') {
        Some((base, script)) => letters(base, 3) && letters(script, 4),
        None => letters(code, 3),
    }
}

/// Для каждой пары языков самая новая устойчивая версия.
pub fn pick_models(records: &[Value]) -> Catalog {
    let mut versions: BTreeMap<(String, Vec<u32>), (String, Value)> = BTreeMap::new();
    for record in records {
        let text = |key: &str| record[key].as_str().unwrap_or_default();
        let (version, kind, from, to) = (text("version"), text("fileType"), text("fromLang"), text("toLang"));
        // буква в версии (1.0a1) означает пробную сборку; коды языков станут именем папки
        let Some(order) = version.split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u32>>>() else { continue };
        let file = &record["attachment"];
        let (Some(location), Some(size), Some(hash)) =
            (file["location"].as_str(), file["size"].as_u64(), file["hash"].as_str()) else { continue };
        if !KINDS.contains(&kind) || !is_language(from) || !is_language(to) {
            continue;
        }
        let entry = versions.entry((format!("{from}-{to}"), order)).or_insert_with(|| (version.into(), json!({})));
        entry.1[kind] = json!({"url": format!("{FILES}{location}"), "size": size, "hash": hash});
    }
    let mut best = Catalog::new();
    for ((pair, _), (version, files)) in versions {
        let has = |kind: &str| files.get(kind).is_some();
        if has("model") && has("lex") && (has("vocab") || has("srcvocab") && has("trgvocab")) {
            best.insert(pair, json!({"version": version, "files": files})); // версии идут по возрастанию
        }
    }
    best
}

/// Прямых моделей мало, поэтому остальное идёт через английский.
pub fn route(source: &str, target: &str) -> Vec<String> {
    if source == target {
        vec![]
    } else if source == "en" || target == "en" {
        vec![format!("{source}-{target}")]
    } else {
        vec![format!("{source}-en"), format!("en-{target}")]
    }
}

fn size_of(model: &Value) -> u64 {
    model["files"].as_object().into_iter().flatten().filter_map(|(_, f)| f["size"].as_u64()).sum()
}

#[derive(Clone, Default, Debug)]
pub struct Progress {
    pub busy: bool,
    pub done: u64,
    pub total: u64,
    pub error: String,
}

type Open = Box<dyn Fn(&str) -> Result<Box<dyn Read>> + Send + Sync>;

fn open_url(url: &str) -> Result<Box<dyn Read>> {
    let response = http::request(url, &[], None)?;
    match response.status {
        200 => Ok(Box::new(response)),
        status => Err(Error::Io(format!("ошибка {status}"))),
    }
}

pub struct Models {
    pub folder: PathBuf,
    catalog: Mutex<Catalog>,
    progress: Mutex<Progress>,
    open: Open,
}

impl Models {
    pub fn new(folder: &Path) -> Models {
        Models::with(folder, Catalog::new(), Box::new(open_url))
    }

    fn with(folder: &Path, catalog: Catalog, open: Open) -> Models {
        let folder = folder.join("translate");
        let _ = std::fs::create_dir_all(&folder);
        Models { folder, catalog: Mutex::new(catalog), progress: Mutex::default(), open }
    }

    pub fn catalog(&self) -> Result<Catalog> {
        let mut known = self.catalog.lock().unwrap();
        if !known.is_empty() {
            return Ok(known.clone());
        }
        let path = self.folder.join("catalog.json");
        let saved: Catalog =
            std::fs::read(&path).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or_default();
        let age = std::fs::metadata(&path).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if !saved.is_empty() && age.is_some_and(|age| age < WEEK) {
            *known = saved;
            return Ok(known.clone());
        }
        match self.download_catalog() {
            Ok(fresh) => {
                let _ = std::fs::write(&path, serde_json::to_vec(&fresh).unwrap_or_default());
                *known = fresh;
            }
            Err(error) if saved.is_empty() => return Err(error),
            Err(_) => *known = saved, // без интернета сойдёт и старый список
        }
        Ok(known.clone())
    }

    fn download_catalog(&self) -> Result<Catalog> {
        let mut data = Vec::new();
        (self.open)(CATALOG)?.take(64 << 20).read_to_end(&mut data)?;
        let body: Value = serde_json::from_slice(&data).unwrap_or_default();
        let found = pick_models(body["data"].as_array().map_or(&[], |rows| rows));
        if found.is_empty() { Err(Error::Io("непонятный ответ сервера".into())) } else { Ok(found) }
    }

    /// Скачанная модель: имена файлов для окна.
    pub fn ready(&self, pair: &str) -> Option<Value> {
        serde_json::from_slice(&std::fs::read(self.folder.join(pair).join("ready.json")).ok()?).ok()
    }

    /// Что нужно для перевода и сколько осталось скачать.
    pub fn plan(&self, source: &str, target: &str) -> Result<Value> {
        let none = || Error::text("Для этой пары языков переводчика нет");
        if !is_language(source) || !is_language(target) {
            return Err(none());
        }
        let pairs = route(source, target);
        let mut size = 0;
        if pairs.iter().any(|p| self.ready(p).is_none()) {
            let catalog = self.catalog()?;
            for pair in pairs.iter().filter(|p| self.ready(p).is_none()) {
                size += size_of(catalog.get(pair).ok_or_else(none)?);
            }
        }
        let models: Vec<Value> = pairs.iter().map(|pair| {
            let (from, to) = pair.strip_suffix("-en").map_or_else(|| ("en", &pair[3..]), |from| (from, "en"));
            json!({"from": from, "to": to, "folder": pair, "files": self.ready(pair)})
        }).collect();
        Ok(json!({"ok": true, "size": size, "models": models}))
    }

    pub fn progress(&self) -> Progress {
        self.progress.lock().unwrap().clone()
    }

    /// В фоне; ход виден в progress.
    pub fn start_download(self: &Arc<Self>, source: &str, target: &str) {
        {
            let mut progress = self.progress.lock().unwrap();
            if progress.busy {
                return;
            }
            *progress = Progress { busy: true, ..Default::default() };
        }
        let (models, source, target) = (self.clone(), source.to_string(), target.to_string());
        std::thread::spawn(move || models.download(&source, &target));
    }

    fn download(&self, source: &str, target: &str) {
        let result = self.catalog().and_then(|catalog| {
            let missing: Vec<String> = route(source, target).into_iter().filter(|p| self.ready(p).is_none()).collect();
            let known: Vec<(&String, &Value)> = missing.iter().filter_map(|p| Some((p, catalog.get(p)?))).collect();
            self.progress.lock().unwrap().total = known.iter().map(|(_, model)| size_of(model)).sum();
            known.iter().try_for_each(|(pair, model)| self.fetch(pair, model))
        });
        let mut progress = self.progress.lock().unwrap();
        progress.busy = false;
        progress.error = match result {
            Ok(()) => String::new(),
            Err(Error::Text(text)) => text,
            Err(error) => format!("Не получилось скачать ({})", error.reason()),
        };
    }

    fn fetch(&self, pair: &str, model: &Value) -> Result<()> {
        let part = self.folder.join(format!("{pair}.part"));
        let _ = std::fs::remove_dir_all(&part);
        std::fs::create_dir_all(&part)?;
        let files = model["files"].as_object().ok_or(Error::Abort)?;
        for (kind, file) in files.iter().filter(|(kind, _)| KINDS.contains(&kind.as_str())) {
            let mut input = (self.open)(file["url"].as_str().unwrap_or_default())?;
            let mut out = std::fs::File::create(part.join(format!("{kind}.bin")))?;
            let mut digest = Sha256::new();
            let mut buffer = vec![0; 64 * 1024];
            loop {
                let count = input.read(&mut buffer)?;
                if count == 0 {
                    break;
                }
                digest.update(&buffer[..count]);
                out.write_all(&buffer[..count])?;
                self.progress.lock().unwrap().done += count as u64;
            }
            let hash: String = digest.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if Some(hash.as_str()) != file["hash"].as_str() {
                return Err(Error::text("Файл скачался с ошибкой, попробуйте ещё раз"));
            }
        }
        let vocabs: &[&str] = if files.contains_key("vocab") { &["vocab.bin"] } else { &["srcvocab.bin", "trgvocab.bin"] };
        let ready = json!({"model": "model.bin", "lex": "lex.bin", "vocabs": vocabs, "version": model["version"]});
        std::fs::write(part.join("ready.json"), ready.to_string())?;
        let target = self.folder.join(pair);
        let _ = std::fs::remove_dir_all(&target);
        Ok(std::fs::rename(part, target)?)
    }

    fn folders(&self) -> impl Iterator<Item = PathBuf> {
        std::fs::read_dir(&self.folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir())
    }

    pub fn size(&self) -> u64 {
        let files = self.folders().flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten());
        files.filter(|f| f.path().extension().is_some_and(|e| e == "bin")).filter_map(|f| Some(f.metadata().ok()?.len())).sum()
    }

    pub fn clear(&self) {
        self.folders().for_each(|dir| _ = std::fs::remove_dir_all(dir));
    }
}

// ---------------- DeepL (по желанию, со своим ключом) ----------------
fn deepl_base(key: &str) -> String {
    #[cfg(feature = "fake")]
    if let Ok(url) = std::env::var("CODECATCHER_DEEPL") {
        return url;
    }
    // ключи бесплатного тарифа кончаются на :fx и живут на другом адресе
    let host = if key.ends_with(":fx") { "api-free.deepl.com" } else { "api.deepl.com" };
    format!("https://{host}/v2")
}

fn deepl(key: &str, path: &str, body: Option<Value>) -> Result<Value> {
    if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Error::text("Это не похоже на ключ DeepL"));
    }
    let auth = format!("DeepL-Auth-Key {key}");
    let headers = [("Authorization", auth.as_str()), ("Content-Type", "application/json")];
    let body = body.map(|b| b.to_string());
    let silent = |_| Error::text("DeepL не отвечает, проверьте интернет");
    let response = http::request(&format!("{}/{path}", deepl_base(key)), &headers, body.as_ref().map(|b| b.as_bytes()));
    let response = response.map_err(silent)?;
    match response.status {
        200..=299 => response.json().map_err(silent),
        400 => Err(Error::text("DeepL не знает этот язык")),
        403 => Err(Error::text("DeepL не принял ключ")),
        429 => Err(Error::text("DeepL просит подождать, попробуйте чуть позже")),
        456 => Err(Error::text("На этот месяц лимит DeepL закончился")),
        status => Err(Error::text(format!("DeepL ответил ошибкой {status}"))),
    }
}

/// Проверить ключ: (использовано, всего) символов.
pub fn deepl_usage(key: &str) -> Result<(u64, u64)> {
    let usage = deepl(key, "usage", None)?;
    Ok((usage["character_count"].as_u64().unwrap_or(0), usage["character_limit"].as_u64().unwrap_or(0)))
}

pub fn deepl_translate(key: &str, texts: &Value, target: &str) -> Result<Vec<String>> {
    let language = match target {
        "en" => "EN-US".into(),
        "pt" => "PT-BR".into(),
        _ => target.to_uppercase(),
    };
    let result = deepl(key, "translate", Some(json!({"text": texts, "tag_handling": "html", "target_lang": language})))?;
    let rows = result["translations"].as_array().map_or(&[][..], |rows| rows);
    Ok(rows.iter().map(|row| row["text"].as_str().unwrap_or_default().to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sha(data: &[u8]) -> String {
        Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
    }

    fn records(from: &str, to: &str, version: &str) -> Vec<Value> {
        ["model", "lex", "vocab"].iter().map(|kind| json!({
            "fromLang": from, "toLang": to, "version": version, "fileType": kind,
            "attachment": {"location": format!("{from}{to}{version}{kind}"), "size": 4, "hash": sha(b"data")},
        })).collect()
    }

    fn models(name: &str, items: &[Value], data: &'static [u8]) -> Models {
        let folder = std::env::temp_dir().join(format!("codecatcher-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        Models::with(&folder, pick_models(items), Box::new(move |_| Ok(Box::new(data))))
    }

    #[test]
    fn newest_stable_version() {
        let items = [records("es", "en", "2.0"), records("es", "en", "10.0"), records("es", "en", "11.0a1"), records("..", "en", "1.0")];
        let best = pick_models(&items.concat());
        assert_eq!(best.keys().collect::<Vec<_>>(), ["es-en"]);
        assert_eq!(best["es-en"]["version"], "10.0");
        assert!(best["es-en"]["files"]["model"]["url"].as_str().unwrap().starts_with(FILES));
    }

    #[test]
    fn incomplete_model_is_ignored() {
        assert!(pick_models(&records("es", "en", "1.0")[..2]).is_empty());
    }

    #[test]
    fn route_goes_through_english() {
        assert_eq!(route("es", "ru"), ["es-en", "en-ru"]);
        assert_eq!(route("en", "ru"), ["en-ru"]);
        assert!(route("ru", "ru").is_empty());
    }

    #[test]
    fn download_then_ready() {
        let models = models("good", &[records("zh-Hans", "en", "1.0"), records("en", "ru", "1.0")].concat(), b"data");
        assert_eq!(models.plan("zh-Hans", "ru").unwrap()["size"], 24);
        assert!(models.plan("../x", "ru").is_err());
        models.download("zh-Hans", "ru");
        let plan = models.plan("zh-Hans", "ru").unwrap();
        assert_eq!((models.progress().error.as_str(), &plan["size"], models.size()), ("", &json!(0), 24));
        let pairs: Vec<_> = plan["models"].as_array().unwrap().iter().map(|m| (m["from"].clone(), m["to"].clone())).collect();
        assert_eq!(pairs, [(json!("zh-Hans"), json!("en")), (json!("en"), json!("ru"))]);
        models.clear();
        assert_eq!(models.size(), 0);
        let _ = std::fs::remove_dir_all(models.folder.parent().unwrap());
    }

    #[test]
    fn damaged_file_is_not_used() {
        let models = models("bad", &records("es", "en", "1.0"), b"bad!");
        models.download("es", "en");
        assert!(!models.progress().error.is_empty());
        assert!(models.ready("es-en").is_none());
        let _ = std::fs::remove_dir_all(models.folder.parent().unwrap());
    }
}
