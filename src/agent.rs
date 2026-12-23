//! Фоновая часть: следит за почтой, живёт в трее и открывает окно по запросу.

use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use crate::accounts::{secret_of, Account, AccountStore};
use crate::browse::Browser;
use crate::clues::{addon_rules, fits, host_of};
use crate::config::{self, flag, instance_name, number, text, Settings};
use crate::error::{Error, Result};
use crate::ipc;
use crate::lang::{self, tr};
use crate::mail::{Found, Mailbox, Rules, HISTORY};
use crate::store;
use crate::util::now;
use crate::sys::{self, Act, Popup, Shell, Signal};

/// Просьба остановиться, которая прерывает ожидание.
#[derive(Default)]
struct Stop {
    asked: Mutex<bool>,
    bell: Condvar,
}

impl Stop {
    fn set(&self) {
        *self.asked.lock().unwrap() = true;
        self.bell.notify_all();
    }

    /// Подождать. true: пора остановиться.
    fn wait(&self, time: Duration) -> bool {
        *self.bell.wait_timeout_while(self.asked.lock().unwrap(), time, |asked| !*asked).unwrap().0
    }
}

pub struct Agent {
    folder: PathBuf,
    accounts: AccountStore,
    codes: Mutex<Vec<Value>>,
    status: Mutex<HashMap<String, String>>,
    watchers: Mutex<HashMap<String, (Arc<Stop>, Value)>>,
    checking: AtomicBool,
    window: Mutex<Option<Child>>,
    show_window: Signal,
    hotkey_ok: AtomicBool,
    paste_ok: AtomicBool,
    /// Настройки и дополнения, прочитанные один раз до следующего изменения.
    rules: RwLock<Arc<Rules>>,
    epoch: AtomicU64,
    /// Скопированный код и время, когда его убрать из буфера.
    clear: Mutex<Option<(String, f64)>>,
    /// Что показать в окне: письмо или совет.
    go: Mutex<Value>,
    later: Mutex<()>,
    /// Письма, о которых уже сказали: после обрыва связи не повторяемся.
    told: Mutex<Vec<String>>,
    shell: OnceLock<Shell>,
}

/// Поток с небольшим стеком: писем много, а памяти жалко.
fn spawn(work: impl FnOnce() + Send + 'static) {
    let _ = thread::Builder::new().stack_size(512 * 1024).spawn(work);
}

/// Неожиданный сбой на одном письме не должен останавливать слежение.
fn guarded<T>(work: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|_| Err(Error::text("Не получилось разобрать письмо")))
}

impl Agent {
    pub fn new(folder: &Path) -> Agent {
        Agent {
            folder: folder.into(),
            accounts: AccountStore::new(folder.join("accounts.json")),
            codes: Mutex::default(),
            status: Mutex::default(),
            watchers: Mutex::default(),
            checking: AtomicBool::new(false),
            window: Mutex::new(None),
            show_window: Signal::new(&instance_name(folder)),
            hotkey_ok: AtomicBool::new(true),
            paste_ok: AtomicBool::new(true),
            rules: RwLock::default(),
            epoch: AtomicU64::new(0),
            clear: Mutex::default(),
            go: Mutex::default(),
            later: Mutex::default(),
            told: Mutex::default(),
            shell: OnceLock::new(),
        }
    }

    // ---------------- запуск ----------------
    fn start(self: Arc<Self>, show_window: bool) {
        if show_window {
            self.open_window(); // первым делом: пока окно грузится, фон успеет подняться
        }
        let agent = self.clone();
        let _ = self.shell.set(sys::create_shell(move |action| agent.on_menu(action)));
        let agent = self.clone();
        spawn(move || ipc::serve(&agent.folder, |request| agent.handle(request)));
        self.apply();
        let agent = self.clone();
        spawn(move || agent.housekeeping());
        sys::run();
        for (stop, _) in self.watchers.lock().unwrap().values() {
            stop.set();
        }
        if let Some(mut window) = self.window.lock().unwrap().take() {
            let _ = window.kill();
            let _ = window.wait();
        }
    }

