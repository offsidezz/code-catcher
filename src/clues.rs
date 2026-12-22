//! Что программа узнаёт о письме: код с учётом правил человека, срок, ссылка для входа, похоже ли на обман.

use std::path::Path;
use std::sync::Mutex;
use std::time::SystemTime;

use regex::Regex;
use serde_json::{json, Value};

use crate::pattern::Pattern;
use crate::config::Settings;
use crate::extract::{clean, find_code, html_to_text};

fn list<'a>(settings: &'a Settings, key: &str) -> impl Iterator<Item = &'a Value> {
    settings.get(key).and_then(Value::as_array).into_iter().flatten()
}

/// Правило подходит отправителю: полный адрес, домен или часть имени.
pub fn fits(rule: &str, name: &str, address: &str) -> bool {
    let (rule, address) = (rule.trim().to_lowercase(), address.to_lowercase());
    if rule.is_empty() {
        return false;
    }
    if rule.contains('@') && !rule.starts_with('@') {
        return address == rule;
    }
    let domain = address.rsplit('@').next().unwrap_or_default();
    let wanted = rule.trim_start_matches('@');
    domain == wanted || domain.ends_with(&format!(".{wanted}")) || (!rule.contains(['.', '@']) && name.to_lowercase().contains(&rule))
}

/// Код из письма: сначала то, чему научил человек, потом дополнения, потом общий поиск.
pub fn code_of(settings: &Settings, addons: &[Value], name: &str, address: &str, subject: &str, body: &str) -> Option<String> {
    if list(settings, "not_codes").any(|rule| rule.as_str().is_some_and(|r| r.eq_ignore_ascii_case(address))) {
        return None;
    }
    let learned = list(settings, "learned").filter(|r| r["sender"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(address)));
    let extra = addons.iter().filter(|r| fits(r["from"].as_str().unwrap_or_default(), name, address));
    let text = format!("{}\n{}", clean(subject), clean(body));
    for rule in learned.chain(extra) {
        let Some(pattern) = rule["regex"].as_str().and_then(|r| regex::RegexBuilder::new(r).size_limit(4 << 20).build().ok()) else { continue };
        if let Some(code) = pattern.captures(&text).and_then(|c| c.get(1)).map(|m| m.as_str()) {
            if (3..=64).contains(&code.chars().count()) {
                return Some(code.to_string());
            }
        }
    }
    find_code(subject, body)
}

/// Запомнить, где в письме стоял код: слова перед ним и его вид.
pub fn learn(sender: &str, code: &str, text: &str) -> Option<Value> {
    let (text, code) = (clean(text), code.trim());
    let size = code.chars().count();
    let at = text.find(code).filter(|_| (3..=64).contains(&size) && !code.contains(char::is_whitespace))?;
    let line: String = text[..at].chars().rev().take(30).collect::<Vec<_>>().into_iter().rev().collect();
    // цифры перед кодом в следующем письме будут другими
    let words: Vec<String> = line.split_whitespace().rev().take_while(|w| !w.chars().any(|c| c.is_ascii_digit())).take(3)
        .map(regex::escape).collect::<Vec<_>>().into_iter().rev().collect();
    let has = |test: fn(char) -> bool| code.chars().any(test);
    let shape = if code.contains('-') {
        r"\S{3,64}?".to_string()
    } else if !has(|c| !c.is_ascii_digit()) {
        format!(r"\d{{{size}}}")
    } else if code.bytes().all(|b| b.is_ascii_digit() || b.is_ascii_uppercase()) {
        format!(r"[A-Z\d]{{{size}}}")
    } else {
        format!(r"\S{{{size}}}")
    };
    let before = if words.is_empty() { r"(?m)^\s*".to_string() } else { format!(r"{}\s*", words.join(r"\s+")) };
    Some(json!({"sender": sender.to_lowercase(), "regex": format!(r"{before}({shape})(?:\s|[.,;!)]|$)")}))
}

