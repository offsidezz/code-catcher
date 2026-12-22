//! Ошибки и их объяснение по-русски.

use std::fmt;
use std::io;

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// Сервер оборвал разговор: стоит подключиться заново.
    Abort,
    /// Сервер почты отказал.
    Imap,
    /// Имя сервера не нашлось.
    Dns,
    /// Сертификат сервера не прошёл проверку.
    Cert,
    /// Сеть или диск, с краткой причиной.
    Io(String),
    /// Ошибка входа Microsoft: её код.
    OAuth(String),
    /// Готовый текст для показа.
    Text(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn text(text: impl Into<String>) -> Error {
        Error::Text(text.into())
    }

    /// Соединение испорчено, но новое может помочь.
    pub fn is_connection(&self) -> bool {
        matches!(self, Error::Abort | Error::Dns | Error::Cert | Error::Io(_))
    }

    /// Причина в скобках для сообщений вида «Не получилось (…)».
    pub fn reason(&self) -> String {
        match self {
            Error::Io(reason) | Error::Text(reason) => reason.clone(),
            Error::Dns => "сервер не найден".into(),
            Error::Cert => "сертификат не совпал".into(),
            Error::OAuth(code) => code.clone(),
            Error::Abort | Error::Imap => "сервер прервал разговор".into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Abort => f.write_str("Сервер разорвал соединение, повторю позже"),
            Error::Imap => f.write_str("Почта не пустила: проверьте пароль приложения и доступ по IMAP"),
            Error::Dns => f.write_str("Сервер не найден: проверьте интернет и адрес IMAP"),
            Error::Cert => f.write_str("Сертификат сервера не совпал, пароль не отправлен: проверьте адрес почты"),
            Error::Io(reason) => write!(f, "Нет связи ({reason})"),
            Error::OAuth(code) => write!(f, "Microsoft не пустил ({code}). Подключите ящик заново"),
            Error::Text(text) => f.write_str(text),
        }
    }
}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Error {
        use io::ErrorKind::*;
        Error::Io(match error.kind() {
            TimedOut | WouldBlock => "сервер не ответил вовремя".into(),
            ConnectionRefused => "сервер не принимает соединение".into(),
            ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof => return Error::Abort,
            NetworkUnreachable | HostUnreachable => "нет интернета".into(),
            PermissionDenied => "нет доступа".into(),
            NotFound => "не найдено".into(),
            _ => match error.raw_os_error() {
                Some(code) => format!("ошибка {code}"),
                None => "сбой".into(),
            },
        })
    }
}