    fn post(&self, task: impl FnOnce() + Send + 'static) {
        if let Some(shell) = self.shell.get() {
            shell.post(task);
        }
    }

    /// Перечитать настройки и ящики.
    fn apply(self: &Arc<Self>) {
        let settings = config::load(&self.folder);
        if config::custom_data_dir().is_none() {
            sys::set_autostart(flag(&settings, "autostart")); // пробный запуск автозагрузку не трогает
        }
        lang::set(&lang::choose(&settings));
        let addons = addon_rules(&self.folder, &settings);
        *self.rules.write().unwrap() = Arc::new(Rules { settings: settings.clone(), addons });
        self.epoch.fetch_add(1, Ordering::Relaxed);
        let agent = self.clone();
        let hotkey = text(&settings, "hotkey").to_string();
        let paste = if flag(&settings, "paste_on") { text(&settings, "paste_hotkey").to_string() } else { String::new() };
        self.post(move || {
            agent.hotkey_ok.store(sys::set_hotkey(1, &hotkey), Ordering::Relaxed);
            agent.paste_ok.store(sys::set_hotkey(2, &paste), Ordering::Relaxed);
        });
        self.sync(&settings);
    }

    fn open_window(&self) {
        let mut window = self.window.lock().unwrap();
        if window.as_mut().is_some_and(|w| matches!(w.try_wait(), Ok(None))) {
            self.show_window.set(); // окно уже запущено, возможно спрятано
            sys::focus_window();
            return;
        }
        *window = std::env::current_exe().and_then(|exe| Command::new(exe).arg("--window").spawn()).ok();
    }

    fn on_menu(self: &Arc<Self>, action: &str) {
        match action {
            "open" => self.open_window(),
            "quit" => self.quit(),
            "check" => {
                let agent = self.clone();
                spawn(move || agent.check_now());
            }
            "copy" => {
                if let Some(code) = self.last_code() {
                    self.copy(&code);
                }
            }
            "paste" => match self.last_code() {
                Some(code) => spawn(move || sys::type_text(&code)),
                None => self.message("Свежих кодов нет", "Вставлять пока нечего"),
            },
            _ => {}
        }
    }

    fn quit(&self) {
        if let Some(shell) = self.shell.get() {
            shell.quit();
        }
    }

    // ---------------- связь с окном ----------------
    fn handle(self: &Arc<Self>, request: &Value) -> Value {
        let field = |key: &str| request[key].as_str().unwrap_or_default().to_string();
        match request["command"].as_str().unwrap_or_default() {
            "copied" => self.remember_copy(&field("text")),
            "snooze" => self.change_later(|rows| rows.push(request["item"].clone())),
            "unsnooze" => self.change_later(|rows| rows.retain(|r| r["message_id"] != request["message_id"])),
            "snoozed" => return self.load_later("snoozed"),
            "forget_code" => self.codes.lock().unwrap().retain(|row| row["address"] != request["address"]),
            "state" => {
                return json!({
                    "go": self.go.lock().unwrap().take(), "paste_ok": self.paste_ok.load(Ordering::Relaxed),
                    "codes": *self.codes.lock().unwrap(), "status": *self.status.lock().unwrap(),
                    "hotkey_ok": self.hotkey_ok.load(Ordering::Relaxed),
                })
            }
            "reload" => self.apply(),
            "show" => {
                let agent = self.clone();
                self.post(move || agent.open_window());
            }
            "check" => self.on_menu("check"),
            "test_popup" => self.popup(Popup {
                code: "123456".into(), title: tr("Пробное письмо"), subtitle: tr("так будет выглядеть код"),
                main: Some((tr("Скопировать"), Arc::new(|| {}))), ..Popup::default()
            }, None, None),
            "quit" => self.quit(),
            _ => {}
        }
        json!({"ok": true})
    }

