//! Слежение за ящиком: только чтение, ищем новые письма с кодами.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use mail_parser::{Message, MessageParser, MessagePart};
use serde_json::Value;

use crate::accounts::Secret;
use crate::browse::{parse_folders, raw_header};
use crate::clues;
use crate::config::Settings;
use crate::error::{Error, Result};
use crate::extract::html_to_text;
use crate::imap::Imap;
use crate::pattern;
use crate::util::{imap_day, now};

/// При запуске показываем коды не старше.
pub const HISTORY: f64 = 15.0 * 60.0;
/// Окошко только для писем не старше.
const FRESH: f64 = 3.0 * 60.0;

/// Новое письмо и всё, что программа о нём поняла.
#[derive(Debug, Clone, Default)]
pub struct Found {
    pub code: String,
    /// Кнопка входа из письма без кода: надпись и адрес.
    pub link: Option<(String, String)>,
    pub sender: String,
    pub address: String,
    pub subject: String,
    pub account: String,
    pub folder: String,
    pub uid: u32,
    pub message_id: String,
    pub warning: Option<String>,
    /// Сколько минут код живёт, если письмо говорит.
    pub minutes: Option<u64>,
    pub received: i64,
    /// Пришло только что: показать окошко и скопировать.
    pub fresh: bool,
}

/// Правила человека, нужные при разборе письма.
#[derive(Default)]
pub struct Rules {
    pub settings: Settings,
    pub addons: Vec<Value>,
}

pub struct Mailbox {
    pub address: String,
    pub secret: Secret,
    pub host: String,
    pub conn: Option<Imap>,
    pub folders: Vec<String>,
    /// Папка -> последний просмотренный UID.
    seen: HashMap<String, u32>,
    first_pass: bool,
    pub junk_at: Option<Instant>,
}

/// При частой проверке спам смотрим реже: там коды бывают редко.
const JUNK_EVERY: Duration = Duration::from_secs(5);

impl Mailbox {
    pub fn new(address: &str, secret: Secret, host: &str) -> Mailbox {
        Mailbox {
            address: address.into(),
            secret,
            host: host.into(),
            conn: None,
            folders: vec!["INBOX".into()],
            seen: HashMap::new(),
            first_pass: true,
            junk_at: None,
        }
    }

    /// Открыть соединение и войти.
    pub fn login(&self) -> Result<Imap> {
        let mut conn = Imap::connect(&self.host)?;
        conn.login(&self.address, &self.secret)?;
        Ok(conn)
    }

    /// Проверить, что ящик пускает.
    pub fn check(&self) -> Result<()> {
        self.login()?.logout();
        Ok(())
    }

    pub fn close(&mut self) {
        if let Some(mut conn) = self.conn.take() {
            conn.logout();
        }
    }

    pub fn poll(&mut self, rules: &Rules) -> Result<Vec<Found>> {
        let mut conn = match self.conn.take() {
            Some(conn) => conn,
            None => {
                let mut conn = self.login()?;
                let list = conn.list()?.unwrap_or_default();
                let junk = parse_folders(&list, false).into_iter().find(|f| f.role == "junk");
                // входящие последними: сразу после них сервер может сам сообщать о новых письмах
                self.folders = junk.map(|f| f.id).into_iter().chain(["INBOX".into()]).collect();
                conn
            }
        };
        let mut results = Vec::new();
        for folder in self.folders.clone() {
            if folder != "INBOX" {
                if self.junk_at.is_some_and(|at| at.elapsed() < JUNK_EVERY) {
                    continue;
                }
                self.junk_at = Some(Instant::now());
            }
            results.extend(self.poll_folder(&mut conn, &folder, rules)?);
        }
        pattern::forget();
        self.first_pass = false;
        self.conn = Some(conn); // при ошибке соединение выбрасываем
        Ok(results)
    }

    /// Умеет ли сервер сам сообщать о письмах.
    pub fn can_push(&self) -> bool {
        self.conn.as_ref().is_some_and(|c| c.can("IDLE"))
    }

    /// Ждать сигнала сервера. Звать сразу после poll().
    pub fn wait(&mut self, time: Duration, stop: impl Fn() -> bool) -> Result<bool> {
        let mut conn = self.conn.take().ok_or(Error::Abort)?;
        let news = conn.idle(time, stop)?;
        self.conn = Some(conn);
        Ok(news)
    }

