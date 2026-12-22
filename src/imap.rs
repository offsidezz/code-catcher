//! Маленький клиент IMAP: ровно те команды, которые нужны программе.

use std::io::{BufRead, BufReader, Read, Write};
use std::time::Duration;

use base64::prelude::{Engine, BASE64_STANDARD};

use crate::accounts::Secret;
use crate::error::{Error, Result};
use crate::net::{self, Stream};

const LINE_LIMIT: u64 = 32 << 20;
const LITERAL_LIMIT: u64 = 64 << 20;

/// Одна строка ответа: весь текст и отдельно вложенные блоки данных.
#[derive(Debug, Default)]
pub struct Reply {
    pub text: String,
    pub data: Vec<Vec<u8>>,
}

impl Reply {
    /// Значение в скобках или кавычках после имени: `FLAGS (...)`, `INTERNALDATE "..."`.
    pub fn after(&self, name: &str, open: char, close: char) -> Option<&str> {
        let start = self.text.find(&format!("{name} {open}"))? + name.len() + 2;
        let rest = &self.text[start..];
        rest.find(close).map(|end| &rest[..end])
    }

    pub fn uid(&self) -> Option<u32> {
        self.text.match_indices("UID ").find_map(|(at, _)| {
            let digits: String = self.text[at + 4..].chars().take_while(char::is_ascii_digit).collect();
            digits.parse().ok()
        })
    }

    pub fn date(&self) -> Option<i64> {
        crate::util::parse_internal_date(self.after("INTERNALDATE", '"', '"')?)
    }
}

pub struct Imap {
    stream: BufReader<Box<dyn Stream>>,
    tag: u32,
    capabilities: Vec<String>,
}

const TIMEOUT: Duration = Duration::from_secs(30);

