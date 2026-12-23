//! Просмотр почты: папки, список писем, чтение и перемещение.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::prelude::{Engine, BASE64_STANDARD, BASE64_STANDARD_NO_PAD};
use mail_parser::{Message, MessageParser, MessagePart};
use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::extract::{find_code, html_to_text, remove_elements, replace_tags};
use crate::imap::{quote, Imap, Reply};
use crate::clues::{code_of, confirm_link, host_of, warning_of};
use crate::mail::{is_attached, sender_of, texts, Rules};
use crate::send::unsubscribe_ways;

/// (роль, подпись, флаг IMAP, запасные имена)
const ROLES: &[(&str, &str, &str, &[&str])] = &[
    ("inbox", "Входящие", "", &[]),
    ("flagged", "Помеченные", "\\flagged", &[]),
    ("important", "Важные", "\\important", &[]),
    ("sent", "Отправленные", "\\sent", &["sent", "отправленные"]),
    ("drafts", "Черновики", "\\drafts", &["drafts", "черновики"]),
    ("all", "Вся почта", "\\all", &[]),
    ("archive", "Архив", "\\archive", &["archive", "архив"]),
    ("junk", "Спам", "\\junk", &["spam", "junk", "спам"]),
    ("trash", "Корзина", "\\trash", &["trash", "deleted", "deleted items", "корзина"]),
];
/// Вкладки Gmail: это не папки, а поиск по входящим.
const CATEGORIES: &[(&str, &str)] = &[("promotions", "Реклама"), ("social", "Соцсети"), ("updates", "Оповещения")];

#[derive(Debug, Clone, PartialEq)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub role: &'static str,
}

impl Folder {
    pub fn json(&self) -> Value {
        json!({"id": self.id, "name": self.name, "role": self.role})
    }
}

pub fn role_name(role: &str) -> &'static str {
    ROLES.iter().find(|r| r.0 == role).map_or("", |r| r.1)
}

/// Имена папок приходят в «изменённом UTF-7» (RFC 3501).
pub fn decode_folder(name: &str) -> String {
    let mut out = String::new();
    let mut rest = name;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let Some((code, tail)) = after.split_once('-') else {
            out.push('&');
            rest = after;
            continue;
        };
        if code.is_empty() {
            out.push('&');
        } else {
            let bytes = BASE64_STANDARD_NO_PAD.decode(code.replace(',', "/")).unwrap_or_default();
            let units: Vec<u16> = bytes.chunks_exact(2).map(|p| u16::from_be_bytes([p[0], p[1]])).collect();
            out.push_str(&String::from_utf16_lossy(&units));
        }
        rest = tail;
    }
    out + rest
}

/// `* LIST (флаги) "/" "имя"` -> (флаги, имя)
fn parse_list(reply: &Reply) -> Option<(Vec<String>, String)> {
    let (flags, rest) = reply.text.strip_prefix("* LIST (")?.split_once(')')?;
    let flags = flags.to_lowercase().split_whitespace().map(str::to_string).collect();
    let rest = rest.trim_start();
    // разделитель: NIL или знак в кавычках, возможно с косой чертой перед ним
    let name = match rest.strip_prefix('"') {
        Some(quoted) => {
            let mut chars = quoted.char_indices();
            loop {
                match chars.next()? {
                    (_, '\\') => _ = chars.next(),
                    (end, '"') => break &quoted[end + 1..],
                    _ => {}
                }
            }
        }
        None => rest.split_once(' ')?.1,
    };
    if let Some(literal) = reply.data.first() {
        return Some((flags, String::from_utf8_lossy(literal).into_owned()));
    }
    let name = name.trim();
    let name = match name.strip_prefix('"').and_then(|n| n.strip_suffix('"')) {
        Some(inner) => inner.replace("\\\"", "\"").replace("\\\\", "\\"),
        None => name.to_string(),
    };
    Some((flags, name))
}