    // ---------------- слежение ----------------
    fn mailbox(&self, account: &Account) -> Result<Mailbox> {
        let settings = config::load(&self.folder);
        let secret = secret_of(&self.accounts, account, text(&settings, "client_id").trim())?;
        Ok(Mailbox::new(account.address(), secret, account.host()))
    }

    fn set_status(&self, address: &str, status: impl ToString) {
        self.status.lock().unwrap().insert(address.into(), status.to_string());
    }

    fn sync(self: &Arc<Self>, settings: &Settings) {
        // файл на миг занят другим процессом: лучше оставить слежение как есть, чем бросить все ящики
        let Ok(mut active) = self.accounts.load() else { return };
        self.codes.lock().unwrap().retain(|row| active.iter().any(|a| a.watch() && row["account"] == a.address()));
        // письма удалённого ящика больше не напоминают о себе
        let lost = |row: &Value| !active.iter().any(|a| row["account"] == a.address());
        for key in ["snoozed", "letters"] {
            if self.load_later(key).as_array().is_some_and(|rows| rows.iter().any(lost)) {
                self.change_list(key, |rows| rows.retain(|row| !lost(row)));
            }
        }
        let mut watchers = self.watchers.lock().unwrap();
        let on = text(settings, "mode") == "auto" && !flag(settings, "paused");
        // без уведомлений за ящиком следим, только если письма надо раскладывать по папкам
        let sorted = |a: &Account| settings["folder_rules"].as_array().is_some_and(|rules| rules.iter().any(|r| r["account"] == a.address()));
        active.retain(|a| on && (a.watch() || sorted(a)));
        watchers.retain(|address, (stop, stamp)| {
            let same = active.iter().any(|a| a.address() == address && a.stamp() == *stamp);
            if !same {
                stop.set();
                self.status.lock().unwrap().remove(address);
            }
            same
        });
        let mut delay = Duration::ZERO;
        for account in active {
            if watchers.contains_key(account.address()) {
                continue;
            }
            let stop = Arc::new(Stop::default());
            watchers.insert(account.address().into(), (stop.clone(), account.stamp()));
            let agent = self.clone();
            // по очереди: почтовики рвут связь при пачке одновременных входов
            spawn(move || agent.watch(&account, &stop, delay));
            delay += Duration::from_millis(1500);
        }
    }

    fn watch(self: &Arc<Self>, account: &Account, stop: &Stop, start_delay: Duration) {
        let address = account.address();
        let mut mailbox: Option<Mailbox> = None;
        let mut failures = 0;
        let mut done = stop.wait(start_delay);
        while !done {
            let result = guarded(|| {
                if mailbox.is_none() {
                    mailbox = Some(self.mailbox(account)?);
                }
                let rules = self.rules.read().unwrap().clone();
                mailbox.as_mut().map_or(Ok(Vec::new()), |m| m.poll(&rules))
            });
            if stop.wait(Duration::ZERO) {
                break;
            }
            let delay = match result {
                Ok(mut found) => {
                    self.set_status(address, "Подключён");
                    failures = 0;
                    found.sort_by_key(|f| f.received);
                    self.take(&found, true);
                    let rules = self.rules.read().unwrap().clone();
                    let every = config::interval(&rules.settings);
                    match mailbox.as_mut().filter(|m| m.can_push() && text(&rules.settings, "receive") == "push") {
                        // сервер сам скажет о письме; на всякий случай всё равно проверяем время от времени
                        Some(open) => {
                            let epoch = self.epoch.load(Ordering::Relaxed);
                            let enough = || stop.wait(Duration::ZERO) || self.epoch.load(Ordering::Relaxed) != epoch;
                            match open.wait(Duration::from_secs_f64(every.clamp(5.0, 30.0)), enough) {
                                Ok(_) => 0.0,
                                Err(_) => {
                                    mailbox = None;
                                    1.0
                                }
                            }
                        }
                        None => every,
                    }
                }
                Err(error) => {
                    failures += 1;
                    mailbox = None;
                    // один обрыв связи чиним молча
                    if failures > 1 || error != Error::Abort {
                        self.set_status(address, &error);
                    }
                    // не долбим сервер неверным паролем
                    300.min(5 << failures.min(6)) as f64
                }
            };
            done = stop.wait(Duration::from_secs_f64(delay));
        }
        if let Some(mut mailbox) = mailbox {
            mailbox.close();
        }
    }

