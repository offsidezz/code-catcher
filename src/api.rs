//! Всё, что окно умеет просить: методы вызываются по имени из ui.js.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};

use crate::accounts::{self, forget_token, secret_of, AccountStore, Secret};
use base64::prelude::{Engine, BASE64_STANDARD};

use crate::browse::{role_name, Browser};
use crate::clues;
use crate::config::{self, flag, text};
use crate::error::{Error, Result};
use crate::feed::{put_error, Feed, Source};
use crate::ipc;
use crate::lang;
use crate::mail::{Mailbox, Rules};
use crate::providers::PROVIDERS;
use crate::store::{self, Cache};
use crate::translate::{deepl_translate, deepl_usage, Models};
use crate::util::{now, parallel, seal, unseal, write_atomic};
use crate::{ai, oauth, send, sys, update, vault};

/// «Все ящики»; «*работа»: ящики этой группы.
const EVERYONE: char = '*';

fn link(name: &str) -> Option<&'static str> {
    Some(match name {
        "gmail" => "https://myaccount.google.com/apppasswords",
        "mailru" => "https://account.mail.ru/user/2-step-auth/passwords/",
        "yandex" => "https://id.yandex.ru/security/app-passwords",
        "yahoo" => "https://login.yahoo.com/account/security",
        "icloud" => "https://account.apple.com/",
        "rambler" => "https://id.rambler.ru/",
        "azure" => "https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade",
        _ => return None,
    })
}

/// Вход Microsoft: номер попытки, код для браузера и сообщение.
#[derive(Default)]
struct Microsoft {
    number: u64,
    code: String,
    message: String,
}

pub struct Api {
    folder: PathBuf,
    accounts: AccountStore,
    pub models: Arc<Models>,
    feed: Mutex<Option<Arc<Mutex<Feed>>>>,
    feed_number: AtomicU64,
    settings: Mutex<()>,
    unsubscribe: Mutex<Value>,
    browsers: Mutex<HashMap<String, Arc<Browser>>>,
    microsoft: Mutex<Microsoft>,
    cache: Cache,
    /// Кто пишет: ящик и отправитель -> письма и способ отписки.
    senders: Mutex<HashMap<(String, String), (Vec<u32>, Value)>>,
    locked: AtomicBool,
    pub on_bye: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>>,
    /// Окно, над которым Windows Hello показывает свой вопрос.
    pub hwnd: AtomicIsize,
    /// Перекрасить заголовок окна.
    repaint: Box<dyn Fn() + Send + Sync>,
}

/// Список писем читает через обычные соединения окна.
struct MailSource {
    api: Arc<Api>,
    query: String,
    filter: String,
}

impl Source for MailSource {
    fn search(&self, address: &str, folder: &str) -> Result<Vec<u32>> {
        self.api.browser(address).search(folder, &self.query, &self.filter)
    }

    fn headers(&self, address: &str, folder: &str, uids: &[u32]) -> Result<Vec<Value>> {
        self.api.browser(address).headers(folder, uids)
    }
}

/// Аргументы вызова из JavaScript.
struct Args<'a>(&'a [Value]);

impl Args<'_> {
    fn text(&self, at: usize) -> String {
        match self.0.get(at) {
            Some(Value::String(text)) => text.clone(),
            None | Some(Value::Null) => String::new(),
            Some(other) => other.to_string(),
        }
    }

    fn flag(&self, at: usize) -> bool {
        self.0.get(at).and_then(Value::as_bool).unwrap_or(false)
    }

    fn number(&self, at: usize) -> u64 {
        self.0.get(at).and_then(Value::as_f64).unwrap_or(0.0) as u64
    }

    fn uids(&self, at: usize) -> Vec<u32> {
        let list = self.0.get(at).and_then(Value::as_array);
        list.into_iter().flatten().filter_map(|x| x.as_u64()?.try_into().ok()).collect()
    }
}

fn ok() -> Result<Value> {
    Ok(json!({"ok": true}))
}

fn fail(text: impl ToString) -> Value {
    json!({"ok": false, "error": lang::tr(&text.to_string())})
}

fn list_key(address: &str, folder: &str) -> String {
    format!("list|{address}|{folder}")
}

fn files_of(files: &Value) -> Result<Vec<(String, Vec<u8>)>> {
    files.as_array().into_iter().flatten().map(|file| {
        let data = BASE64_STANDARD.decode(file["data"].as_str().unwrap_or_default()).map_err(|_| Error::text("Файл повреждён"))?;
        Ok((file["name"].as_str().unwrap_or("file").to_string(), data))
    }).collect()
}

/// Вид файла по первым байтам, а не по имени: SVG и HTML сюда не попадут.
fn picture_kind(data: &[u8]) -> Option<&'static str> {
    Some(match data {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xFF, 0xD8, 0xFF, ..] => "image/jpeg",
        [b'G', b'I', b'F', b'8', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        [b'B', b'M', ..] => "image/bmp",
        [b'%', b'P', b'D', b'F', ..] => "application/pdf",
        _ => return None,
    })
}