/// Сколько минут код живёт, если письмо об этом говорит.
pub fn minutes_of(text: &str) -> Option<u64> {
    static LIFE: Pattern = Pattern(concat!(
        r"(?i)(?:expire|valid|within|действ|истека|истеч|в течение|caduca|válid|vence|gültig|expir|valable|ważn|geçerli|дійсн)",
        r"[^.\n\d]{0,40}(\d{1,3})\s*(min|мин|хв|dk|dakika|hour|час|годин|hora|stunde|heure|saat|sec|сек)",
    ));
    let found = LIFE.get().captures(text)?;
    let number: u64 = found[1].parse().ok()?;
    let unit = found[2].to_lowercase();
    let minutes = match unit.as_str() {
        "min" | "мин" | "хв" | "dk" | "dakika" => number,
        "sec" | "сек" => number.div_ceil(60),
        _ => number * 60,
    };
    (1..=24 * 60).contains(&minutes).then_some(minutes)
}

/// Кнопка «Подтвердить вход» в письме без кода: (надпись, адрес).
pub fn confirm_link(subject: &str, html: &str) -> Option<(String, String)> {
    static LINK: Pattern = Pattern(r#"(?is)<a\b[^>]*?\bhref\s*=\s*["']([^"']+)["'][^>]*>(.*?)</a>"#);
    static WORDS: Pattern = Pattern(concat!(
        r"(?i)(confirm|verify|verif|activate|sign.?in|log.?in|magic link|it was me|подтверд|войти|вход|активир|это я|",
        r"підтверд|увійти|iniciar sesi|acceder|bestätig|anmeld|connexion|connecter|entrar|potwierdź|zaloguj|onayla|giriş|确认|登录|验证)",
    ));
    static OTHER: Pattern = Pattern(r"(?i)(unsubscribe|отпис|not me|wasn.?t me|не я|help|support|помощь|поддержк|policy|политик|заказ|order|delivery|purchase|payment|оплат)");
    if !WORDS.get().is_match(subject) || OTHER.get().is_match(subject) {
        return None;
    }
    LINK.get().captures_iter(html).take(200).find_map(|found| {
        let label = html_to_text(&found[2]).split_whitespace().collect::<Vec<_>>().join(" ");
        let url = htmlize::unescape(found[1].trim()).into_owned();
        let good = WORDS.get().is_match(&label) && !OTHER.get().is_match(&label) && label.chars().count() <= 60 && !label.contains("://");
        let safe = url.to_lowercase().starts_with("https://") && !url.contains(|c: char| c.is_whitespace() || c.is_control());
        (good && safe).then_some((label, url))
    })
}

pub fn host_of(url: &str) -> String {
    crate::http::parse_url(url).map(|u| u.host.to_lowercase()).unwrap_or_default()
}

// ---------------- обман ----------------
/// Имя сервиса -> его дополнительные домены (кроме имя.com и подобных).
const BRANDS: &[(&str, &[&str])] = &[
    ("steam", &["steampowered.com", "steamcommunity.com", "valvesoftware.com"]),
    ("google", &["googlemail.com", "youtube.com", "android.com", "withgoogle.com"]),
    ("apple", &["icloud.com", "itunes.com", "me.com"]),
    ("microsoft", &["office.com", "live.com", "outlook.com", "microsoftonline.com", "office365.com", "xbox.com", "onmicrosoft.com"]),
    ("paypal", &["paypal-communication.com"]),
    ("amazon", &["amazonses.com", "primevideo.com", "amazonaws.com"]),
    ("facebook", &["facebookmail.com", "meta.com", "fb.com"]),
    ("instagram", &["facebookmail.com", "meta.com"]),
    ("whatsapp", &["meta.com"]),
    ("telegram", &["telegram.org", "t.me"]),
    ("discord", &["discordapp.com"]),
    ("netflix", &[]), ("spotify", &[]), ("binance", &["binance.info"]), ("coinbase", &[]), ("ozon", &[]), ("wildberries", &["wb.ru"]),
    ("yandex", &["ya.ru", "yandex-team.ru"]), ("яндекс", &["yandex.ru", "ya.ru", "yandex.com", "yandex-team.ru"]),
    ("сбербанк", &["sberbank.ru", "sber.ru"]), ("sberbank", &["sber.ru"]), ("госуслуги", &["gosuslugi.ru"]), ("vk", &["vk.company", "vkontakte.ru"]),
    ("вконтакте", &["vk.com", "vk.ru"]), ("roblox", &[]), ("epic games", &["epicgames.com"]), ("github", &["githubapp.com"]), ("linkedin", &[]),
    ("mercadolibre", &["mercadolibre.com", "mercadolivre.com"]), ("twitch", &["twitch.tv"]), ("tiktok", &[]), ("dropbox", &["dropboxmail.com"]),
];
const ZONES: &[&str] = &[
    "com", "ru", "org", "net", "de", "fr", "es", "it", "pl", "nl", "ca", "in", "eu", "by", "kz", "ua", "tr", "br", "com.br", "com.tr", "com.ar",
    "com.mx", "com.au", "com.co", "com.ua", "co.uk", "co.jp", "cl", "uz",
];

fn belongs(domain: &str, brand: &str, extra: &[&str]) -> bool {
    let inside = |root: &str| domain == root || domain.ends_with(&format!(".{root}"));
    extra.iter().any(|d| inside(d)) || ZONES.iter().any(|zone| inside(&format!("{}.{zone}", brand.replace(' ', ""))))
}

/// Почему письму не стоит верить. None: ничего подозрительного.
pub fn warning_of(name: &str, address: &str, checks: &str) -> Option<String> {
    let domain = address.rsplit('@').next().unwrap_or_default().to_lowercase();
    // адрес рядом с именем в кавычках и сам адрес разные: «security@steam.com» <x@y.z>
    if let Some((_, fake)) = name.rsplit_once('@').filter(|(_, d)| d.contains('.')) {
        let fake = fake.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        if !fake.is_empty() && fake != domain && !domain.ends_with(&format!(".{fake}")) && !fake.ends_with(&format!(".{domain}")) {
            return Some(format!("Имя показывает {fake}, а письмо пришло с {domain}"));
        }
    }
    let words: Vec<String> = name.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
    let line = format!(" {} ", words.join(" "));
    for (brand, extra) in BRANDS {
        if line.contains(&format!(" {brand} ")) && !domain.is_empty() && !belongs(&domain, brand, extra) {
            return Some(format!("Письмо называет себя «{name}», но адрес чужой: {domain}"));
        }
    }
    if checks.to_lowercase().split([';', ' ']).any(|part| part.trim() == "dmarc=fail") {
        return Some(format!("Почта не подтвердила, что письмо отправил {domain}"));
    }
    None
}

// ---------------- дополнения ----------------
type Known = (Option<SystemTime>, usize, Vec<Value>);
static ADDONS: Mutex<Option<Known>> = Mutex::new(None);

/// Файлы *.json из папки addons: {"name", "author", "themes": [...], "codes": [{"from", "regex"}]}. Кода в них нет, только данные.
pub fn addons(folder: &Path) -> Vec<Value> {
    let folder = folder.join("addons");
    let files: Vec<_> = std::fs::read_dir(&folder).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))).take(100).collect();
    let newest = files.iter().filter_map(|p| p.metadata().ok()?.modified().ok()).max();
    let mut known = ADDONS.lock().unwrap();
    if let Some((time, count, ready)) = known.as_ref() {
        if *time == newest && *count == files.len() {
            return ready.clone();
        }
    }
    let mut ready: Vec<Value> = files.iter().map(|path| {
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let small = path.metadata().is_ok_and(|m| m.len() < 1 << 20);
        let data = std::fs::read(path).ok().filter(|_| small).and_then(|d| serde_json::from_slice::<Value>(&d).ok());
        match data.filter(Value::is_object) {
            Some(data) => {
                let broken = data["codes"].as_array().into_iter().flatten().any(|r| r["regex"].as_str().is_none_or(|r| Regex::new(r).is_err()));
                json!({"file": file, "name": data["name"].as_str().unwrap_or(&file), "author": data["author"].as_str().unwrap_or_default(),
                       "themes": data["themes"], "codes": data["codes"], "error": if broken { "Ошибка в правиле кода" } else { "" }})
            }
            None => json!({"file": file, "name": file, "author": "", "themes": [], "codes": [], "error": "Файл не читается"}),
        }
    }).collect();
    ready.sort_by_key(|a| a["file"].as_str().unwrap_or_default().to_string());
    *known = Some((newest, files.len(), ready.clone()));
    ready
}