    /// Разовая проверка всех ящиков: по горячей клавише, из трея или из окна.
    fn check_now(self: &Arc<Self>) {
        if self.checking.swap(true, Ordering::AcqRel) {
            return;
        }
        let mut accounts = self.accounts.load().unwrap_or_default();
        accounts.retain(Account::watch);
        let note = Popup { title: tr("Проверяю почту…"), subtitle: tr(&format!("ящиков: {}", accounts.len())), ..Popup::default() };
        self.popup(note, Some(false), Some(30));
        let (sender, results) = std::sync::mpsc::channel();
        let count = accounts.len();
        for account in accounts {
            let (agent, sender) = (self.clone(), sender.clone());
            spawn(move || {
                let result = guarded(|| {
                    let mut mailbox = agent.mailbox(&account)?;
                    let rules = agent.rules.read().unwrap().clone();
                    let found = mailbox.poll(&rules);
                    mailbox.close();
                    found
                });
                match &result {
                    Ok(_) => agent.set_status(account.address(), "Подключён"),
                    Err(error) => agent.set_status(account.address(), error),
                }
                let _ = sender.send(result.unwrap_or_default());
            });
            thread::sleep(Duration::from_millis(300));
        }
        let mut found: Vec<Found> = Vec::new();
        let deadline = now() + 40.0;
        for _ in 0..count {
            let left = Duration::from_secs_f64((deadline - now()).max(0.0));
            let Ok(part) = results.recv_timeout(left) else { break };
            found.extend(part);
        }
        found.sort_by_key(|f| f.received);
        self.take(&found, false);
        let newest = self.codes.lock().unwrap().first().cloned();
        match newest.filter(|c| now() - c["received"].as_f64().unwrap_or(0.0) < HISTORY) {
            Some(newest) => {
                let copy = newest["warning"].is_null() && newest["link"].is_null();
                self.show_code(&newest, copy, None, None);
            }
            None => self.message("Свежих кодов нет", "за последние 15 минут"),
        }
        self.checking.store(false, Ordering::Release);
    }

    /// Разобрать новые письма: коды, кнопки входа, важные люди, папки.
    fn take(self: &Arc<Self>, found: &[Found], announce: bool) {
        let rules = self.rules.read().unwrap().clone();
        for item in found {
            let quiet = self.accounts.find(&item.account).is_ok_and(|a| !a.watch());
            if quiet {
                // только разложить по папкам
            } else if !item.code.is_empty() || item.link.is_some() {
                self.add_code(item, announce && item.fresh, &rules.settings);
            } else if announce && item.fresh && item.folder == "INBOX" && listed(&rules.settings, "people", item) && self.first_time(item) {
                self.show_letter(item);
            }
            let places = rules.settings["folder_rules"].as_array().into_iter().flatten();
            let place = places.filter(|r| r["account"] == item.account.as_str())
                .find(|r| fits(r["sender"].as_str().unwrap_or_default(), &item.sender, &item.address));
            if let Some(folder) = place.and_then(|r| r["folder"].as_str()).filter(|_| item.folder == "INBOX") {
                if let Some(browser) = self.browser(&item.account) {
                    let _ = browser.move_into("INBOX", &[item.uid], folder);
                    browser.close();
                }
            }
        }
    }

