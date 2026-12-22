//! Отправка ответов по SMTP и отписка от рассылок.

use std::io::{BufRead, BufReader, Read, Write};
use std::time::Duration;

use base64::prelude::{Engine, BASE64_STANDARD};
use serde_json::{json, Value};

use crate::accounts::Secret;
use crate::error::{Error, Result};
use crate::http::{decode, parse_url};
use crate::net::{self, Stream};
use crate::util::{mail_date, now};

/// Где имя сервера отправки не получается простой заменой imap. на smtp.
pub fn smtp_host(imap_host: &str) -> String {
    match imap_host {
        "outlook.office365.com" => "smtp.office365.com".into(),
        "imap.gmx.com" => "mail.gmx.com".into(),
        "imap.gmx.net" => "mail.gmx.net".into(),
        "secureimap.t-online.de" => "securesmtp.t-online.de".into(),
        "in.virgilio.it" => "out.virgilio.it".into(),
        "imaps.bluewin.ch" => "smtpauths.bluewin.ch".into(),
        _ => imap_host.strip_prefix("imap.").map_or(imap_host.into(), |rest| format!("smtp.{rest}")),
    }
}

/// Перевод строки в заголовке позволил бы подсунуть чужие заголовки.
fn clean(value: &str) -> String {
    value.split(|c: char| c.is_control()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ").trim().into()
}

/// Письмо, готовое к отправке.
#[derive(Debug)]
pub struct Letter {
    pub sender: String,
    pub people: Vec<String>,
    pub text: String,
}

/// Адреса из строки вида «Боб <bob@b.com>, ann@a.com».
fn addresses(line: &str) -> Option<Vec<String>> {
    let (mut parts, mut quoted, mut angle) = (vec![String::new()], false, false);
    for c in line.chars() {
        match c {
            '"' => quoted = !quoted,
            '<' if !quoted => angle = true,
            '>' if !quoted => angle = false,
            _ => {}
        }
        if matches!(c, ',' | ';') && !quoted && !angle {
            parts.push(String::new());
        } else {
            parts.last_mut()?.push(c);
        }
    }
    let mut people = Vec::new();
    for part in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        let address = match part.rsplit_once('<') {
            Some((_, rest)) => rest.strip_suffix('>')?.trim(),
            None => part,
        };
        let (name, domain) = address.split_once('@')?;
        let good = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_graphic() && !"<>@,;\"()".contains(c));
        if !good(name) || !good(domain) {
            return None;
        }
        people.push(address.to_string());
    }
    (!people.is_empty()).then_some(people)
}

/// Заголовок с русскими буквами: куски base64, каждый короче 75 знаков.
fn encode_header(value: &str) -> String {
    if value.is_ascii() {
        return fold(value);
    }
    let mut chunks = vec![String::new()];
    for c in value.chars() {
        if chunks.last().unwrap().len() + c.len_utf8() > 42 {
            chunks.push(String::new());
        }
        chunks.last_mut().unwrap().push(c);
    }
    chunks.iter().map(|c| format!("=?utf-8?B?{}?=", BASE64_STANDARD.encode(c))).collect::<Vec<_>>().join("\r\n ")
}

/// Длинные заголовки переносим по пробелам.
fn fold(value: &str) -> String {
    let (mut out, mut width) = (String::new(), 20);
    for word in value.split(' ').filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            let wrap = width + word.len() > 76;
            out.push_str(if wrap { "\r\n " } else { " " });
            width = if wrap { 0 } else { width };
        }
        out.push_str(word);
        width += word.len() + 1;
    }
    out
}

pub fn random_id() -> String {
    // у каждого HashMap свой случайный ключ от системы
    use std::hash::{BuildHasher, Hasher};
    let part = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:x}{:016x}{:016x}", (now() * 1000.0) as u64, part(), part())
}

/// Что написал человек.
#[derive(Default)]
pub struct Draft {
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub text: String,
    pub reply_id: String,
    pub references: String,
    /// Имя файла и содержимое.
    pub files: Vec<(String, Vec<u8>)>,
}

/// Больше почтовые серверы обычно не принимают.
pub const FILES_LIMIT: usize = 25 << 20;