pub fn parse_folders(listing: &[Reply], gmail: bool) -> Vec<Folder> {
    let mut found: Vec<Folder> = Vec::new();
    let mut custom = Vec::new();
    for (flags, id) in listing.iter().filter_map(parse_list) {
        if flags.iter().any(|f| f == "\\noselect" || f == "\\nonexistent") {
            continue;
        }
        let title = decode_folder(&id);
        let lower = title.to_lowercase();
        let role = if id.eq_ignore_ascii_case("INBOX") {
            Some("inbox")
        } else {
            let by_flag = ROLES.iter().find(|r| !r.2.is_empty() && flags.iter().any(|f| f == r.2));
            by_flag.or_else(|| ROLES.iter().find(|r| r.3.contains(&lower.as_str()))).map(|r| r.0)
        };
        match role {
            Some(role) if !found.iter().any(|f| f.role == role) => {
                found.push(Folder { id, name: role_name(role).into(), role });
            }
            _ => custom.push(Folder { id, name: title, role: "custom" }),
        }
    }
    found.sort_by_key(|f| ROLES.iter().position(|r| r.0 == f.role));
    if gmail {
        let tabs = CATEGORIES.iter().map(|(key, name)| Folder {
            id: format!("cat:{key}"), name: (*name).into(), role: "category",
        });
        let at = found.len().min(1);
        found.splice(at..at, tabs);
    }
    custom.sort_by_key(|f| f.name.to_lowercase());
    found.extend(custom);
    found
}

pub struct Attachment {
    pub name: String,
    pub data: Vec<u8>,
}

type Factory = Box<dyn Fn() -> Result<Imap> + Send + Sync>;

/// Отдельное соединение для окна, чтобы не мешать слежению за кодами.
pub struct Browser {
    factory: Factory,
    conn: Mutex<Option<Imap>>,
    folders: Mutex<Vec<Folder>>,
}