/// Строка в кавычках. Переводы строк выкидываем: они начали бы новую команду.
pub fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars().filter(|c| !matches!(c, '\r' | '\n' | '\0')) {
        if matches!(c, '"' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out + "\""
}

impl Imap {
    pub fn connect(host: &str) -> Result<Imap> {
        Imap::over(net::dial(host, 993, TIMEOUT)?)
    }

    /// Поверх готового соединения (так же работают тесты).
    pub fn over(stream: Box<dyn Stream>) -> Result<Imap> {
        let mut imap = Imap { stream: BufReader::new(stream), tag: 0, capabilities: Vec::new() };
        let hello = imap.reply()?;
        if !hello.text.starts_with("* OK") && !hello.text.starts_with("* PREAUTH") {
            return Err(Error::Abort);
        }
        Ok(imap)
    }

    pub fn login(&mut self, address: &str, secret: &Secret) -> Result<()> {
        let ok = match secret {
            Secret::Password(password) => {
                self.command(&format!("LOGIN {} {}", quote(address), quote(password)), None)?.0
            }
            Secret::Token(token) => {
                let auth = format!("user={address}\x01auth=Bearer {}\x01\x01", token()?);
                self.exchange("AUTHENTICATE XOAUTH2", &[BASE64_STANDARD.encode(auth).as_bytes()])?.0
            }
        };
        if !ok {
            return Err(Error::Imap);
        }
        // после входа список возможностей другой: у Gmail только тут появляется MOVE
        let (_, replies) = self.command("CAPABILITY", None)?;
        if let Some(line) = replies.iter().find_map(|r| r.text.strip_prefix("* CAPABILITY ")) {
            self.capabilities = line.split_whitespace().map(str::to_uppercase).collect();
        }
        Ok(())
    }

    pub fn can(&self, capability: &str) -> bool {
        self.capabilities.iter().any(|c| c == capability)
    }

    pub fn is_gmail(&self) -> bool {
        self.can("X-GM-EXT-1")
    }

    /// Команда и, если нужно, блок данных в её конце. (успех, строки ответа)
    pub fn command(&mut self, command: &str, literal: Option<&[u8]>) -> Result<(bool, Vec<Reply>)> {
        match literal {
            Some(data) => self.exchange(&format!("{command} {{{}}}", data.len()), &[data]),
            None => self.exchange(command, &[]),
        }
    }

    fn exchange(&mut self, command: &str, answers: &[&[u8]]) -> Result<(bool, Vec<Reply>)> {
        self.tag += 1;
        let tag = format!("C{} ", self.tag);
        self.send(format!("{tag}{command}\r\n").as_bytes())?;
        let mut answers = answers.iter();
        let mut replies = Vec::new();
        loop {
            let reply = self.reply()?;
            if reply.text.starts_with('+') {
                // на лишний вопрос сервера отвечаем пустой строкой, тогда он объяснит отказ
                let answer = answers.next().copied().unwrap_or_default();
                self.send(&[answer, b"\r\n"].concat())?;
            } else if let Some(status) = reply.text.strip_prefix(&tag) {
                let word = status.split(' ').next().unwrap_or_default().to_uppercase();
                return if word == "BAD" { Err(Error::Imap) } else { Ok((word == "OK", replies)) };
            } else {
                replies.push(reply);
            }
        }
    }

    fn send(&mut self, data: &[u8]) -> Result<()> {
        self.stream.get_mut().write_all(data)?;
        Ok(self.stream.get_mut().flush()?)
    }

    fn reply(&mut self) -> Result<Reply> {
        let mut reply = Reply::default();
        loop {
            let mut line = Vec::new();
            self.stream.by_ref().take(LINE_LIMIT).read_until(b'\n', &mut line)?;
            if line.pop() != Some(b'\n') {
                return Err(Error::Abort);
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            let text = String::from_utf8_lossy(&line);
            let size = text.strip_suffix('}').and_then(|t| t.rsplit_once('{')).and_then(|(head, size)| {
                Some((head.len(), size.trim_end_matches('+').parse::<u64>().ok()?))
            });
            let Some((head, size)) = size else {
                reply.text.push_str(&text);
                return Ok(reply);
            };
            if size > LITERAL_LIMIT {
                return Err(Error::Abort);
            }
            reply.text.push_str(&text[..head]);
            let mut data = Vec::with_capacity(size as usize);
            self.stream.by_ref().take(size).read_to_end(&mut data)?;
            if data.len() as u64 != size {
                return Err(Error::Abort);
            }
            reply.data.push(data);
        }
    }

    /// Ждать, пока сервер сам не сообщит о новом письме (RFC 2177). `true`: письмо пришло.
    /// Раз в полторы секунды спрашиваем `stop`: не пора ли закончить.
    pub fn idle(&mut self, time: Duration, stop: impl Fn() -> bool) -> Result<bool> {
        self.tag += 1;
        let tag = format!("C{} ", self.tag);
        self.send(format!("{tag}IDLE\r\n").as_bytes())?;
        let mut news = false;
        loop {
            let reply = self.reply()?;
            if reply.text.starts_with('+') {
                break;
            }
            if reply.text.starts_with(&tag) {
                return Err(Error::Imap);
            }
            news |= reply.text.ends_with(" EXISTS");
        }
        let end = std::time::Instant::now() + time;
        self.stream.get_ref().set_patience(Duration::from_millis(1500))?;
        let waited = loop {
            if news || stop() || std::time::Instant::now() >= end {
                break Ok(());
            }
            // пробуем первый байт: пока его нет, строка не начата и ждать можно сколько угодно
            match self.stream.fill_buf() {
                Ok([]) => break Err(Error::Abort),
                Ok(_) => {}
                Err(e) if matches!(e.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => continue,
                Err(e) => break Err(e.into()),
            }
            let _ = self.stream.get_ref().set_patience(TIMEOUT);
            match self.reply() {
                Ok(reply) if reply.text.starts_with("* BYE") => break Err(Error::Abort),
                Ok(reply) => news |= reply.text.ends_with(" EXISTS"),
                Err(e) => break Err(e),
            }
            let _ = self.stream.get_ref().set_patience(Duration::from_millis(1500));
        };
        self.stream.get_ref().set_patience(TIMEOUT)?;
        waited?;
        self.send(b"DONE\r\n")?;
        loop {
            let reply = self.reply()?;
            if reply.text.starts_with(&tag) {
                return Ok(news);
            }
            news |= reply.text.ends_with(" EXISTS");
        }
    }

    // ---------------- частые команды ----------------
    /// Открыть папку. `false`: сервер отказал.
    pub fn select(&mut self, folder: &str, readonly: bool) -> Result<bool> {
        let verb = if readonly { "EXAMINE" } else { "SELECT" };
        Ok(self.command(&format!("{verb} {}", quote(folder)), None)?.0)
    }

    pub fn search(&mut self, what: &str, literal: Option<&[u8]>) -> Result<Vec<u32>> {
        let (ok, replies) = self.command(&format!("UID SEARCH {what}"), literal)?;
        if !ok {
            return Err(Error::text("поиск писем не удался"));
        }
        let lines = replies.iter().filter_map(|r| r.text.strip_prefix("* SEARCH"));
        let mut uids: Vec<u32> = lines.flat_map(str::split_whitespace).filter_map(|x| x.parse().ok()).collect();
        uids.sort_unstable();
        uids.dedup();
        Ok(uids)
    }

    /// Только сами письма, без посторонних сообщений сервера.
    pub fn fetch(&mut self, uids: &str, what: &str) -> Result<Option<Vec<Reply>>> {
        let (ok, replies) = self.command(&format!("UID FETCH {uids} {what}"), None)?;
        Ok(ok.then(|| replies.into_iter().filter(|r| r.text.contains(" FETCH (")).collect()))
    }

    pub fn list(&mut self) -> Result<Option<Vec<Reply>>> {
        let (ok, replies) = self.command("LIST \"\" \"*\"", None)?;
        Ok(ok.then(|| replies.into_iter().filter(|r| r.text.starts_with("* LIST ")).collect()))
    }

    pub fn logout(&mut self) {
        let _ = self.command("LOGOUT", None);
    }
}