fn base64_lines(data: &[u8]) -> String {
    let text = BASE64_STANDARD.encode(data);
    let mut out = String::with_capacity(text.len() + text.len() / 38);
    for line in text.as_bytes().chunks(76) {
        out.push_str(std::str::from_utf8(line).unwrap_or_default());
        out.push_str("\r\n");
    }
    out
}

pub fn compose(sender: &str, draft: &Draft) -> Result<Letter> {
    let Draft { subject, text, reply_id, references, files, .. } = draft;
    let wrong = || Error::text("Проверьте адрес получателя");
    let people = |line: &str| {
        let line = clean(line);
        if line.is_empty() { Ok(Vec::new()) } else { addresses(&line).ok_or_else(wrong) }
    };
    let (to, cc, bcc) = (people(&draft.to)?, people(&draft.cc)?, people(&draft.bcc)?);
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err(wrong());
    }
    if text.trim().is_empty() && files.is_empty() {
        return Err(Error::text("Письмо пустое"));
    }
    if files.iter().map(|(_, data)| data.len()).sum::<usize>() > FILES_LIMIT {
        return Err(Error::text("Вложения больше 25 МБ: почта такое не примет"));
    }
    let sender = clean(sender);
    let domain = sender.rsplit('@').next().unwrap_or("localhost");
    let mut head = vec![
        ("From", sender.clone()),
        ("To", if to.is_empty() { "undisclosed-recipients:;".into() } else { to.join(",\r\n ") }),
        ("Subject", encode_header(&clean(subject))),
        ("Date", mail_date(now() as i64)),
        ("Message-ID", format!("<{}@{domain}>", random_id())),
    ];
    if !cc.is_empty() {
        head.push(("Cc", cc.join(",\r\n ")));
    }
    let reply_id = clean(reply_id);
    if !reply_id.is_empty() {
        head.push(("In-Reply-To", fold(&reply_id)));
        head.push(("References", fold(&format!("{} {reply_id}", clean(references)))));
    }
    head.push(("MIME-Version", "1.0".into()));
    let body = text.replace("\r\n", "\n").trim_end_matches('\n').replace('\n', "\r\n") + "\r\n";
    let main = format!("Content-Type: text/plain; charset=\"utf-8\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{}", base64_lines(body.as_bytes()));
    let mut letter: String = head.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
    if files.is_empty() {
        letter.push_str(&main);
    } else {
        let edge = format!("=_{}", random_id());
        letter += &format!("Content-Type: multipart/mixed; boundary=\"{edge}\"\r\n\r\n--{edge}\r\n{main}");
        for (name, data) in files {
            let name = crate::http::form(&[("", &clean(name))]).split_off(1); // имя латиницей и %XX (RFC 2231)
            letter += &format!(
                "--{edge}\r\nContent-Type: application/octet-stream\r\nContent-Transfer-Encoding: base64\r\n\
                 Content-Disposition: attachment; filename*=UTF-8''{name}\r\n\r\n{}", base64_lines(data));
        }
        letter += &format!("--{edge}--\r\n");
    }
    let mut people = [to, cc, bcc].concat();
    let mut known = std::collections::HashSet::new();
    people.retain(|p| known.insert(p.to_lowercase()));
    Ok(Letter { sender, people, text: letter })
}

// ---------------- SMTP ----------------
struct Smtp {
    stream: BufReader<Box<dyn Stream>>,
    hello: String,
}

impl Smtp {
    fn over(stream: Box<dyn Stream>) -> Result<Smtp> {
        let mut smtp = Smtp { stream: BufReader::new(stream), hello: String::new() };
        if smtp.reply()?.0 != 220 {
            return Err(Error::Abort);
        }
        smtp.ehlo()?;
        Ok(smtp)
    }

    fn reply(&mut self) -> Result<(u32, String)> {
        let mut text = String::new();
        loop {
            let mut line = Vec::new();
            self.stream.by_ref().take(8192).read_until(b'\n', &mut line)?;
            let line = String::from_utf8_lossy(&line);
            let code = line.get(..3).and_then(|c| c.parse().ok()).ok_or(Error::Abort)?;
            text.push_str(line.get(4..).unwrap_or_default());
            if line.as_bytes().get(3) != Some(&b'-') {
                return Ok((code, text));
            }
            if text.len() > 1 << 20 {
                return Err(Error::Abort);
            }
        }
    }

