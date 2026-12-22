//! «Ловец кодов». Без параметров: фон в трее и окно. --tray: только фон. --window: только окно.
#![windows_subsystem = "windows"]

use codecatcher::{agent, config, lang, sys, window};

fn main() {
    let Ok(folder) = config::data_dir() else {
        return sys::message_box("Не получилось создать папку для настроек");
    };
    let asked = |flag: &str| std::env::args().any(|arg| arg == flag);
    lang::set(&lang::choose(&config::load(&folder)));
    #[cfg(windows)]
    {
        let name = std::env::current_exe().ok().and_then(|p| Some(p.file_stem()?.to_string_lossy().to_lowercase())).unwrap_or_default();
        if asked("--uninstall") {
            return codecatcher::setup::uninstall(&folder);
        }
        // тот же файл под именем «…-Setup.exe» работает установщиком
        if asked("--install") || name.contains("setup") {
            if let Err(error) = codecatcher::setup::install(&folder, asked("--quiet")) {
                sys::message_box(&lang::tr(&error.to_string()));
            }
            return;
        }
    }
    if asked("--window") {
        window::run(&folder);
    } else {
        agent::run(&folder, !asked("--tray"));
    }
}