impl Api {
    pub fn new(folder: &Path, repaint: impl Fn() + Send + Sync + 'static) -> Arc<Api> {
        Arc::new(Api {
            folder: folder.into(),
            accounts: AccountStore::new(folder.join("accounts.json")),
            models: Arc::new(Models::new(folder)),
            feed: Mutex::new(None),
            feed_number: AtomicU64::new(0),
            settings: Mutex::new(()),
            unsubscribe: Mutex::default(),
            browsers: Mutex::default(),
            microsoft: Mutex::default(),
            cache: Cache::new(folder),
            senders: Mutex::default(),
            locked: AtomicBool::new(text(&config::load(folder), "lock") != "none"),
            hwnd: AtomicIsize::new(0),
            on_bye: Default::default(),
            repaint: Box::new(repaint),
        })
    }

    pub fn call(self: &Arc<Self>, name: &str, args: &[Value]) -> Value {
        let a = Args(args);
        let free = ["lock_state", "unlock", "apply_title", "quit_app", "bye"].contains(&name);
        if !free && self.locked.load(Ordering::SeqCst) {
            return json!({"ok": false, "locked": true, "error": lang::tr("Программа заперта")});
        }
        let result = match name {
            // общее
            "state" => self.state(),
            "set_settings" => self.set_settings(args.first().unwrap_or(&Value::Null)),
            "copy" => {
                let done = sys::set_clipboard(&a.text(0));
                ipc::ask(&self.folder, json!({"command": "copied", "text": a.text(0)}));
                Ok(json!({"ok": done}))
            }
            "lock_state" => self.lock_state(),
            "unlock" => self.unlock(&a.text(0)),
            "lock_set" => self.lock_set(&a.text(0), &a.text(1), &a.text(2)),
            "not_code" => self.not_code(&a.text(0)),
            "was_code" => self.was_code(&a.text(0), &a.text(1), &a.text(2)),
            "addons_folder" => self.addons_folder(),
            "export" => self.export(&a.text(0)),
            "import" => self.import(&a.text(0), &a.text(1)),
            "update_check" => update::check(),
            "update_install" => self.update_install(),
            "check_now" => self.tell("check"),
            "test_popup" => self.tell("test_popup"),
            // окно закрыли, а недоделанное уже отправлено
            "bye" => {
                if let Some(leave) = self.on_bye.get() {
                    leave();
                }
                ok()
            }
            "quit_app" => {
                let api = self.clone();
                std::thread::spawn(move || api.tell("quit"));
                ok()
            }
            "open_link" => {
                link(&a.text(0)).map(sys::open_link);
                ok()
            }
            // ссылка из письма: только после подтверждения в окне и только веб или почта
            "open_url" => {
                sys::open_link(&a.text(0));
                ok()
            }
            "apply_title" => {
                (self.repaint)();
                ok()
            }
            // ящики
            "account_add" => self.account_add(&a.text(0), &a.text(1), &a.text(2)),
            "account_remove" => self.accounts.remove(&a.text(0)).and_then(|_| self.changed(&a.text(0))),
            "account_watch" => self.accounts.set_watch(&a.text(0), a.flag(1)).and_then(|_| self.tell("reload")),
            "account_set" => {
                let key = a.text(1);
                if !["name", "color", "group", "signature"].contains(&key.as_str()) {
                    return fail("Неизвестная команда");
                }
                self.accounts.set_extra(&a.text(0), &key, &a.text(2).chars().take(2000).collect::<String>()).and_then(|_| ok())
            }
            "microsoft_start" => self.microsoft_start(a.text(0).trim()),
            // почта
            "folders" => self.folders(&a.text(0)),
            "messages" => self.messages(&a.text(0), &a.text(1), &a.text(2), a.flag(3), a.number(4), &a.text(5)),
            "cached" => Ok(json!({"ok": true, "folders": self.cache.get(&format!("folders|{}", a.text(0))), "list": self.cache.get(&list_key(&a.text(0), &a.text(1)))})),
            "thread" => self.browser(&a.text(0)).thread(&a.text(1)).map(|items| json!({"ok": true, "items": items})),
            "read" => self.read(&a.text(0), &a.text(1), a.number(2) as u32),
            "send" => self.send(args.first().unwrap_or(&Value::Null)),
            "drafts" => Ok(json!({"ok": true, "items": self.drafts()})),
            "draft_open" => self.draft_path(&a.text(0), "bin").map(|path| {
                json!({"ok": true, "draft": store::load(&path), "files": store::load(&path.with_extension("files"))})
            }),
            "draft_save" => self.draft_save(args.first().unwrap_or(&Value::Null), args.get(1)),
            "draft_delete" => self.draft_delete(&a.text(0)),
            "view_file" => self.view_file(&a.text(0), &a.text(1), a.number(2) as u32, a.number(3) as usize),
            "snooze" => {
                ipc::ask(&self.folder, json!({"command": "snooze", "item": args.first()}));
                ok()
            }
            "unsnooze" => {
                ipc::ask(&self.folder, json!({"command": "unsnooze", "message_id": a.text(0)}));
                ok()
            }
            "senders" => self.list_senders(&a.text(0)),
            "senders_delete" => self.senders_delete(&a.text(0), &a.text(1)),
            "senders_unsubscribe" => self.senders_unsubscribe(&a.text(0), &a.text(1)),
            "move_folder" => self.browser(&a.text(0)).move_into(&a.text(1), &a.uids(2), &a.text(3)).and_then(|_| ok()),
            "ai_key" => self.ai_key(a.text(0).trim()),
            "summary" => self.summary(&a.text(0), &a.text(1)),
            "cache_clear" => {
                self.cache.clear();
                ok()
            }
            "unsubscribe" => self.send_unsubscribe(),
            "mark" => self.browser(&a.text(0)).mark(&a.text(1), &a.uids(2), &a.text(3), a.flag(4)).and_then(|_| ok()),
            "move" => match a.text(3).as_str() {
                role @ ("trash" | "junk" | "inbox") => {
                    self.browser(&a.text(0)).move_to(&a.text(1), &a.uids(2), role).and_then(|_| ok())
                }
                _ => Err(Error::text("Так переместить нельзя")),
            },
            "save_file" => self.save_file(&a.text(0), &a.text(1), a.number(2) as u32, a.number(3) as usize),
            // перевод
            "translate_languages" => self.translate_languages().map_err(no_languages),
            "translate_plan" => self.models.plan(&a.text(0), &a.text(1)).map_err(no_languages),
            "translate_download" => {
                self.models.start_download(&a.text(0), &a.text(1));
                ok()
            }
            "translate_progress" => {
                let p = self.models.progress();
                Ok(json!({"busy": p.busy, "done": p.done, "total": p.total, "error": p.error}))
            }
            "translate_size" => Ok(json!({"size": self.models.size()})),
            "translate_clear" => {
                self.models.clear();
                ok()
            }
            "deepl_key" => self.deepl_key(a.text(0).trim()),
            "deepl_translate" => self.deepl_translate(args.first().unwrap_or(&Value::Null), &a.text(1)),
            _ => Err(Error::text("Неизвестная команда")),
        };
        result.unwrap_or_else(fail)
    }

