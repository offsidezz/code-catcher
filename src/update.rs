//! Обновление: спрашиваем GitHub только по кнопке, скачанное сверяем с суммой, которую посчитал GitHub.

use std::io::Read;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::http::request;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// «владелец/проект», вписывается при сборке на GitHub.
const REPO: Option<&str> = option_env!("CODECATCHER_REPO");
const ASSET: &str = if cfg!(windows) {
    "CodeCatcher-Setup.exe"
} else if cfg!(target_os = "macos") {
    "CodeCatcher-mac.dmg"
} else {
    "CodeCatcher-linux-amd64.deb"
};

fn api_url() -> Option<String> {
    #[cfg(feature = "fake")]
    if let Ok(fake) = std::env::var("CODECATCHER_UPDATE") {
        return Some(fake);
    }
    Some(format!("https://api.github.com/repos/{}/releases/latest", REPO?))
}

fn numbers(version: &str) -> Vec<u64> {
    version.trim_start_matches('v').split(['.', '-']).map_while(|part| part.parse().ok()).collect()
}

pub fn newer(found: &str, current: &str) -> bool {
    numbers(found) > numbers(current)
}

fn latest() -> Result<Value> {
    let url = api_url().ok_or_else(|| Error::text("Эта копия собрана вручную: обновления появятся в версии с GitHub"))?;
    let answer = request(&url, &[("User-Agent", "CodeCatcher"), ("Accept", "application/vnd.github+json")], None)?;
    if answer.status != 200 {
        return Err(Error::text("На GitHub пока нет готовых версий"));
    }
    answer.json()
}

pub fn check() -> Result<Value> {
    let release = latest()?;
    let version = release["tag_name"].as_str().unwrap_or_default().trim_start_matches('v').to_string();
    Ok(json!({"ok": true, "current": VERSION, "latest": version, "newer": newer(&version, VERSION), "page": release["html_url"]}))
}

/// Windows ставит новую версию сама, в Mac и Linux показываем скачанный установщик.
pub fn install(downloads: &std::path::Path) -> Result<()> {
    let path = download()?;
    if cfg!(windows) {
        std::process::Command::new(&path).args(["--install", "--quiet"]).spawn()?;
        return Ok(());
    }
    std::fs::create_dir_all(downloads)?;
    let target = downloads.join(ASSET);
    std::fs::copy(&path, &target)?;
    crate::sys::reveal(&target);
    Ok(())
}

/// Скачать установщик новой версии и вернуть путь к нему.
fn download() -> Result<std::path::PathBuf> {
    let release = latest()?;
    let asset = release["assets"].as_array().into_iter().flatten().find(|a| a["name"] == ASSET)
        .ok_or_else(|| Error::text("В новой версии нет установщика для этой системы"))?;
    let wanted = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:"))
        .ok_or_else(|| Error::text("GitHub не дал контрольную сумму, обновление остановлено"))?;
    let mut answer = request(asset["browser_download_url"].as_str().unwrap_or_default(), &[("User-Agent", "CodeCatcher")], None)?;
    let mut data = Vec::new();
    answer.by_ref().take(200 << 20).read_to_end(&mut data).map_err(|e| Error::Io(e.to_string()))?;
    let sum: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
    if answer.status != 200 || !sum.eq_ignore_ascii_case(wanted) {
        return Err(Error::text("Файл скачался с ошибкой, обновление остановлено"));
    }
    let folder = std::env::temp_dir().join(format!("codecatcher-{}", crate::send::random_id()));
    std::fs::create_dir_all(&folder)?;
    let path = folder.join(ASSET);
    std::fs::write(&path, data)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::newer;

    #[test]
    fn versions() {
        assert!(newer("1.0.1", "1.0.0") && newer("v1.10.0", "1.9.9") && newer("2.0", "1.9.9"));
        assert!(!newer("1.0.0", "1.0.0") && !newer("0.9.9", "1.0.0") && !newer("", "1.0.0"));
    }
}