/// Правила кодов из включённых дополнений.
pub fn addon_rules(folder: &Path, settings: &Settings) -> Vec<Value> {
    addons(folder).into_iter()
        .filter(|a| !list(settings, "addons_off").any(|off| *off == a["file"]))
        .flat_map(|a| a["codes"].as_array().cloned().unwrap_or_default()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::defaults;

    #[test]
    fn remembers_where_the_code_was() {
        let mut settings = defaults();
        let first = "Hola Ivan 22\nTu clave de hoy KX77Q\nGracias";
        assert_eq!(code_of(&settings, &[], "Shop", "a@shop.com", "Hola", first), None);
        settings["learned"] = json!([learn("A@shop.com", "KX77Q", first).unwrap()]);
        let second = "Hola Ivan 35\nTu clave de hoy ZP10M\nGracias";
        assert_eq!(code_of(&settings, &[], "Shop", "a@shop.com", "Hola", second).as_deref(), Some("ZP10M"));
        assert_eq!(code_of(&settings, &[], "Shop", "b@shop.com", "Hola", second), None);
        settings["not_codes"] = json!(["a@shop.com"]);
        assert_eq!(code_of(&settings, &[], "Shop", "a@shop.com", "Код", "Ваш код: 123456"), None);
        assert!(learn("a@b.c", "нет такого", first).is_none());
    }

    #[test]
    fn addon_rule_finds_code() {
        let rules = [json!({"from": "bank.com", "regex": r"Token (\w+)"}), json!({"from": "bank.com", "regex": "("})];
        assert_eq!(code_of(&defaults(), &rules, "Bank", "no-reply@mail.bank.com", "Hi", "Token abcXYZ").as_deref(), Some("abcXYZ"));
        assert_eq!(code_of(&defaults(), &rules, "Bank", "x@notbank.com", "Hi", "Token abcXYZ"), None);
    }

    #[test]
    fn code_life() {
        for (text, minutes) in [
            ("This code expires in 10 minutes", 10), ("Код действителен 5 минут", 5), ("Код действует в течение 1 часа", 60),
            ("valid for 90 seconds", 2), ("Der Code ist 15 Minuten gültig, gültig für 15 Minuten", 15), ("El código caduca en 30 minutos", 30),
        ] {
            assert_eq!(minutes_of(text), Some(minutes), "{text}");
        }
        assert_eq!(minutes_of("Ваш код: 123456"), None);
    }

    #[test]
    fn login_buttons() {
        let html = r#"<a href="https://x.com/help">Help</a><a class="b" href="https://x.com/go?a=1&amp;b=2"><b>Confirm sign-in</b></a>"#;
        assert_eq!(confirm_link("Confirm your sign-in", html), Some(("Confirm sign-in".into(), "https://x.com/go?a=1&b=2".into())));
        assert_eq!(confirm_link("Weekly news", html), None);
        assert_eq!(confirm_link("Confirm your sign-in", r#"<a href="javascript:x">Confirm</a><a href="http://x.com">Confirm</a>"#), None);
        assert!(confirm_link("Подтвердите вход", r#"<a href='https://x.ru/a'>Это я, войти</a>"#).is_some());
        assert!(confirm_link("Подтвердите вход", r#"<a href='https://x.ru/a'>Это не я</a>"#).is_none());
    }

    #[test]
    fn strangers_with_famous_names() {
        assert!(warning_of("Steam Support", "help@steam-guard.xyz", "").is_some());
        assert!(warning_of("Steam", "noreply@steampowered.com", "").is_none());
        assert!(warning_of("Amazon.es", "a@mail.amazon.es", "").is_none());
        assert!(warning_of("Google", "no-reply@accounts.google.com", "").is_none());
        assert!(warning_of("security@paypal.com", "x@evil.ru", "").is_some());
        assert!(warning_of("Стимул", "a@b.ru", "").is_none());
        assert!(warning_of("Иван", "a@b.ru", "mx; dkim=pass; dmarc=fail (p=none)").is_some());
        assert!(warning_of("Иван", "a@b.ru", "mx; dmarc=pass").is_none());
    }

    #[test]
    fn rule_targets() {
        assert!(fits("steam", "Steam Support", "a@x.com") && fits("x.com", "", "a@mail.x.com") && fits("a@x.com", "", "A@x.com"));
        assert!(!fits("x.com", "", "a@notx.com") && !fits("", "a", "a@x.com"));
    }
}