    fn agent(&self, command: &str) -> Option<Value> {
        ipc::ask(&self.folder, json!({"command": command}))
    }

    fn tell(&self, command: &str) -> Result<Value> {
        self.agent(command);
        ok()
    }

    // ---------------- общее ----------------
    fn state(&self) -> Result<Value> {
        let settings = config::load(&self.folder);
        let live = self.agent("state").unwrap_or_else(|| json!({"codes": [], "status": {}, "hotkey_ok": true}));
        let idle = if flag(&settings, "paused") {
            "Пауза"
        } else if text(&settings, "mode") == "manual" {
            "Проверка по клавише"
        } else {
            "Подключаюсь…"
        };
        let accounts: Vec<Value> = self.accounts.load()?.iter().map(|account| {
            let status = live["status"][account.address()].as_str().unwrap_or(idle);
            let status = if account.watch() { status } else { "Коды отключены" };
            json!({"address": account.address(), "status": status, "watch": account.watch(), "name": account.extra("name"), "color": account.extra("color"),
                   "group": account.extra("group"), "signature": account.extra("signature")})
        }).collect();
        let addons = clues::addons(&self.folder);
        let providers: serde_json::Map<String, Value> =
            PROVIDERS.iter().map(|(name, _, domains)| (name.to_string(), json!(domains))).collect();
        let microsoft = self.microsoft.lock().unwrap();
        Ok(json!({
            "codes": live["codes"], "accounts": accounts, "settings": settings, "hotkey_ok": live["hotkey_ok"],
            "microsoft": {"code": microsoft.code, "message": microsoft.message},
            "deepl": self.deepl_path().exists(), "providers": providers,
            "ai": self.folder.join("ai.key").exists(), "addons": addons, "go": live["go"], "paste_ok": live["paste_ok"],
            "snoozed": self.agent("snoozed").unwrap_or_else(|| json!([])), "language": lang::choose(&settings),
            "languages": lang::LANGUAGES, "version": update::VERSION, "system": std::env::consts::OS,
            "cache_size": self.cache.size(), "now": now(),
        }))
    }

    fn set_settings(&self, changes: &Value) -> Result<Value> {
        let settings = {
            let _guard = self.settings.lock().unwrap();
            let mut changes = changes.clone();
            if let Some(changes) = changes.as_object_mut() {
                changes.remove("lock"); // замок меняется только через lock_set, с проверкой
            }
            config::save(&self.folder, &changes)?
        };
        lang::set(&lang::choose(&settings));
        if !flag(&settings, "offline") {
            self.cache.clear();
        }
        self.agent("reload");
        Ok(json!({"ok": true, "settings": settings}))
    }

