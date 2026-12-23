//! Настройки, общие для фона и окна.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

pub type Settings = Map<String, Value>;

pub fn defaults() -> Settings {
    let value = json!({
        // коды
        "mode": "auto", "receive": "push", "interval": 10.0, "hotkey": "Ctrl+Alt+C", "auto_copy": true, "popup": true,
        "popup_seconds": 12, "popup_corner": "br", "sound": true, "paused": false,
        "paste_on": false, "paste_hotkey": "Ctrl+Alt+V", "clear_minutes": 3, "code_minutes": 10, "confirm_links": true, "ask_me": true,
        "not_codes": [], "learned": [], "service_rules": [], "trash_codes_days": 0, "check_fraud": true,
        // почта
        "page_size": 10, "mark_seen": true, "show_images": true,
        "image_senders": [], "split_view": true, "people": [], "folder_rules": [], "templates": [],
        "undo_seconds": 7, "threads": true, "offline": true,
        "ai_kind": "claude", "ai_url": "", "ai_model": "claude-opus-5-6",
        "translate_to": "ru", "translate_engine": "local", "auto_languages": [],
        // программа
        "language": "auto", "onboarded": false, "lock": "none", "addons_off": [],
        "keep_minutes": 0, "autostart": false, "font_size": 14, "start_tab": "mail", "last_box": "*",
        "hidden_tabs": [], "hidden_folders": [],
        "show_checks": true, "show_stars": true, "show_time": true, "compact": false, "client_id": "",
        // оформление
        "design": "glass", "backdrop": "auto", "theme": "mono", "custom_themes": [], "dark_letters": true,
        "colors": {"bg": "#000000", "surface": "#0c0c0c", "text": "#ffffff", "accent": "#ffffff"},
    });
    match value {
        Value::Object(map) => map,
        _ => unreachable!(),
    }
}

fn limits(key: &str) -> Option<(i64, i64)> {
    Some(match key {
        "clear_minutes" => (0, 60),
        "code_minutes" => (1, 120),
        "undo_seconds" => (0, 30),
        "trash_codes_days" => (0, 365),
        "popup_seconds" => (3, 120),
        "font_size" => (12, 20),
        "page_size" => (10, 100),
        "keep_minutes" => (0, 60),
        _ => return None,
    })
}

/// Папка для проверок задаётся через CODECATCHER_DATA.
pub fn custom_data_dir() -> Option<PathBuf> {
    std::env::var_os("CODECATCHER_DATA").filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn data_dir() -> std::io::Result<PathBuf> {
    let path = custom_data_dir()
        .or_else(|| home_dir().map(|root| root.join("CodeCatcher")))
        .ok_or(std::io::ErrorKind::NotFound)?;
    std::fs::create_dir_all(&path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))?; // чужим сюда нельзя
    }
    Ok(path)
}

/// Где программам положено хранить настройки.
fn home_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        Some(std::env::home_dir()?.join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).or_else(|| Some(std::env::home_dir()?.join(".config")))
    }
}

/// Имя для замка и канала связи: своё на каждую папку данных.
/// Совпадает с Python-версией, поэтому обе сразу не запустятся.
pub fn instance_name(folder: &Path) -> String {
    let digest = Sha256::digest(folder.to_string_lossy().to_lowercase().as_bytes());
    let hex: String = digest.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("CodeCatcher-{hex}")
}

pub fn is_color(text: &str) -> bool {
    text.len() == 7 && text.starts_with('#') && text[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// Цвета идут в окошко Windows, поэтому только вида #rrggbb.
fn clean_colors(value: &Value) -> Value {
    let mut colors = defaults()["colors"].clone();
    for (key, color) in colors.as_object_mut().unwrap() {
        if let Some(good) = value.get(key).and_then(Value::as_str).filter(|c| is_color(c)) {
            *color = good.into();
        }
    }
    colors
}

fn same_type(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => y.is_f64() || x.is_i64(),
        _ => std::mem::discriminant(a) == std::mem::discriminant(b),
    }
}

pub fn load(folder: &Path) -> Settings {
    let saved: Value = std::fs::read(folder.join("settings.json"))
        .ok()
        .and_then(|data| serde_json::from_slice(&data).ok())
        .unwrap_or_default();
    let mut settings = defaults();
    for (key, value) in settings.iter_mut() {
        if let Some(got) = saved.get(key).filter(|got| same_type(got, value)) {
            *value = if key == "colors" { clean_colors(got) } else { got.clone() };
        }
    }
    settings
}

/// Привести присланное значение к типу настройки.
fn convert(value: &Value, sample: &Value) -> Option<Value> {
    match sample {
        Value::Bool(_) => value.as_bool().or_else(|| value.as_f64().map(|n| n != 0.0)).map(Value::Bool),
        Value::Number(_) => value
            .as_f64()
            .or_else(|| value.as_str().and_then(|s| s.trim().parse().ok()))
            .map(|n| if sample.is_f64() { Value::from(n) } else { Value::from(n as i64) }),
        Value::String(_) => match value {
            Value::String(_) => Some(value.clone()),
            Value::Number(n) => Some(n.to_string().into()),
            _ => None,
        },
        _ => same_type(value, sample).then(|| value.clone()),
    }
}

pub fn save(folder: &Path, changes: &Value) -> std::io::Result<Settings> {
    let mut settings = load(folder);
    let base = defaults();
    for (key, value) in changes.as_object().into_iter().flatten() {
        let Some(mut value) = base.get(key).and_then(|sample| convert(value, sample)) else { continue };
        if let (Some((low, high)), Some(number)) = (limits(key), value.as_i64()) {
            value = number.clamp(low, high).into();
        }
        if key == "colors" {
            value = clean_colors(&value);
        }
        if key == "interval" {
            value = value.as_f64().unwrap_or(10.0).clamp(0.1, 900.0).into();
        }
        settings[key] = value;
    }
    let text = serde_json::to_string_pretty(&settings)?;
    crate::util::write_atomic(&folder.join("settings.json"), text.as_bytes())?;
    Ok(settings)
}

// короткие чтения настроек
pub fn text<'a>(settings: &'a Settings, key: &str) -> &'a str {
    settings[key].as_str().unwrap_or_default()
}

pub fn flag(settings: &Settings, key: &str) -> bool {
    settings[key].as_bool().unwrap_or_default()
}

pub fn number(settings: &Settings, key: &str) -> u64 {
    settings[key].as_u64().unwrap_or_default()
}

/// Раз в сколько секунд проверять почту: от 0,1.
pub fn interval(settings: &Settings) -> f64 {
    settings["interval"].as_f64().unwrap_or(10.0).clamp(0.1, 900.0)
}