    fn first_time(&self, item: &Found) -> bool {
        let key = format!("{}|{}|{}", item.account, item.uid, item.message_id);
        let mut told = self.told.lock().unwrap();
        if told.contains(&key) {
            return false;
        }
        let extra = (told.len() + 1).saturating_sub(100);
        told.drain(..extra);
        told.push(key);
        true
    }

    pub fn add_code(self: &Arc<Self>, item: &Found, announce: bool, settings: &Settings) {
        let life = item.minutes.unwrap_or_else(|| number(settings, "code_minutes")) as i64 * 60;
        let (label, url) = item.link.clone().unzip();
        let row;
        {
            let mut codes = self.codes.lock().unwrap();
            let what = if item.code.is_empty() { url.as_deref().unwrap_or_default() } else { &item.code };
            let key = format!("{what}|{}", item.received / 600);
            if codes.iter().any(|row| row["id"] == key) {
                return;
            }
            // пришёл, пока за компьютером никого нет, или сервис шлёт коды один за другим
            let many = codes.iter().filter(|r| r["address"] == item.address.as_str() && (item.received - r["received"].as_i64().unwrap_or(0)).abs() < 600);
            let strange = announce && flag(settings, "ask_me") && (sys::idle_seconds() >= 120 || many.count() >= 3);
            row = json!({
                "id": key, "code": item.code, "label": label, "link": url, "host": url.as_deref().map(host_of),
                "sender": item.sender, "address": item.address, "subject": item.subject, "account": item.account,
                "folder": item.folder, "uid": item.uid, "message_id": item.message_id, "warning": item.warning, "ask": strange,
                "received": item.received, "until": item.received + life,
            });
            codes.insert(0, row.clone()); // при одинаковом времени сверху остаётся пришедший позже
            codes.sort_by_key(|row| std::cmp::Reverse(row["received"].as_i64()));
            codes.truncate(50);
        }
        if !item.message_id.is_empty() {
            self.remember_letter(item);
        }
        if !announce {
            return;
        }
        let rules = settings["service_rules"].as_array().into_iter().flatten();
        let rule = rules.into_iter().find(|r| fits(r["match"].as_str().unwrap_or_default(), &item.sender, &item.address)).cloned().unwrap_or_default();
        let own = |key: &str, common: &str| rule[key].as_bool().unwrap_or_else(|| flag(settings, common));
        let safe = item.warning.is_none() && row["ask"] == false && !item.code.is_empty();
        let copy = own("copy", "auto_copy") && safe;
        let sound = rule["sound"].as_str().unwrap_or_default().to_string();
        if own("popup", "popup") {
            self.show_code(&row, copy, (sound == "none").then_some(false).or((!sound.is_empty()).then_some(true)), Some(sound));
        } else if copy {
            self.copy(&item.code);
        }
    }

    /// Окошко с кодом или кнопкой входа.
    fn show_code(self: &Arc<Self>, row: &Value, copy: bool, sound: Option<bool>, kind: Option<String>) {
        let field = |key: &str| row[key].as_str().unwrap_or_default().to_string();
        let (code, link, host) = (field("code"), field("link"), field("host"));
        if copy {
            self.copy(&code);
        }
        let agent = self.clone();
        let act: Act = if code.is_empty() {
            Arc::new(move || sys::open_link(&link))
        } else {
            let code = code.clone();
            Arc::new(move || agent.copy(&code))
        };
        let mut data = Popup {
            title: field("sender"), subtitle: field("account"), sound_kind: kind.unwrap_or_default(),
            main: Some((tr(if code.is_empty() { "Подтвердить вход" } else if copy { "Скопировано ✓" } else { "Скопировать" }), act)),
            code: if code.is_empty() { host } else { code }, ..Popup::default()
        };
        if row["ask"] == true {
            let (agent, sender) = (self.clone(), field("sender"));
            data.title = tr(&format!("Это вы? {sender}"));
            data.subtitle = tr("Код пришёл, хотя вы его, похоже, не просили");
            data.second = Some((tr("Не я"), Arc::new(move || agent.show_in_window(json!({"advice": sender})))));
        }
        if row["warning"].is_string() {
            data.subtitle = tr(&field("warning"));
            data.sound_kind = "alert".into();
        }
        self.popup(data, sound, None);
    }