    fn poll_folder(&mut self, conn: &mut Imap, folder: &str, rules: &Rules) -> Result<Vec<Found>> {
        if !conn.select(folder, true)? {
            return Ok(Vec::new());
        }
        let last = self.seen.get(folder).copied();
        let mut uids = match last {
            None => conn.search(&format!("SINCE {}", imap_day(now() as i64 - 86_400)), None)?,
            Some(last) => conn.search(&format!("UID {}:*", last.saturating_add(1)), None)?,
        };
        // на «n:*» сервер всегда отдаёт хотя бы последнее письмо
        uids.retain(|uid| last.is_none_or(|last| *uid > last));
        uids.drain(..uids.len().saturating_sub(20));
        if last.is_none() && uids.is_empty() {
            let newest = conn.search("ALL", None)?.last().copied().unwrap_or(0);
            self.seen.insert(folder.into(), newest);
            return Ok(Vec::new());
        }
        let mut results = Vec::new();
        for uid in uids {
            results.extend(self.read(conn, folder, uid, rules)?);
            self.seen.insert(folder.into(), uid);
        }
        Ok(results)
    }

    fn read(&self, conn: &mut Imap, folder: &str, uid: u32, rules: &Rules) -> Result<Option<Found>> {
        let Some(meta) = conn.fetch(&uid.to_string(), "(UID INTERNALDATE)")?.and_then(|r| r.into_iter().next()) else {
            return Ok(None);
        };
        let received = meta.date().unwrap_or(now() as i64);
        let age = now() - received as f64;
        if self.first_pass && age > HISTORY {
            return Ok(None);
        }
        // BODY.PEEK не помечает письмо прочитанным; хватает первых 300 КБ
        let raw = conn.fetch(&uid.to_string(), "(BODY.PEEK[]<0.300000>)")?;
        let Some(raw) = raw.and_then(|r| r.into_iter().find_map(|r| r.data.into_iter().next())) else {
            return Ok(None);
        };
        let mut found = understand(&raw, rules);
        found.account = self.address.clone();
        found.folder = folder.into();
        found.uid = uid;
        found.received = received;
        found.fresh = age <= FRESH;
        Ok(Some(found))
    }
}

/// Разобрать письмо по правилам: код, кнопка входа, срок, подозрения.
pub fn understand(raw: &[u8], rules: &Rules) -> Found {
    let Some(message) = MessageParser::new().parse(raw) else { return Found::default() };
    let (sender, address) = sender_of(&message);
    let (_, subject, body) = parse_message(raw);
    let on = |key: &str| rules.settings.get(key).and_then(Value::as_bool).unwrap_or(false);
    let code = clues::code_of(&rules.settings, &rules.addons, &sender, &address, &subject, &body);
    let mailing = !raw_header(&message, "List-Unsubscribe").is_empty();
    let link = (code.is_none() && !mailing && on("confirm_links"))
        .then(|| clues::confirm_link(&subject, &texts(&message).1.join("\n"))).flatten();
    Found {
        minutes: code.as_ref().or(link.as_ref().map(|l| &l.0)).and_then(|_| clues::minutes_of(&format!("{subject}\n{body}"))),
        warning: on("check_fraud").then(|| clues::warning_of(&sender, &address, &raw_header(&message, "Authentication-Results"))).flatten(),
        message_id: raw_header(&message, "Message-ID"),
        code: code.unwrap_or_default(),
        link, sender, address, subject,
        ..Found::default()
    }
}

// ---------------- разбор письма ----------------
/// (имя или адрес, адрес)
pub fn sender_of(message: &Message) -> (String, String) {
    let Some(from) = message.from().and_then(|list| list.first()) else { return Default::default() };
    let address = from.address().unwrap_or_default().to_string();
    let name = from.name().map(str::trim).filter(|name| !name.is_empty()).unwrap_or(&address).to_string();
    (name, address)
}

fn is_type(part: &MessagePart, subtype: &str) -> bool {
    match part.content_type() {
        Some(_) => part.is_content_type("text", subtype),
        None => subtype == "plain" && part.is_text(),
    }
}

pub fn is_attached(part: &MessagePart) -> bool {
    part.content_disposition().is_some_and(|d| d.ctype().eq_ignore_ascii_case("attachment"))
}

/// Видимые тексты письма: (обычные, в HTML). Вложенные письма тоже считаются.
pub fn texts(message: &Message) -> (Vec<String>, Vec<String>) {
    let (mut plain, mut rich) = (Vec::new(), Vec::new());
    for part in message.parts().filter(|p| !p.is_multipart() && !p.is_message() && !is_attached(p)) {
        let list = if is_type(&part, "plain") {
            &mut plain
        } else if is_type(&part, "html") {
            &mut rich
        } else {
            continue;
        };
        if let Some(text) = part.text() {
            list.push(text.into_owned());
        }
    }
    (plain, rich)
}

/// (отправитель, тема, текст)
pub fn parse_message(raw: &[u8]) -> (String, String, String) {
    let Some(message) = MessageParser::new().parse(raw) else { return Default::default() };
    let (plain, rich) = texts(&message);
    let mut body = plain.join("\n");
    if !rich.is_empty() {
        body = format!("{}\n{body}", html_to_text(&rich.join("\n")));
    }
    (sender_of(&message).0, message.subject().unwrap_or_default().to_string(), body)
}