    fn send(&mut self, data: &[u8]) -> Result<()> {
        self.stream.get_mut().write_all(data)?;
        Ok(self.stream.get_mut().flush()?)
    }

    fn command(&mut self, line: &str) -> Result<u32> {
        self.send(format!("{line}\r\n").as_bytes())?;
        Ok(self.reply()?.0)
    }

    fn ehlo(&mut self) -> Result<()> {
        self.send(b"EHLO [127.0.0.1]\r\n")?; // имя компьютера никому не сообщаем
        let (code, text) = self.reply()?;
        self.hello = text.to_uppercase();
        if code == 250 { Ok(()) } else { Err(Error::Abort) }
    }

    fn offers(&self, way: &str) -> bool {
        self.hello.lines().filter(|l| l.starts_with("AUTH")).any(|l| l.split([' ', '=']).any(|w| w.trim() == way))
    }

    fn login(&mut self, address: &str, secret: &Secret) -> Result<bool> {
        let b64 = |text: String| BASE64_STANDARD.encode(text);
        match secret {
            Secret::Token(token) => {
                let auth = b64(format!("user={address}\x01auth=Bearer {}\x01\x01", token()?));
                let mut code = self.command(&format!("AUTH XOAUTH2 {auth}"))?;
                if code == 334 {
                    code = self.command("")?;
                }
                Ok(code == 235)
            }
            Secret::Password(password) => {
                if (self.offers("PLAIN") || !self.offers("LOGIN"))
                    && self.command(&format!("AUTH PLAIN {}", b64(format!("\0{address}\0{password}"))))? == 235
                {
                    return Ok(true);
                }
                Ok(self.offers("LOGIN")
                    && self.command("AUTH LOGIN")? == 334
                    && self.command(&b64(address.into()))? == 334
                    && self.command(&b64(password.clone()))? == 235)
            }
        }
    }
}

const TIMEOUT: Duration = Duration::from_secs(15);

fn connect(host: &str) -> Result<Smtp> {
    if let Ok(smtp) = net::dial(host, 465, TIMEOUT).and_then(Smtp::over) {
        return Ok(smtp);
    }
    // порт 587 начинается без шифрования: включаем его до всего остального
    let mut plain = net::connect(&net::resolve(host, 587)?, TIMEOUT)?;
    let mut talk = Smtp { stream: BufReader::new(Box::new(plain.try_clone()?)), hello: String::new() };
    if talk.reply()?.0 != 220 {
        return Err(Error::Abort);
    }
    talk.ehlo()?;
    if talk.command("STARTTLS")? != 220 || !talk.stream.buffer().is_empty() {
        return Err(Error::Io("сервер не включил шифрование".into())); // без шифрования пароль не отправляем
    }
    drop(talk);
    plain.flush()?;
    let mut smtp = Smtp { stream: BufReader::new(net::secure(host, plain)?), hello: String::new() };
    smtp.ehlo()?;
    Ok(smtp)
}

pub fn send(address: &str, secret: &Secret, imap_host: &str, letter: &Letter) -> Result<()> {
    let mut smtp = connect(&smtp_host(imap_host))
        .map_err(|e| Error::text(format!("Сервер отправки не отвечает ({})", e.reason())))?;
    let failed = |e: Error| match e {
        Error::OAuth(_) | Error::Text(_) => e,
        _ => Error::text(format!("Отправить не получилось ({})", e.reason())),
    };
    if !smtp.login(address, secret).map_err(failed)? {
        return Err(Error::text("Почта не разрешила отправку: проверьте пароль приложения и доступ к SMTP"));
    }
    deliver(&mut smtp, letter).map_err(failed)?;
    let _ = smtp.command("QUIT"); // письмо уже принято
    Ok(())
}

fn deliver(smtp: &mut Smtp, letter: &Letter) -> Result<()> {
    let refused = |code: u32| Error::text(format!("Отправить не получилось (ответ сервера {code})"));
    match smtp.command(&format!("MAIL FROM:<{}>", letter.sender))? {
        250 => {}
        code => return Err(refused(code)),
    }
    for person in &letter.people {
        if !matches!(smtp.command(&format!("RCPT TO:<{person}>"))?, 250 | 251) {
            return Err(Error::text("Сервер не принял адрес получателя"));
        }
    }
    match smtp.command("DATA")? {
        354 => {}
        code => return Err(refused(code)),
    }
    // строка из одной точки означает конец письма: точки в начале строк удваиваем
    let body = letter.text.replace("\r\n.", "\r\n..");
    match smtp.command(&format!("{body}."))? {
        250 => Ok(()),
        code => Err(refused(code)),
    }
}