fn join(uids: &[u32]) -> String {
    uids.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

fn select(conn: &mut Imap, folder: &str, readonly: bool) -> Result<()> {
    let name = if folder.starts_with("cat:") { "INBOX" } else { folder };
    if conn.select(name, readonly)? { Ok(()) } else { Err(Error::text("папка не открывается")) }
}

fn fetch_raw(conn: &mut Imap, uid: u32) -> Result<Vec<u8>> {
    let replies = conn.fetch(&uid.to_string(), "(BODY.PEEK[]<0.15000000>)")?;
    replies
        .and_then(|r| r.into_iter().find_map(|r| r.data.into_iter().next()))
        .ok_or_else(|| Error::text("письмо не найдено"))
}

impl Browser {
    pub fn new(factory: impl Fn() -> Result<Imap> + Send + Sync + 'static) -> Browser {
        Browser { factory: Box::new(factory), conn: Mutex::new(None), folders: Mutex::default() }
    }

    pub fn close(&self) {
        if let Some(mut conn) = self.conn.lock().unwrap_or_else(|broken| broken.into_inner()).take() {
            conn.logout();
        }
    }

    fn run<T>(&self, action: impl Fn(&mut Imap) -> Result<T>) -> Result<T> {
        // сбой посреди команды: такое соединение уже не годится, берём новое
        let mut guard = self.conn.lock().unwrap_or_else(|broken| {
            self.conn.clear_poison();
            let mut guard = broken.into_inner();
            *guard = None;
            guard
        });
        let mut again = false;
        loop {
            let result = match guard.as_mut() {
                Some(conn) => action(conn),
                None => (self.factory)().and_then(|conn| action(guard.insert(conn))),
            };
            match result {
                // сервер закрыл простаивающее соединение: пробуем заново один раз
                Err(error) if error.is_connection() => {
                    *guard = None;
                    if again {
                        return Err(error);
                    }
                    again = true;
                }
                result => return result,
            }
        }
    }

    pub fn folders(&self) -> Result<Vec<Folder>> {
        let found = self.run(|conn| {
            let listing = conn.list()?.ok_or_else(|| Error::text("не получил список папок"))?;
            Ok(parse_folders(&listing, conn.is_gmail()))
        })?;
        *self.folders.lock().unwrap() = found.clone();
        Ok(found)
    }

    fn known_folders(&self) -> Result<Vec<Folder>> {
        let known = self.folders.lock().unwrap().clone();
        if known.is_empty() { self.folders() } else { Ok(known) }
    }

    pub fn by_role(&self, role: &str) -> Result<Option<String>> {
        if role == "inbox" {
            return Ok(Some("INBOX".into()));
        }
        Ok(self.known_folders()?.into_iter().find(|f| f.role == role).map(|f| f.id))
    }

    /// Где искать по всей почте: спам и корзину пропускаем.
    pub fn search_folders(&self) -> Result<Vec<String>> {
        let folders = self.known_folders()?;
        if let Some(all) = folders.iter().find(|f| f.role == "all") {
            return Ok(vec![all.id.clone()]); // у Gmail «Вся почта» уже содержит все письма
        }
        let skip = ["junk", "trash", "category", "flagged", "important"];
        Ok(folders.into_iter().filter(|f| !skip.contains(&f.role)).take(40).map(|f| f.id).collect())
    }

    /// UID писем папки от новых к старым.
    ///
    /// `filter`: через запятую unseen, files, week.
    pub fn search(&self, folder: &str, query: &str, filter: &str) -> Result<Vec<u32>> {
        self.run(|conn| {
            select(conn, folder, true)?;
            let mut only = String::new();
            for name in filter.split(',') {
                only += &match name {
                    "unseen" => "UNSEEN ".to_string(),
                    "week" => format!("SINCE {} ", crate::util::imap_day(crate::util::now() as i64 - 7 * 86_400)),
                    "files" if conn.is_gmail() => "X-GM-RAW \"has:attachment\" ".into(),
                    "files" => "HEADER Content-Type \"multipart/mixed\" ".into(),
                    _ => continue,
                };
            }
            let mut uids = if !query.is_empty() {
                // запрос уходит отдельным блоком: кавычки и русские буквы не ломают команду
                let field = if conn.is_gmail() { "X-GM-RAW" } else { "TEXT" };
                conn.search(&format!("CHARSET UTF-8 {only}{field}"), Some(query.as_bytes()))?
            } else if let Some(category) = folder.strip_prefix("cat:") {
                conn.search(&format!("{only}X-GM-RAW {}", quote(&format!("category:{category}"))), None)?
            } else {
                conn.search(if only.is_empty() { "ALL" } else { only.trim_end() }, None)?
            };
            uids.reverse();
            Ok(uids)
        })
    }

    pub fn headers(&self, folder: &str, uids: &[u32]) -> Result<Vec<Value>> {
        self.run(|conn| {
            select(conn, folder, true)?;
            let what = "(UID FLAGS INTERNALDATE BODY.PEEK[HEADER.FIELDS (FROM SUBJECT MESSAGE-ID REFERENCES IN-REPLY-TO CONTENT-TYPE)])";
            let replies = conn.fetch(&join(uids), what)?.ok_or_else(|| Error::text("не получил письма"))?;
            let rows: Vec<(u32, Value)> = replies.iter().filter_map(|r| Some((r.uid()?, header_row(r)?))).collect();
            Ok(uids.iter().filter_map(|uid| rows.iter().find(|(u, _)| u == uid)).map(|(_, row)| row.clone()).collect())
        })
    }

    /// Вся переписка, где упоминается письмо `root`: и полученные, и отправленные.
    pub fn thread(&self, root: &str) -> Result<Vec<Value>> {
        let roles = ["inbox", "sent", "all", "archive"];
        let places: Vec<String> = self.known_folders()?.into_iter().filter(|f| roles.contains(&f.role)).map(|f| f.id).collect();
        let mut found: Vec<Value> = Vec::new();
        for folder in places {
            let root = quote(root);
            let uids = self.run(|conn| {
                select(conn, &folder, true)?;
                conn.search(&format!("OR HEADER Message-ID {root} HEADER References {root}"), None)
            })?;
            let last = &uids[uids.len().saturating_sub(50)..];
            if last.is_empty() {
                continue;
            }
            for mut row in self.headers(&folder, last)? {
                if !found.iter().any(|r| r["message_id"] == row["message_id"]) {
                    row["folder"] = folder.as_str().into();
                    found.push(row);
                }
            }
        }
        found.sort_by_key(|r| r["date"].as_i64());
        Ok(found)
    }

    /// Кто пишет во входящие: (письмо, имя, адрес, как отписаться). Последние 3000 писем.
    pub fn senders(&self) -> Result<Vec<(u32, String, String, Value)>> {
        self.run(|conn| {
            select(conn, "INBOX", true)?;
            let uids = conn.search("ALL", None)?;
            let mut rows = Vec::new();
            for part in uids[uids.len().saturating_sub(3000)..].chunks(500) {
                let what = "(UID BODY.PEEK[HEADER.FIELDS (FROM LIST-UNSUBSCRIBE LIST-UNSUBSCRIBE-POST)])";
                for reply in conn.fetch(&join(part), what)?.unwrap_or_default() {
                    let (Some(uid), Some(raw)) = (reply.uid(), reply.data.first()) else { continue };
                    let Some(message) = MessageParser::new().parse_headers(raw) else { continue };
                    let (name, address) = sender_of(&message);
                    let way = unsubscribe_ways(&raw_header(&message, "List-Unsubscribe"), &raw_header(&message, "List-Unsubscribe-Post"));
                    rows.push((uid, name, address.to_lowercase(), way));
                }
            }
            Ok(rows)
        })
    }

    /// Само вложение: имя, тип и содержимое.
    pub fn attachments(&self, folder: &str, uid: u32) -> Result<Vec<Attachment>> {
        let raw = self.run(|conn| {
            select(conn, folder, true)?;
            fetch_raw(conn, uid)
        })?;
        Ok(attachments_of(&parse(&raw)?).into_iter().map(|(name, part)| Attachment { name: safe_name(&name), data: part.decoded().into() }).collect())
    }

    pub fn append_sent(&self, message: &[u8]) -> Result<()> {
        if let Some(folder) = self.by_role("sent")? {
            self.run(|conn| conn.command(&format!("APPEND {} (\\Seen)", quote(&folder)), Some(message)).map(|_| ()))?;
        }
        Ok(())
    }

    pub fn read(&self, folder: &str, uid: u32, mark_seen: bool, rules: &Rules) -> Result<Value> {
        let raw = self.run(|conn| {
            select(conn, folder, !mark_seen)?;
            let raw = fetch_raw(conn, uid)?;
            if mark_seen {
                conn.command(&format!("UID STORE {uid} +FLAGS.SILENT (\\Seen)"), None)?;
            }
            Ok(raw)
        })?;
        read_message(&raw, rules)
    }

    pub fn save_attachment(&self, folder: &str, uid: u32, index: usize, target: &Path) -> Result<PathBuf> {
        let raw = self.run(|conn| {
            select(conn, folder, true)?;
            fetch_raw(conn, uid)
        })?;
        let message = parse(&raw)?;
        let (name, part) =
            attachments_of(&message).into_iter().nth(index).ok_or_else(|| Error::text("вложение не найдено"))?;
        std::fs::create_dir_all(target)?;
        let name = safe_name(&name);
        let mut path = target.join(&name);
        let (stem, dot) = match name.rfind('.') {
            Some(at) if at > 0 => name.split_at(at),
            _ => (name.as_str(), ""),
        };
        for number in 1.. {
            if !path.exists() {
                break;
            }
            path = target.join(format!("{stem} ({number}){dot}"));
        }
        std::fs::write(&path, part.decoded())?;
        Ok(path)
    }

    pub fn mark(&self, folder: &str, uids: &[u32], flag: &str, on: bool) -> Result<()> {
        let flag = match flag {
            "seen" => "\\Seen",
            "flagged" => "\\Flagged",
            _ => return Err(Error::text("неизвестная пометка")),
        };
        let sign = if on { '+' } else { '-' };
        self.run(|conn| {
            select(conn, folder, false)?;
            let done = conn.command(&format!("UID STORE {} {sign}FLAGS.SILENT ({flag})", join(uids)), None)?.0;
            if done { Ok(()) } else { Err(Error::text("почта не дала поменять пометку")) }
        })
    }

    /// Письмо по его постоянному имени: номера писем после перемещения меняются.
    pub fn find_id(&self, folder: &str, message_id: &str) -> Result<Vec<u32>> {
        if message_id.trim_matches(['<', '>', ' ']).len() < 5 {
            return Ok(Vec::new()); // пустой запрос нашёл бы все письма папки
        }
        self.run(|conn| {
            select(conn, folder, true)?;
            conn.search(&format!("HEADER Message-ID {}", quote(message_id)), None)
        })
    }

    /// Переместить в корзину, спам или входящие. Насовсем ничего не удаляется.
    pub fn move_to(&self, folder: &str, uids: &[u32], role: &str) -> Result<()> {
        if uids.is_empty() {
            return Ok(());
        }
        let target = self.known_folders()?.into_iter().find(|f| f.role == role);
        self.move_into(folder, uids, &target.ok_or_else(|| Error::text("у этой почты нет такой папки"))?.id)
    }

    /// Переместить в папку по её имени на сервере.
    pub fn move_into(&self, folder: &str, uids: &[u32], target: &str) -> Result<()> {
        let source = if folder.starts_with("cat:") { "INBOX" } else { folder };
        if target == source || uids.is_empty() {
            return Ok(());
        }
        let (ids, target) = (join(uids), quote(target));
        self.run(|conn| {
            select(conn, folder, false)?;
            let done = if conn.can("MOVE") {
                conn.command(&format!("UID MOVE {ids} {target}"), None)?.0
            } else if conn.can("UIDPLUS") {
                let copied = conn.command(&format!("UID COPY {ids} {target}"), None)?.0;
                if copied {
                    conn.command(&format!("UID STORE {ids} +FLAGS.SILENT (\\Deleted)"), None)?;
                    conn.command(&format!("UID EXPUNGE {ids}"), None)?; // только эти письма
                }
                copied
            } else {
                return Err(Error::text("сервер не умеет перемещать письма"));
            };
            if done { Ok(()) } else { Err(Error::text("переместить не получилось")) }
        })
    }
}

fn header_row(reply: &Reply) -> Option<Value> {
    let flags = reply.after("FLAGS", '(', ')').unwrap_or_default().to_lowercase();
    let raw = reply.data.first()?;
    let message = MessageParser::new().parse_headers(raw);
    let (sender, address) = message.as_ref().map(sender_of).unwrap_or_default();
    let subject = message.as_ref().and_then(|m| m.subject()).unwrap_or_default();
    let head = |name| message.as_ref().map(|m| raw_header(m, name)).unwrap_or_default();
    let (id, before) = (head("Message-ID"), head("References") + " " + &head("In-Reply-To"));
    Some(json!({
        "message_id": id, "thread": before.split_whitespace().next().unwrap_or(&id),
        "files": head("Content-Type").to_lowercase().starts_with("multipart/mixed"),
        "uid": reply.uid(), "sender": sender, "address": address, "subject": subject_or(subject),
        "date": reply.date().unwrap_or(0),
        "seen": flags.contains("\\seen"), "flagged": flags.contains("\\flagged"),
        "code": find_code(subject, ""),
    }))
}

fn subject_or(subject: &str) -> &str {
    if subject.is_empty() { "(без темы)" } else { subject }
}

fn parse(raw: &[u8]) -> Result<Message<'_>> {
    MessageParser::new().parse(raw).ok_or_else(|| Error::text("письмо пустое"))
}