    // ---------------- ящики ----------------
    fn account_add(&self, address: &str, password: &str, host: &str) -> Result<Value> {
        let (address, host) = (address.trim(), host.trim());
        let password: String = password.split_whitespace().collect(); // Google показывает пароль с пробелами
        let named = address.rsplit_once('@').is_some_and(|(name, domain)| !name.is_empty() && !domain.is_empty());
        if !named || password.is_empty() {
            return Err(Error::text("Введите адрес и пароль приложения"));
        }
        // свой IMAP-сервер означает, что домен указан намеренно
        if host.is_empty() {
            if let Some(fixed) = accounts::typo_of(address) {
                let text = format!("Похоже на опечатку. Нужно {fixed}? Если адрес верный, укажите IMAP-сервер");
                return Err(Error::Text(text));
            }
            if accounts::is_microsoft(address) {
                return Err(Error::text("Outlook не принимает пароли: нажмите «Войти через Microsoft»"));
            }
        }
        let host = if host.is_empty() { accounts::server_for(address) } else { host.into() };
        Mailbox::new(address, Secret::Password(password.clone()), &host).check()?;
        self.accounts.add(address, &password, &host, "password")?;
        self.changed(address)
    }

    fn changed(&self, address: &str) -> Result<Value> {
        forget_token(address);
        let old = self.browsers.lock().unwrap().remove(address);
        if let Some(browser) = old {
            browser.close();
        }
        self.cache.clear();
        self.tell("reload")
    }

    // ---------------- Outlook ----------------
    fn microsoft_start(self: &Arc<Self>, address: &str) -> Result<Value> {
        let settings = config::load(&self.folder);
        let client_id = text(&settings, "client_id").trim().to_string();
        if !address.contains('@') {
            return Err(Error::text("Введите адрес почты Outlook"));
        }
        if client_id.is_empty() {
            return Err(Error::text("Сначала укажите Microsoft Client ID в настройках"));
        }
        let flow = oauth::start(&client_id)?;
        let number = {
            let mut microsoft = self.microsoft.lock().unwrap();
            microsoft.number += 1;
            microsoft.code = flow["user_code"].as_str().unwrap_or_default().into();
            microsoft.message = "Жду подтверждения в браузере. Не закрывайте окно".into();
            microsoft.number
        };
        sys::open_link(flow["verification_uri"].as_str().unwrap_or_default());
        let (api, address) = (self.clone(), address.to_string());
        std::thread::spawn(move || {
            let message = match api.microsoft_wait(&address, &client_id, &flow, number) {
                Ok(true) => "Ящик подключён".to_string(),
                Ok(false) => "Код входа истёк, начните заново".into(),
                Err(error) => error.to_string(),
            };
            let mut microsoft = api.microsoft.lock().unwrap();
            if microsoft.number == number {
                microsoft.code.clear();
                microsoft.message = message;
            }
        });
        ok()
    }

    /// Дождаться подтверждения в браузере. false: время вышло.
    fn microsoft_wait(&self, address: &str, client_id: &str, flow: &Value, number: u64) -> Result<bool> {
        let mut interval = oauth::seconds(&flow["interval"], 5);
        let deadline = now() + oauth::seconds(&flow["expires_in"], 900) as f64;
        let device = flow["device_code"].as_str().unwrap_or_default();
        while now() < deadline && self.microsoft.lock().unwrap().number == number {
            std::thread::sleep(Duration::from_secs(interval));
            let token = match oauth::poll(client_id, device) {
                Ok(token) => token,
                Err(Error::OAuth(code)) if code == "authorization_pending" => continue,
                Err(Error::OAuth(code)) if code == "slow_down" => {
                    interval += 5;
                    continue;
                }
                Err(error) => return Err(error),
            };
            let field = |key: &str| token[key].as_str().unwrap_or_default().to_string();
            let access = field("access_token");
            Mailbox::new(address, Secret::Token(Arc::new(move || Ok(access.clone()))), &oauth::mail_host()).check()?;
            self.accounts.add(address, &field("refresh_token"), &oauth::mail_host(), "microsoft")?;
            self.changed(address)?;
            return Ok(true);
        }
        Ok(false)
    }

    // ---------------- просмотр почты ----------------
    fn mailbox(&self, address: &str) -> Result<Mailbox> {
        let account = self.accounts.find(address)?;
        let settings = config::load(&self.folder);
        let secret = secret_of(&self.accounts, &account, text(&settings, "client_id").trim())?;
        Ok(Mailbox::new(address, secret, account.host()))
    }

    fn browser(self: &Arc<Self>, address: &str) -> Arc<Browser> {
        let mut browsers = self.browsers.lock().unwrap();
        let open = || {
            let (api, address) = (Arc::downgrade(self), address.to_string());
            Arc::new(Browser::new(move || api.upgrade().ok_or(Error::Abort)?.mailbox(&address)?.login()))
        };
        browsers.entry(address.into()).or_insert_with(open).clone()
    }

    fn folders(self: &Arc<Self>, address: &str) -> Result<Value> {
        let folders: Vec<Value> = if address.starts_with(EVERYONE) {
            let roles = ["inbox", "sent", "drafts", "junk", "trash"];
            roles.iter().map(|r| json!({"id": format!("role:{r}"), "name": role_name(r), "role": r})).collect()
        } else {
            self.browser(address).folders()?.iter().map(|f| f.json()).collect()
        };
        if flag(&config::load(&self.folder), "offline") {
            self.cache.put(&format!("folders|{address}"), &json!(folders));
        }
        Ok(json!({"ok": true, "folders": folders}))
    }