// ---------------- отписка ----------------
/// Разбор List-Unsubscribe: {"kind": "post"|"link"|"mail", ...} или {}.
pub fn unsubscribe_ways(header: &str, post: &str) -> Value {
    let links: Vec<String> = header
        .split('<')
        .skip(1)
        .filter_map(|part| part.split_once('>'))
        .map(|(link, _)| link.split_whitespace().collect())
        .collect();
    let find = |scheme: &str| links.iter().find(|l| l.to_lowercase().starts_with(scheme));
    let host = |url: &str| parse_url(url).map(|u| u.host.to_lowercase()).unwrap_or_default();
    let secure = find("https://");
    if let Some(url) = secure.filter(|_| post.trim().eq_ignore_ascii_case("List-Unsubscribe=One-Click")) {
        return json!({"kind": "post", "url": url, "host": host(url)});
    }
    if let Some(url) = secure.or_else(|| find("http://")) {
        return json!({"kind": "link", "url": url, "host": host(url)});
    }
    if let Some(link) = find("mailto:") {
        let (to, query) = link["mailto:".len()..].split_once('?').unwrap_or((&link["mailto:".len()..], ""));
        let field = |name: &str| {
            let mut pairs = query.split('&').filter_map(|pair| pair.split_once('='));
            let value = pairs.find(|(key, value)| key.eq_ignore_ascii_case(name) && !value.is_empty()).map(|(_, v)| v);
            value.map_or("unsubscribe".into(), |v| decode(&v.replace('+', " ")))
        };
        let to = decode(to);
        return json!({"kind": "mail", "to": to, "host": to, "subject": field("subject"), "body": field("body")});
    }
    json!({})
}

/// Отписка в один шаг (RFC 8058): без cookie, без переходов и только наружу.
pub fn unsubscribe_post(url: &str) -> Result<()> {
    let unsafe_link = || Error::text("Ссылка для отписки небезопасна");
    let parts = parse_url(url).filter(|u| u.scheme == "https" && !u.host.is_empty()).ok_or_else(unsafe_link)?;
    let good = |text: &str| text.bytes().all(|b| b.is_ascii_graphic());
    if !good(parts.host) || !good(&parts.path) {
        return Err(unsafe_link());
    }
    let silent = |e: Error| Error::text(format!("Сайт рассылки не отвечает ({})", e.reason()));
    let port = parts.port.unwrap_or(443);
    let found = net::resolve(parts.host, port).map_err(silent)?;
    if !found.iter().all(|address| net::is_global(address.ip())) {
        return Err(Error::text("Ссылка для отписки ведёт в локальную сеть, не открываю"));
    }
    // соединяемся ровно с проверенным адресом, второй раз имя не спрашиваем
    let status = post_status(&found, &parts.path, parts.host, port).map_err(silent)?;
    if status >= 400 {
        return Err(Error::text(format!("Сайт рассылки не принял отписку (ошибка {status})")));
    }
    Ok(())
}