    fn show_letter(self: &Arc<Self>, item: &Found) {
        let agent = self.clone();
        let place = json!({"account": item.account, "folder": item.folder, "uid": item.uid, "message_id": item.message_id, "subject": item.subject});
        let data = Popup {
            code: item.subject.clone(), title: item.sender.clone(), subtitle: item.account.clone(),
            main: Some((tr("Открыть письмо"), Arc::new(move || agent.show_in_window(place.clone())))), ..Popup::default()
        };
        self.popup(data, None, None);
    }

    fn show_in_window(&self, what: Value) {
        *self.go.lock().unwrap() = what;
        self.open_window();
    }

    fn message(&self, title: &str, subtitle: &str) {
        self.popup(Popup { title: tr(title), subtitle: tr(subtitle), ..Popup::default() }, None, Some(5));
    }

    /// Самый новый код, пока он не просрочен.
    fn last_code(&self) -> Option<String> {
        let codes = self.codes.lock().unwrap();
        let row = codes.iter().find(|r| r["code"].as_str().is_some_and(|c| !c.is_empty()))?;
        (now() < row["until"].as_f64()?).then(|| row["code"].as_str().unwrap_or_default().to_string())
    }

    fn copy(&self, code: &str) {
        let text = code.to_string();
        self.post(move || _ = sys::set_clipboard(&text));
        self.remember_copy(code);
    }

    fn remember_copy(&self, code: &str) {
        let minutes = number(&self.rules.read().unwrap().settings, "clear_minutes");
        let known = self.codes.lock().unwrap().iter().any(|r| r["code"] == code);
        if minutes > 0 && known {
            *self.clear.lock().unwrap() = Some((code.into(), now() + minutes as f64 * 60.0));
        }
    }

    pub fn codes(&self) -> Vec<Value> {
        self.codes.lock().unwrap().clone()
    }

    fn popup(&self, mut data: Popup, sound: Option<bool>, seconds: Option<u64>) {
        let settings = config::load(&self.folder);
        let color = |key: &str| sys::rgb(settings["colors"][key].as_str().unwrap_or_default());
        data.seconds = seconds.unwrap_or_else(|| number(&settings, "popup_seconds"));
        data.colors = [color("bg"), color("text"), color("accent")];
        data.corner = text(&settings, "popup_corner").into();
        data.sound = sound.unwrap_or_else(|| flag(&settings, "sound"));
        self.post(move || sys::popup(data));
    }

    // ---------------- отложенные письма и уборка ----------------
    /// Два списка: "snoozed" (отложенные) и "letters" (письма с кодами для уборки).
    fn load_later(&self, key: &str) -> Value {
        store::load(&self.folder.join("later.bin"))[key].as_array().map_or(json!([]), |rows| json!(rows))
    }

    fn change_list(&self, key: &str, edit: impl FnOnce(&mut Vec<Value>)) {
        let _guard = self.later.lock().unwrap();
        let path = self.folder.join("later.bin");
        let mut data = store::load(&path);
        if !data.is_object() {
            data = json!({});
        }
        let mut rows = data[key].as_array().cloned().unwrap_or_default();
        edit(&mut rows);
        data[key] = rows.into();
        let _ = store::save(&path, &data);
    }

    fn change_later(&self, edit: impl FnOnce(&mut Vec<Value>)) {
        self.change_list("snoozed", edit);
    }