    fn members(&self, address: &str) -> Result<Vec<String>> {
        let Some(group) = address.strip_prefix(EVERYONE) else { return Ok(vec![address.into()]) };
        let accounts = self.accounts.load()?;
        Ok(accounts.iter().filter(|a| group.is_empty() || a.extra("group") == group).map(|a| a.address().into()).collect())
    }

    /// Какие папки каких ящиков попадают в список.
    fn sources(
        self: &Arc<Self>, address: &str, folder: &str, query: &str, errors: &mut Vec<(String, Error)>,
    ) -> Result<Vec<(String, String)>> {
        if !address.starts_with(EVERYONE) && query.is_empty() {
            return Ok(vec![(address.into(), folder.into())]);
        }
        let everyone = self.members(address)?;
        let found = parallel(&everyone, 8, |one| {
            let browser = self.browser(one);
            if query.is_empty() {
                let role = folder.strip_prefix("role:").unwrap_or(folder);
                browser.by_role(role).map(|found| found.into_iter().collect())
            } else {
                browser.search_folders()
            }
        });
        let mut places = Vec::new();
        for (one, result) in everyone.iter().zip(found) {
            match result {
                Ok(folders) => places.extend(folders.into_iter().map(|f| (one.clone(), f))),
                Err(error) => put_error(errors, one, error),
            }
        }
        Ok(places)
    }

    fn messages(self: &Arc<Self>, address: &str, folder: &str, query: &str, fresh: bool, limit: u64, filter: &str) -> Result<Value> {
        let limit = limit.clamp(10, 100) as usize;
        let query: String = query.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
        let feed = if fresh {
            let number = self.feed_number.fetch_add(1, Ordering::SeqCst) + 1;
            let mut errors = Vec::new();
            let places = self.sources(address, folder, &query, &mut errors)?;
            let mut feed = Feed::new(&places, Box::new(MailSource { api: self.clone(), query: query.clone(), filter: filter.into() }));
            for (one, error) in errors {
                put_error(&mut feed.errors, &one, error);
            }
            let feed = Arc::new(Mutex::new(feed));
            let mut current = self.feed.lock().unwrap();
            if number == self.feed_number.load(Ordering::SeqCst) {
                *current = Some(feed.clone()); // пока искали, могли открыть другую папку
            }
            feed
        } else {
            self.feed.lock().unwrap().clone().ok_or_else(|| Error::text("Обновите список"))?
        };
        let mut feed = feed.lock().unwrap();
        let items = feed.next(limit);
        if let Some((_, error)) = feed.errors.first().filter(|_| items.is_empty() && !address.starts_with(EVERYONE)) {
            return Err(error.clone());
        }
        let problems: Vec<String> = feed.errors.iter().map(|(address, error)| format!("{address}: {error}")).collect();
        if fresh && query.is_empty() && filter.is_empty() && problems.is_empty() && flag(&config::load(&self.folder), "offline") {
            self.cache.put(&list_key(address, folder), &json!({"items": items, "total": feed.total}));
        }
        Ok(json!({"ok": true, "items": items, "total": feed.total, "left": feed.left(), "problems": problems}))
    }

    fn read(self: &Arc<Self>, address: &str, folder: &str, uid: u32) -> Result<Value> {
        let settings = config::load(&self.folder);
        let (mark, offline) = (flag(&settings, "mark_seen"), flag(&settings, "offline"));
        let rules = Rules { addons: clues::addon_rules(&self.folder, &settings), settings };
        let key = format!("letter|{address}|{folder}|{uid}");
        let message = match self.browser(address).read(folder, uid, mark, &rules) {
            Ok(message) => {
                if offline {
                    self.cache.put(&key, &message);
                }
                message
            }
            Err(error) => {
                let saved = self.cache.get(&key).filter(|_| offline).ok_or(error)?;
                return Ok(json!({"ok": true, "message": saved, "offline": true}));
            }
        };
        *self.unsubscribe.lock().unwrap() = message["unsubscribe"].clone();
        Ok(json!({"ok": true, "message": message}))
    }

    fn downloads(&self) -> Result<PathBuf> {
        let home = match config::custom_data_dir().filter(|_| cfg!(feature = "fake")) {
            Some(folder) => folder,
            None => std::env::home_dir().ok_or_else(|| Error::text("Не нашёл папку «Загрузки»"))?,
        };
        Ok(home.join("Downloads"))
    }

    fn save_file(self: &Arc<Self>, address: &str, folder: &str, uid: u32, index: usize) -> Result<Value> {
        let path = self.browser(address).save_attachment(folder, uid, index, &self.downloads()?)?;
        sys::reveal(&path);
        Ok(json!({"ok": true, "name": path.file_name().unwrap_or_default().to_string_lossy()}))
    }