fn post_status(found: &[std::net::SocketAddr], path: &str, host: &str, port: u16) -> Result<u32> {
    let mut stream = net::secure(host, net::connect(found, Duration::from_secs(20))?)?;
    let name = if host.contains(':') { format!("[{host}]") } else { host.to_string() };
    let place = if port == 443 { name } else { format!("{name}:{port}") };
    let body = "List-Unsubscribe=One-Click";
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {place}\r\nContent-Type: application/x-www-form-urlencoded\r\n\
         Content-Length: {}\r\nAccept: */*\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.flush()?;
    let mut line = String::new();
    BufReader::new(stream.take(4096)).read_line(&mut line)?;
    line.strip_prefix("HTTP/1.").and_then(|l| l.split(' ').nth(1)?.trim().parse().ok()).ok_or(Error::Abort)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mail_parser::MessageParser;

    fn compose(sender: &str, to: &str, subject: &str, text: &str, reply_id: &str, references: &str) -> Result<Letter> {
        let [to, subject, text, reply_id, references] = [to, subject, text, reply_id, references].map(str::to_string);
        super::compose(sender, &Draft { to, subject, text, reply_id, references, ..Draft::default() })
    }

    #[test]
    fn files_copies_and_hidden_people() {
        let draft = Draft {
            to: "a@x.com".into(), cc: "b@x.com, A@x.com".into(), bcc: "secret@x.com".into(), subject: "Файлы".into(), text: "Вот".into(),
            files: vec![("отчёт \"1\".txt".into(), "данные".into())], ..Draft::default()
        };
        let letter = super::compose("me@a.com", &draft).unwrap();
        assert_eq!(letter.people, ["a@x.com", "b@x.com", "secret@x.com"]);
        assert!(!letter.text.contains("secret"));
        let message = MessageParser::new().parse(letter.text.as_bytes()).unwrap();
        assert_eq!(message.body_text(0).unwrap(), "Вот\r\n");
        let part = message.attachments().next().unwrap();
        assert_eq!((part.attachment_name(), &*part.decoded()), (Some("отчёт \"1\".txt"), "данные".as_bytes()));
        assert!(super::compose("me@a.com", &Draft { text: "x".into(), ..Draft::default() }).is_err());
    }

    #[test]
    fn reply_headers() {
        let subject = "Re: Привет, это довольно длинная тема письма, чтобы она не влезла в одну строку";
        let letter = compose("me@a.com", "Боб <bob@b.com>", subject, "Текст\n.точка", "<1@b>", "<0@b>").unwrap();
        assert_eq!(letter.people, ["bob@b.com"]);
        assert!(letter.text.lines().all(|l| l.len() <= 78));
        let message = MessageParser::new().parse(letter.text.as_bytes()).unwrap();
        assert_eq!(message.subject(), Some(subject));
        assert_eq!(message.body_text(0).unwrap(), "Текст\r\n.точка\r\n");
        assert!(letter.text.contains("\r\nIn-Reply-To: <1@b>\r\nReferences: <0@b> <1@b>\r\n"));
    }

    #[test]
    fn header_injection_is_flattened() {
        let letter =
            compose("me@a.com", "bob@b.com", "Тема\r\nBcc: x@x.com", "Текст", "<1>\r\nBcc: y@y.com", "").unwrap();
        assert!(!letter.text.contains("\nBcc:"));
        assert!(compose("me@a.com", "bob@b.com>\r\nRCPT TO:<x@x.com", "t", "x", "", "").is_err());
    }

    #[test]
    fn bad_input() {
        for (to, text) in [("не адрес", "x"), ("", "x"), ("a@b.com", "  "), ("a@b@c", "x")] {
            assert!(compose("me@a.com", to, "t", text, "", "").is_err(), "{to}");
        }
        assert_eq!(compose("me@a.com", "\"A, B\" <a@b.com>; c@d.com", "t", "x", "", "").unwrap().people, ["a@b.com", "c@d.com"]);
    }

    #[test]
    fn smtp_hosts() {
        assert_eq!(smtp_host("imap.gmail.com"), "smtp.gmail.com");
        assert_eq!(smtp_host("poczta.o2.pl"), "poczta.o2.pl");
    }

    #[test]
    fn ways_to_unsubscribe() {
        let one = unsubscribe_ways("<mailto:u@x.com?subject=stop>, <https://x.com/u?a=1>", "List-Unsubscribe=One-Click");
        assert_eq!((&one["kind"], &one["host"]), (&json!("post"), &json!("x.com")));
        assert_eq!(unsubscribe_ways("<https://x.com/u>", "")["kind"], "link");
        let mail = unsubscribe_ways("<mailto:u@x.com?subject=stop>", "");
        assert_eq!((&mail["kind"], &mail["to"], &mail["subject"]), (&json!("mail"), &json!("u@x.com"), &json!("stop")));
        assert_eq!(unsubscribe_ways("<file:///c:/x>", "List-Unsubscribe=One-Click"), json!({}));
    }

    #[test]
    fn unsubscribe_never_goes_to_local_network() {
        for url in ["https://127.0.0.1/x", "https://192.168.0.1/x", "http://example.com/x", "https://[::1]/x", "https://[::ffff:10.0.0.1]/"] {
            assert!(unsubscribe_post(url).is_err(), "{url}");
        }
    }
}
