//! Установка в Windows без прав администратора: тот же файл сам копирует себя в папку программ пользователя.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::json;
use windows::core::{Interface, HSTRING};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

use crate::error::{Error, Result};
use crate::lang::tr;
use crate::sys::{self, registry_delete_tree, registry_set, set_autostart};
use crate::{ipc, update};

const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\CodeCatcher";
const EXE: &str = "CodeCatcher.exe";

fn known(name: &str) -> PathBuf {
    std::env::var_os(name).map(PathBuf::from).unwrap_or_default()
}

pub fn home() -> PathBuf {
    known("LOCALAPPDATA").join("Programs").join("CodeCatcher")
}

/// Имена ярлыков на всех языках: язык могли сменить после установки.
fn shortcuts(name: &str) -> [PathBuf; 2] {
    let file = format!("{name}.lnk");
    [known("APPDATA").join(r"Microsoft\Windows\Start Menu\Programs").join(&file), desktop().join(file)]
}

fn desktop() -> PathBuf {
    sys::desktop_folder().unwrap_or_else(|| known("USERPROFILE").join("Desktop"))
}

fn shortcut(path: &Path, target: &Path) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(target))?;
        link.SetWorkingDirectory(&HSTRING::from(target.parent().unwrap_or(target)))?;
        link.cast::<IPersistFile>()?.Save(&HSTRING::from(path), true)
    }
}

/// Попросить работающую программу закрыться и дождаться, пока файл освободится.
fn stop(folder: &Path) {
    ipc::ask(folder, json!({"command": "quit"}));
}

pub fn install(folder: &Path, quiet: bool) -> Result<()> {
    if !quiet && !sys::ask(&tr("Установить «Ловец кодов»? Права администратора не нужны, удалить можно в «Параметрах» Windows.")) {
        return Ok(());
    }
    stop(folder);
    let home = home();
    std::fs::create_dir_all(&home)?;
    let (from, to) = (std::env::current_exe()?, home.join(EXE));
    if from != to {
        let copied = (0..40).any(|_| {
            std::fs::copy(&from, &to).is_ok() || {
                std::thread::sleep(Duration::from_millis(250));
                false
            }
        });
        if !copied {
            return Err(Error::text("Файл программы занят. Закройте её и попробуйте ещё раз"));
        }
    }
    for (name, value) in [
        ("DisplayName", tr(sys::TITLE)), ("DisplayVersion", update::VERSION.to_string()), ("DisplayIcon", to.display().to_string()),
        ("InstallLocation", home.display().to_string()), ("NoModify", "1".into()),
        ("UninstallString", format!("\"{}\" --uninstall", to.display())),
    ] {
        registry_set(UNINSTALL, name, &value);
    }
    let [menu, desk] = shortcuts(&tr(sys::TITLE));
    let _ = shortcut(&menu, &to);
    if !quiet {
        let _ = shortcut(&desk, &to); // при обновлении удалённый ярлык не возвращаем
    }
    Command::new(&to).spawn()?;
    Ok(())
}

pub fn uninstall(folder: &Path) {
    let question = "Удалить «Ловец кодов»? Настройки и подключённые ящики останутся на диске, их можно стереть отдельно.";
    if !sys::ask(&tr(question)) {
        return;
    }
    stop(folder);
    set_autostart(false);
    for name in [tr(sys::TITLE), sys::TITLE.to_string(), "Code Catcher".into()] {
        shortcuts(&name).iter().for_each(|path| _ = std::fs::remove_file(path));
    }
    registry_delete_tree(UNINSTALL);
    sys::message_box(&format!("{}\n{}", tr("Программа удалена. Настройки лежат здесь:"), folder.display()));
    let home = home();
    // сам себя файл удалить не может: это сделает cmd, когда мы выйдем. Поэтому после окна: пока оно открыто, файл занят
    use std::os::windows::process::CommandExt;
    let line = format!("/c ping -n 3 127.0.0.1 >nul & del /q \"{0}\\{EXE}\" & rmdir \"{0}\"", home.display());
    let _ = Command::new("cmd").raw_arg(line).creation_flags(0x0800_0000).spawn();
}