    // ---------------- ответ и отписка ----------------
    fn send(self: &Arc<Self>, letter: &Value) -> Result<Value> {
        let field = |key: &str| letter[key].as_str().unwrap_or_default().to_string();
        let mailbox = self.mailbox(&field("account"))?;
        let mut files = files_of(&letter["files"])?;
        // «Переслать»: вложения берём из исходного письма на сервере
        let source = &letter["forward"];
        if let Some(uid) = source["uid"].as_u64() {
            let place = |key: &str| source[key].as_str().unwrap_or_default();
            let found = self.browser(place("account")).attachments(place("folder"), uid as u32)?;
            files.extend(found.into_iter().map(|file| (file.name, file.data)));
        }
        let draft = send::Draft {
            to: field("to"), cc: field("cc"), bcc: field("bcc"), subject: field("subject"), text: field("text"),
            reply_id: field("reply_id"), references: field("references"), files,
        };
        let ready = send::compose(&mailbox.address, &draft)?;
        send::send(&mailbox.address, &mailbox.secret, &mailbox.host, &ready)?;
        // Gmail и Outlook сами кладут копию в «Отправленные»
        if !["imap.gmail.com", oauth::HOST].contains(&mailbox.host.as_str()) {
            let _ = self.browser(&mailbox.address).append_sent(ready.text.as_bytes());
        }
        ok()
    }

