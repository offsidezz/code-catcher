//! Запросы в интернет средствами самой системы.

use std::io::{self, Read};

use serde_json::Value;

use crate::error::{Error, Result};

/// Адрес, разобранный на части.
#[derive(Debug, PartialEq)]
pub struct Url<'a> {
    pub scheme: String,
    pub host: &'a str,
    pub port: Option<u16>,
    /// Путь вместе с параметрами.
    pub path: String,
}

pub fn parse_url(url: &str) -> Option<Url<'_>> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let place = rest[..end].rsplit('@').next()?;
    let path = rest[end..].split('#').next().unwrap_or_default();
    let (host, port) = if let Some(v6) = place.strip_prefix('[') {
        let (host, tail) = v6.split_once(']')?;
        (host, tail.strip_prefix(':'))
    } else {
        place.split_once(':').map_or((place, None), |(host, port)| (host, Some(port)))
    };
    let port = match port {
        Some(text) if !text.is_empty() => Some(text.parse().ok()?),
        _ => None,
    };
    let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
    Some(Url { scheme: scheme.to_lowercase(), host, port, path })
}

pub struct Response {
    pub status: u32,
    body: system::Body,
}

/// `body`: данные для POST, без них GET. Ответ с ошибочным статусом тоже `Ok`.
pub fn request(url: &str, headers: &[(&str, &str)], body: Option<&[u8]>) -> Result<Response> {
    let parts = parse_url(url).ok_or_else(|| Error::Io("неверный адрес".into()))?;
    // без шифрования ходим только на этот же компьютер, например к своему ИИ
    if parts.scheme != "https" && !["127.0.0.1", "localhost"].contains(&parts.host) {
        return Err(Error::Io("адрес без шифрования".into()));
    }
    let (status, body) = system::send(url, parts, headers, body)?;
    Ok(Response { status, body })
}

impl Read for Response {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.body.read(buf)
    }
}

/// Windows: WinHTTP входит в систему и сам берёт её настройки прокси.
#[cfg(windows)]
mod system {
    use std::ffi::c_void;
    use std::io::{self, Read};
    use std::ptr::{null, null_mut};

    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::Networking::WinHttp::*;

    use super::Url;
    use crate::error::{Error, Result};
    use crate::util::wide;

    struct Handle(*mut c_void);

    impl Drop for Handle {
        fn drop(&mut self) {
            unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    unsafe impl Send for Handle {}

    pub struct Body {
        request: Handle,
        _parents: [Handle; 2],
    }

    fn failure() -> Error {
        match unsafe { GetLastError() } {
            ERROR_WINHTTP_TIMEOUT => Error::Io("сервер не ответил вовремя".into()),
            ERROR_WINHTTP_NAME_NOT_RESOLVED => Error::Io("сервер не найден".into()),
            ERROR_WINHTTP_CANNOT_CONNECT => Error::Io("сервер не принимает соединение".into()),
            ERROR_WINHTTP_CONNECTION_ERROR => Error::Io("связь оборвалась".into()),
            ERROR_WINHTTP_SECURE_FAILURE => Error::Io("сертификат сервера не прошёл проверку".into()),
            code => Error::Io(format!("ошибка {code}")),
        }
    }

    /// `status` и тело, которое читается по мере прихода.
    pub fn send(_url: &str, parts: Url, headers: &[(&str, &str)], body: Option<&[u8]>) -> Result<(u32, Body)> {
        let secure = parts.scheme == "https";
        let port = parts.port.unwrap_or(if secure { 443 } else { 80 });
        let check = |handle: *mut c_void| if handle.is_null() { Err(failure()) } else { Ok(Handle(handle)) };
        let headers: String = headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect();
        let body = body.unwrap_or_default();
        unsafe {
            let session = check(WinHttpOpen(
                wide("CodeCatcher").as_ptr(), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null(), null(), 0,
            ))?;
            WinHttpSetTimeouts(session.0, 30_000, 30_000, 30_000, 30_000);
            let connection = check(WinHttpConnect(session.0, wide(parts.host).as_ptr(), port, 0))?;
            let method = wide(if body.is_empty() { "GET" } else { "POST" });
            let request = check(WinHttpOpenRequest(
                connection.0, method.as_ptr(), wide(&parts.path).as_ptr(), null(), null(), null(),
                if secure { WINHTTP_FLAG_SECURE } else { 0 },
            ))?;
            let headers = wide(&headers);
            let sent = WinHttpSendRequest(
                request.0, if headers.len() > 1 { headers.as_ptr() } else { null() }, if headers.len() > 1 { u32::MAX } else { 0 },
                body.as_ptr() as _, body.len() as u32, body.len() as u32, 0,
            );
            if sent == 0 || WinHttpReceiveResponse(request.0, null_mut()) == 0 {
                return Err(failure());
            }
            let (mut status, mut size) = (0u32, 4u32);
            let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
            if WinHttpQueryHeaders(request.0, what, null(), &mut status as *mut u32 as _, &mut size, null_mut()) == 0 {
                return Err(failure());
            }
            Ok((status, Body { request, _parents: [connection, session] }))
        }
    }

    impl Read for Body {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let mut got = 0;
            let ok = unsafe { WinHttpReadData(self.request.0, buf.as_mut_ptr() as _, buf.len() as u32, &mut got) };
            if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(got as usize) }
        }
    }
}