    fn remember_letter(&self, item: &Found) {
        self.change_list("letters", |rows| {
            if !rows.iter().any(|r| r["message_id"] == item.message_id.as_str()) {
                rows.push(json!({"account": item.account, "folder": item.folder, "message_id": item.message_id, "time": item.received}));
            }
            let extra = rows.len().saturating_sub(2000);
            rows.drain(..extra);
        });
    }

    fn browser(&self, address: &str) -> Option<Browser> {
        let mailbox = self.mailbox(&self.accounts.find(address).ok()?).ok()?;
        let (name, secret, host) = (mailbox.address, mailbox.secret, mailbox.host);
        Some(Browser::new(move || Mailbox::new(&name, secret.clone(), &host).login()))
    }

    fn housekeeping(self: Arc<Self>) {
        let mut rounds = 0u64;
        loop {
            thread::sleep(Duration::from_secs(if cfg!(feature = "fake") { 1 } else { 10 }));
            let old = self.clear.lock().unwrap().take_if(|(_, time)| now() >= *time);
            if let Some((code, _)) = old {
                self.post(move || sys::clear_clipboard(&code));
            }
            let due = |row: &Value| row["until"].as_f64().is_none_or(|time| time <= now());
            for item in self.load_later("snoozed").as_array().into_iter().flatten().filter(|r| due(r)) {
                let field = |key: &str| item[key].as_str().unwrap_or_default().to_string();
                let found = Found {
                    sender: field("sender"), subject: field("subject"), account: field("account"), folder: field("folder"),
                    uid: item["uid"].as_u64().unwrap_or(0) as u32, message_id: field("message_id"), ..Found::default()
                };
                self.show_letter(&found);
                self.change_later(|rows| rows.retain(|r| r["message_id"] != item["message_id"] || !due(r)));
            }
            rounds += 1;
            if rounds % 60 == if cfg!(feature = "fake") { 3 } else { 6 } {
                self.trash_old_codes();
            }
        }
    }

    /// Старые письма с кодами: только те, где код нашла сама программа, и только в корзину.
    fn trash_old_codes(&self) {
        let days = number(&self.rules.read().unwrap().settings, "trash_codes_days");
        if days == 0 {
            return;
        }
        let limit = now() - days as f64 * 86_400.0;
        let rows = self.load_later("letters");
        let mut groups: HashMap<(String, String), Vec<String>> = HashMap::new();
        for row in rows.as_array().into_iter().flatten().filter(|r| r["time"].as_f64().is_some_and(|t| t < limit)) {
            let field = |key: &str| row[key].as_str().unwrap_or_default().to_string();
            groups.entry((field("account"), field("folder"))).or_default().push(field("message_id"));
        }
        for ((account, folder), ids) in groups {
            let Some(browser) = self.browser(&account) else { continue };
            let moved = guarded(|| {
                let mut uids = Vec::new();
                for id in &ids {
                    uids.extend(browser.find_id(&folder, id)?);
                }
                browser.move_to(&folder, &uids, "trash")
            });
            browser.close();
            if moved.is_ok() {
                self.change_list("letters", |rows| rows.retain(|r| !ids.iter().any(|id| r["message_id"] == id.as_str())));
            }
        }
    }
}

fn listed(settings: &Settings, key: &str, item: &Found) -> bool {
    let rows = settings[key].as_array().into_iter().flatten();
    rows.filter_map(Value::as_str).any(|rule| fits(rule, &item.sender, &item.address))
}

pub fn run(folder: &Path, show_window: bool) {
    if sys::first_copy(&instance_name(folder)) {
        return Arc::new(Agent::new(folder)).start(show_window);
    }
    // уже запущено: просто показать окно
    for _ in 0..10 {
        if ipc::ask(folder, json!({"command": "show"})).is_some() {
            return;
        }
        thread::sleep(Duration::from_millis(200));
    }
    sys::message_box(&tr("Уже работает прежняя версия программы. Закройте её: значок возле часов, правая кнопка, «Выход»."));
}