    // ---------------- черновики ----------------
    fn draft_path(&self, id: &str, kind: &str) -> Result<PathBuf> {
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return Err(Error::text("Неизвестный черновик"));
        }
        Ok(self.folder.join("drafts").join(format!("{id}.{kind}")))
    }

    fn drafts(&self) -> Vec<Value> {
        let files = std::fs::read_dir(self.folder.join("drafts")).into_iter().flatten().flatten().map(|e| e.path());
        let mut rows: Vec<Value> = files.filter(|p| p.extension().is_some_and(|e| e == "bin")).map(|p| store::load(&p))
            .filter(Value::is_object).collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r["saved"].as_f64().unwrap_or(0.0) as i64));
        rows
    }

    /// Вложения пишем отдельно и только когда они поменялись.
    fn draft_save(&self, draft: &Value, files: Option<&Value>) -> Result<Value> {
        let path = self.draft_path(draft["id"].as_str().unwrap_or_default(), "bin")?;
        std::fs::create_dir_all(self.folder.join("drafts"))?;
        let mut draft = draft.clone();
        draft["saved"] = now().into();
        store::save(&path, &draft)?;
        if let Some(files) = files.filter(|f| f.is_array()) {
            store::save(&path.with_extension("files"), files)?;
        }
        ok()
    }

    fn draft_delete(&self, id: &str) -> Result<Value> {
        for kind in ["bin", "files"] {
            let _ = std::fs::remove_file(self.draft_path(id, kind)?);
        }
        ok()
    }

    /// Картинку или PDF показать прямо в окне.
    fn view_file(self: &Arc<Self>, address: &str, folder: &str, uid: u32, index: usize) -> Result<Value> {
        let file = self.browser(address).attachments(folder, uid)?.into_iter().nth(index)
            .ok_or_else(|| Error::text("Вложение не найдено"))?;
        let kind = picture_kind(&file.data).ok_or_else(|| Error::text("Этот файл можно только скачать"))?;
        Ok(json!({"ok": true, "name": file.name, "kind": kind, "data": BASE64_STANDARD.encode(&file.data)}))
    }

    // ---------------- уборка рассылок ----------------
    fn list_senders(self: &Arc<Self>, address: &str) -> Result<Value> {
        let accounts = self.members(address)?;
        let found = parallel(&accounts, 8, |one| self.browser(one).senders());
        let (mut groups, mut problems) = (HashMap::new(), Vec::new());
        let mut names = HashMap::new();
        for (account, result) in accounts.iter().zip(found) {
            match result {
                Ok(rows) => for (uid, name, sender, way) in rows {
                    let key = (account.clone(), sender);
                    names.insert(key.clone(), name);
                    let group: &mut (Vec<u32>, Value) = groups.entry(key).or_default();
                    group.0.push(uid);
                    if !way["kind"].is_null() {
                        group.1 = way; // у последнего письма ссылка самая свежая
                    }
                },
                Err(error) => problems.push(format!("{account}: {error}")),
            }
        }
        let mut items: Vec<Value> = groups.iter().map(|(key, (uids, way))| json!({
            "account": key.0, "address": key.1, "name": names[key], "count": uids.len(), "unsubscribe": way,
        })).collect();
        items.sort_by_key(|r| std::cmp::Reverse(r["count"].as_u64()));
        *self.senders.lock().unwrap() = groups;
        Ok(json!({"ok": true, "items": items, "problems": problems}))
    }

    fn senders_delete(self: &Arc<Self>, account: &str, sender: &str) -> Result<Value> {
        let key = (account.to_string(), sender.to_string());
        let uids = self.senders.lock().unwrap().get(&key).map(|g| g.0.clone()).unwrap_or_default();
        for part in uids.chunks(500) {
            self.browser(account).move_to("INBOX", part, "trash")?;
        }
        self.senders.lock().unwrap().remove(&key);
        Ok(json!({"ok": true, "count": uids.len()}))
    }

    fn senders_unsubscribe(&self, account: &str, sender: &str) -> Result<Value> {
        let key = (account.to_string(), sender.to_string());
        let way = self.senders.lock().unwrap().get(&key).map(|g| g.1.clone()).unwrap_or_default();
        if way["kind"] != "post" {
            return Err(Error::text("У этого письма нет такой отписки"));
        }
        send::unsubscribe_post(way["url"].as_str().unwrap_or_default())?;
        ok()
    }

    // ---------------- обучение кодам ----------------
    fn not_code(&self, sender: &str) -> Result<Value> {
        let sender = sender.to_lowercase();
        let settings = config::load(&self.folder);
        let mut senders = settings["not_codes"].as_array().cloned().unwrap_or_default();
        senders.retain(|s| *s != sender.as_str());
        senders.push(sender.as_str().into());
        ipc::ask(&self.folder, json!({"command": "forget_code", "address": sender}));
        let learned = settings["learned"].as_array().into_iter().flatten().filter(|r| r["sender"] != sender.as_str());
        self.set_settings(&json!({"not_codes": senders, "learned": learned.collect::<Vec<_>>()}))
    }

    fn was_code(&self, sender: &str, code: &str, body: &str) -> Result<Value> {
        let rule = clues::learn(sender, code, body)
            .ok_or_else(|| Error::text("Выделите в письме только сам код, от 3 до 64 знаков без пробелов"))?;
        let settings = config::load(&self.folder);
        let mut learned = settings["learned"].as_array().cloned().unwrap_or_default();
        learned.retain(|r| r["sender"] != rule["sender"]);
        let senders = settings["not_codes"].as_array().into_iter().flatten().filter(|s| **s != rule["sender"]);
        let senders: Vec<&Value> = senders.collect();
        learned.push(rule.clone());
        self.set_settings(&json!({"not_codes": senders, "learned": learned}))
    }

    fn addons_folder(&self) -> Result<Value> {
        let folder = self.folder.join("addons");
        if !folder.exists() {
            std::fs::create_dir_all(&folder)?;
            std::fs::write(folder.join("example.json"), include_str!("../assets/addon.json"))?;
        }
        sys::open_folder(&folder);
        ok()
    }

    // ---------------- замок ----------------
    fn lock_state(&self) -> Result<Value> {
        let settings = config::load(&self.folder);
        lang::set(&lang::choose(&settings));
        let look = ["colors", "font_size", "design", "compact", "split_view", "show_checks", "show_stars", "show_time"];
        let look: serde_json::Map<String, Value> = look.iter().map(|k| (k.to_string(), settings[*k].clone())).collect();
        Ok(json!({"ok": true, "locked": self.locked.load(Ordering::SeqCst), "kind": settings["lock"], "look": look,
                  "language": lang::choose(&settings)}))
    }

    /// Окно снова показали: спросить ещё раз.
    pub fn lock_again(&self) {
        self.locked.store(text(&config::load(&self.folder), "lock") != "none", Ordering::SeqCst);
    }

    fn prove(&self, password: &str) -> Result<()> {
        match text(&config::load(&self.folder), "lock") {
            "password" if !vault::check_password(&self.folder, password) => {
                std::thread::sleep(Duration::from_secs(1)); // чтобы не перебирали
                Err(Error::text("Пароль не подошёл"))
            }
            "hello" => sys::hello(self.hwnd.load(Ordering::SeqCst), &lang::tr("Вход в «Ловец кодов»")),
            _ => Ok(()),
        }
    }

    fn unlock(&self, password: &str) -> Result<Value> {
        self.prove(password)?;
        self.locked.store(false, Ordering::SeqCst);
        ok()
    }

    fn lock_set(&self, kind: &str, password: &str, old: &str) -> Result<Value> {
        self.prove(old)?;
        match kind {
            "password" if password.chars().count() < 4 => return Err(Error::text("Пароль короче 4 знаков")),
            "password" => vault::set_password(&self.folder, password)?,
            "hello" => sys::hello(self.hwnd.load(Ordering::SeqCst), &lang::tr("Вход в «Ловец кодов»"))?,
            "none" => _ = std::fs::remove_file(self.folder.join("lock.bin")),
            _ => return Err(Error::text("Неизвестная команда")),
        }
        let _guard = self.settings.lock().unwrap();
        config::save(&self.folder, &json!({"lock": kind}))?;
        ok()
    }

    // ---------------- перенос на другой компьютер ----------------
    fn key_files(&self) -> [(&'static str, PathBuf); 2] {
        [("deepl", self.deepl_path()), ("ai", self.folder.join("ai.key"))]
    }

    fn export(&self, password: &str) -> Result<Value> {
        if password.chars().count() < 8 {
            return Err(Error::text("Придумайте пароль от 8 знаков: в файле будут пароли от почты"));
        }
        let accounts = self.accounts.load()?.iter().map(|account| {
            let mut row = account.0.clone();
            row["password"] = account.password()?.into();
            Ok(row)
        }).collect::<Result<Vec<Value>>>()?;
        let mut data = json!({"settings": config::load(&self.folder), "accounts": accounts});
        for (name, path) in self.key_files() {
            if let Ok(sealed) = std::fs::read_to_string(path) {
                data[name] = unseal(&sealed)?.into();
            }
        }
        let folder = self.downloads()?;
        std::fs::create_dir_all(&folder)?;
        let path = (1..).map(|n| folder.join(if n == 1 { "CodeCatcher.backup".into() } else { format!("CodeCatcher ({n}).backup") }))
            .find(|p| !p.exists()).unwrap_or_default();
        write_atomic(&path, &vault::pack(password, &data)?)?;
        sys::reveal(&path);
        Ok(json!({"ok": true, "name": path.file_name().unwrap_or_default().to_string_lossy()}))
    }

    fn import(&self, file: &str, password: &str) -> Result<Value> {
        let file = BASE64_STANDARD.decode(file).map_err(|_| Error::text("Файл повреждён"))?;
        let data = vault::unpack(password, &file)?;
        let mut count = 0;
        for row in data["accounts"].as_array().into_iter().flatten() {
            let field = |key: &str| row[key].as_str().unwrap_or_default();
            if field("address").is_empty() {
                continue;
            }
            self.accounts.add(field("address"), field("password"), field("host"), row["auth"].as_str().unwrap_or("password"))?;
            for key in ["name", "color", "group", "signature"] {
                self.accounts.set_extra(field("address"), key, field(key))?;
            }
            if row["watch"] == false {
                self.accounts.set_watch(field("address"), false)?;
            }
            count += 1;
        }
        for (name, path) in self.key_files() {
            if let Some(key) = data[name].as_str() {
                write_atomic(&path, seal(key)?.as_bytes())?;
            }
        }
        self.browsers.lock().unwrap().clear();
        self.set_settings(&data["settings"])?;
        Ok(json!({"ok": true, "count": count}))
    }

    fn update_install(&self) -> Result<Value> {
        update::install(&self.downloads()?)?;
        ok()
    }

    // ---------------- краткая суть ----------------
    fn ai_key(&self, key: &str) -> Result<Value> {
        let path = self.folder.join("ai.key");
        if key.is_empty() {
            let _ = std::fs::remove_file(path);
            return Ok(json!({"ok": true, "text": "Ключ удалён"}));
        }
        write_atomic(&path, seal(key)?.as_bytes())?;
        Ok(json!({"ok": true, "text": "Ключ сохранён, проверится при первом письме"}))
    }

    fn summary(&self, subject: &str, body: &str) -> Result<Value> {
        let settings = config::load(&self.folder);
        let key = match std::fs::read_to_string(self.folder.join("ai.key")) {
            Ok(sealed) => unseal(&sealed)?,
            // свой ИИ на этом компьютере обходится без ключа
            Err(_) if text(&settings, "ai_kind") != "claude" => "none".into(),
            Err(_) => return Err(Error::text("Сначала добавьте ключ ИИ в настройках")),
        };
        let found = ai::summary(&settings, &key, &lang::choose(&settings), subject, body)?;
        Ok(json!({"ok": true, "text": found, "cut": body.chars().count() > ai::LIMIT}))
    }

    /// Отписка в один шаг для открытого письма: адрес берём из самого письма, а не из окна.
    fn send_unsubscribe(&self) -> Result<Value> {
        let way = self.unsubscribe.lock().unwrap().clone();
        if way["kind"] != "post" {
            return Err(Error::text("У этого письма нет такой отписки"));
        }
        send::unsubscribe_post(way["url"].as_str().unwrap_or_default())?;
        ok()
    }

    // ---------------- перевод ----------------
    fn translate_languages(&self) -> Result<Value> {
        let catalog = self.models.catalog()?;
        let mut source: Vec<&str> = catalog.keys().filter_map(|p| p.strip_suffix("-en")).chain(["en"]).collect();
        let mut target: Vec<&str> = catalog.keys().filter_map(|p| p.strip_prefix("en-")).chain(["en"]).collect();
        source.sort_unstable();
        target.sort_unstable();
        Ok(json!({"ok": true, "source": source, "target": target}))
    }

    fn deepl_path(&self) -> PathBuf {
        self.folder.join("deepl.key")
    }

    /// Проверить и запомнить ключ (зашифрованным); пустой: забыть.
    fn deepl_key(&self, key: &str) -> Result<Value> {
        if key.is_empty() {
            let _ = std::fs::remove_file(self.deepl_path());
            return Ok(json!({"ok": true, "text": "Ключ удалён"}));
        }
        let (used, limit) = deepl_usage(key)?;
        write_atomic(&self.deepl_path(), seal(key)?.as_bytes())?;
        Ok(json!({"ok": true, "text": format!("Ключ работает. Использовано {used} из {limit} символов")}))
    }

    fn deepl_translate(&self, texts: &Value, target: &str) -> Result<Value> {
        let sealed = std::fs::read_to_string(self.deepl_path())
            .map_err(|_| Error::text("Сначала добавьте ключ DeepL в настройках"))?;
        let texts = deepl_translate(&unseal(&sealed)?, texts, target)?;
        Ok(json!({"ok": true, "texts": texts}))
    }
}

fn no_languages(error: Error) -> Error {
    match error {
        Error::Text(_) => error,
        _ => Error::text(format!("Нет списка языков: проверьте интернет ({})", error.reason())),
    }
}