#[cfg(not(windows))]
mod system {
    use std::io::Read;
    use std::time::Duration;

    use ureq::tls::{TlsConfig, TlsProvider};

    use super::Url;
    use crate::error::{Error, Result};

    pub type Body = Box<dyn Read + Send>;

    fn explain(error: ureq::Error) -> Error {
        Error::Io(match error {
            ureq::Error::Timeout(_) => "сервер не ответил вовремя".into(),
            ureq::Error::HostNotFound => "сервер не найден".into(),
            ureq::Error::ConnectionFailed => "сервер не принимает соединение".into(),
            ureq::Error::NativeTls(_) => "сертификат сервера не прошёл проверку".into(),
            ureq::Error::Io(error) => return error.into(),
            _ => "связь оборвалась".into(),
        })
    }

    pub fn send(url: &str, parts: Url, headers: &[(&str, &str)], body: Option<&[u8]>) -> Result<(u32, Body)> {
        let wait = Some(Duration::from_secs(30));
        let agent = ureq::Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).build())
            .https_only(parts.scheme == "https") // и после перехода на другой адрес тоже
            .http_status_as_error(false)
            .timeout_connect(wait).timeout_recv_response(wait)
            .build().new_agent();
        let answer = match body.filter(|b| !b.is_empty()) {
            Some(body) => headers.iter().fold(agent.post(url), |r, (name, value)| r.header(*name, *value)).send(body),
            None => headers.iter().fold(agent.get(url), |r, (name, value)| r.header(*name, *value)).call(),
        };
        let answer = answer.map_err(explain)?;
        Ok((answer.status().as_u16() as u32, Box::new(answer.into_body().into_reader())))
    }
}

impl Response {
    pub fn json(self) -> Result<Value> {
        let mut data = Vec::new();
        self.take(64 << 20).read_to_end(&mut data)?;
        serde_json::from_slice(&data).map_err(|_| Error::Io("непонятный ответ сервера".into()))
    }
}

/// Поля формы для POST.
pub fn form(fields: &[(&str, &str)]) -> String {
    fields.iter().map(|(name, value)| format!("{name}={}", encode(value))).collect::<Vec<_>>().join("&")
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%').then(|| text.get(at + 1..at + 3)).flatten();
        match code.and_then(|hex| u8::from_str_radix(hex, 16).ok()) {
            Some(byte) => {
                out.push(byte);
                at += 3;
            }
            None => {
                out.push(bytes[at]);
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        let url = parse_url("HTTPS://me@x.com:8443/a/b?c=1#d").unwrap();
        assert_eq!((url.scheme.as_str(), url.host, url.port, url.path.as_str()), ("https", "x.com", Some(8443), "/a/b?c=1"));
        assert_eq!(parse_url("https://x.com?a=1").unwrap().path, "/?a=1");
        assert_eq!(parse_url("https://[::1]:5/").unwrap().host, "::1");
        assert!(parse_url("https://x.com:abc/").is_none());
        assert_eq!(decode("a%20b%D1%8F%zz"), "a bя%zz");
        assert_eq!(form(&[("a", "b c&"), ("d", "я")]), "a=b%20c%26&d=%D1%8F");
        assert!(request("http://example.com/", &[], None).is_err());
    }
}