fn attachments_of<'m>(message: &'m Message) -> Vec<(String, MessagePart<'m>)> {
    message
        .parts()
        .filter(|p| !p.is_multipart() && !p.is_message())
        .filter_map(|part| match part.attachment_name() {
            Some(name) if !name.is_empty() => Some((name.to_string(), part)),
            _ => is_attached(&part).then(|| ("вложение".to_string(), part)),
        })
        .collect()
}

/// Имя файла, безопасное для Windows.
pub fn safe_name(name: &str) -> String {
    let bad = |c: char| {
        "\\/:*?\"<>|".contains(c) || c < ' ' || ('\u{202a}'..='\u{202e}').contains(&c) || ('\u{2066}'..='\u{2069}').contains(&c)
    };
    let clean = name.replace(bad, "_");
    let clean = clean.trim_matches([' ', '.']);
    let stem = clean.split('.').next().unwrap_or_default().to_lowercase();
    let device = ["con", "prn", "aux", "nul"].contains(&stem.as_str())
        || (stem.len() == 4 && (stem.starts_with("com") || stem.starts_with("lpt")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    let full = if clean.is_empty() || device { format!("_{clean}") } else { clean.to_string() };
    let extra = full.chars().count().saturating_sub(120);
    full.chars().skip(extra).collect()
}

/// Значение заголовка без переносов строк, как написано.
pub fn raw_header(message: &Message, name: &'static str) -> String {
    let value = message.headers().get(name).map(|h| String::from_utf8_lossy(h.raw_value()).into_owned());
    value.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn read_message(raw: &[u8], rules: &Rules) -> Result<Value> {
    let message = parse(raw)?;
    let (plain, rich) = texts(&message);
    let rich = rich.join("\n");

    let mut markup = rich.clone();
    for part in message.parts() {
        let Some(kind) = part.content_type().filter(|t| t.ctype().eq_ignore_ascii_case("image")) else { continue };
        let Some(cid) = part.content_id().filter(|cid| !cid.is_empty()) else { continue };
        let link = format!("cid:{cid}");
        if markup.contains(&link) {
            // тип попадёт внутрь HTML, поэтому только буквы и цифры
            let subtype: String = kind.subtype().unwrap_or("png").chars()
                .filter(|c| c.is_ascii_alphanumeric() || "+-.".contains(*c)).collect();
            let data = format!("data:image/{};base64,{}", subtype.to_lowercase(), BASE64_STANDARD.encode(part.decoded()));
            markup = markup.replace(&link, &data);
        }
    }
    // без скриптов письмо всё равно не должно само куда-то уходить
    let markup = remove_elements(&markup, &["script", "iframe", "object"], true, "");
    let markup = replace_tags(&markup, &["meta", "base", "link", "script", "iframe", "object", "embed"], true, "");

    let mut text = plain.join("\n");
    if text.is_empty() {
        text = html_to_text(&rich);
    }
    let code_text = if markup.is_empty() { text.clone() } else { html_to_text(&remove_images(&markup)) };
    let (sender, address) = sender_of(&message);
    let subject = message.subject().unwrap_or_default();
    let reply_to = message.reply_to().and_then(|list| list.first()).and_then(|m| m.address()).unwrap_or(&address).to_string();
    let everyone: Vec<String> = message.to().into_iter().chain(message.cc())
        .flat_map(|list| list.mailboxes().filter_map(|m| m.address().map(str::to_string)).collect::<Vec<_>>()).collect();
    let code = code_of(&rules.settings, &rules.addons, &sender, &address, subject, &code_text);
    let link = if code.is_none() && raw_header(&message, "List-Unsubscribe").is_empty() { confirm_link(subject, &markup) } else { None };
    let warning = warning_of(&sender, &address, &raw_header(&message, "Authentication-Results"));
    let to: Vec<String> = message.to().into_iter().flat_map(|list| list.mailboxes().collect::<Vec<_>>()).map(|m| {
        let address = m.address().unwrap_or_default();
        m.name().map_or(address.to_string(), |name| format!("{name} <{address}>"))
    }).collect();
    Ok(json!({
        "sender": sender, "address": address, "to": to.join(", "),
        "subject": subject_or(subject), "html": markup, "text": text.trim(),
        "code": code, "code_text": code_text.chars().take(8000).collect::<String>(), "everyone": everyone,
        "link": link.as_ref().map(|(label, url)| json!({"label": label, "url": url, "host": host_of(url)})),
        "warning": warning,
        "reply_to": reply_to,
        "message_id": raw_header(&message, "Message-ID"), "references": raw_header(&message, "References"),
        "unsubscribe": unsubscribe_ways(&raw_header(&message, "List-Unsubscribe"), &raw_header(&message, "List-Unsubscribe-Post")),
        "files": attachments_of(&message).iter()
            .map(|(name, part)| json!({"name": name, "size": part.decoded_len()})).collect::<Vec<_>>(),
    }))
}

/// Для поиска кода картинки не нужны, а весят мегабайты.
fn remove_images(markup: &str) -> String {
    replace_tags(markup, &["img"], false, "")
}
