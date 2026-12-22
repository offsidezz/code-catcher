//! Вход в Outlook/Hotmail через Microsoft (код устройства), без пароля в программе.

use serde_json::Value;

use crate::error::{Error, Result};
use crate::http;

const SCOPE: &str = "https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send offline_access";
pub const HOST: &str = "outlook.office365.com";

/// Сервер почты Microsoft; в пробной сборке его можно подменить.
pub fn mail_host() -> String {
    #[cfg(feature = "fake")]
    if let Ok(host) = std::env::var("CODECATCHER_OAUTH_HOST") {
        return host;
    }
    HOST.into()
}

fn base() -> String {
    #[cfg(feature = "fake")]
    if let Ok(url) = std::env::var("CODECATCHER_OAUTH") {
        return url;
    }
    "https://login.microsoftonline.com/common/oauth2/v2.0".into()
}

fn post(path: &str, fields: &[(&str, &str)]) -> Result<Value> {
    let url = format!("{}/{path}", base());
    let form = http::form(fields);
    let headers = [("Content-Type", "application/x-www-form-urlencoded")];
    let response = http::request(&url, &headers, Some(form.as_bytes()))?;
    let status = response.status;
    let body = response.json();
    if status < 400 {
        return body;
    }
    let code = body.ok().and_then(|b| b["error"].as_str().map(str::to_string));
    Err(Error::OAuth(code.unwrap_or_else(|| format!("http_{status}"))))
}

/// Ответ: user_code, verification_uri, device_code, interval, expires_in.
pub fn start(client_id: &str) -> Result<Value> {
    post("devicecode", &[("client_id", client_id), ("scope", SCOPE)])
}

/// Пока человек не подтвердил вход, ошибка OAuth("authorization_pending").
pub fn poll(client_id: &str, device_code: &str) -> Result<Value> {
    post("token", &[
        ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ("client_id", client_id),
        ("device_code", device_code),
    ])
}

pub fn refresh(client_id: &str, refresh_token: &str) -> Result<Value> {
    post("token", &[
        ("grant_type", "refresh_token"),
        ("client_id", client_id),
        ("refresh_token", refresh_token),
        ("scope", SCOPE),
    ])
}

/// Число секунд: Microsoft присылает его и числом, и строкой.
pub fn seconds(value: &Value, default: u64) -> u64 {
    value.as_u64().or_else(|| value.as_str()?.parse().ok()).unwrap_or(default)
}
