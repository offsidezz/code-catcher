//! То же, что win.rs, для Mac и Linux: значок, окошко с кодом, буфер обмена, горячие клавиши.

use std::cell::RefCell;
use std::os::unix::net::UnixDatagram;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use arboard::Clipboard;
use global_hotkey::hotkey::{Code, HotKey, Modifiers};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use tao::dpi::{LogicalPosition, LogicalSize};
use tao::event::{Event, StartCause};
use tao::event_loop::{ControlFlow, EventLoop, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::window::{Window, WindowBuilder};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder};
use wry::{WebView, WebViewBuilder};

use crate::error::{Error, Result};
use crate::lang::tr;
pub use crate::popup::{rgb, Act, Popup, TITLE};
use crate::popup::{is_light, safe_link};

const MAC: bool = cfg!(target_os = "macos");
/// Значок 64×64, просто точки RGBA.
const ICON: &[u8] = include_bytes!("../assets/icon.rgba");

/// Запустить чужую программу и не ждать её.
fn start(program: &str, args: &[&str]) {
    let mut command = Command::new(program);
    command.args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    if let Ok(mut child) = command.spawn() {
        thread::spawn(move || _ = child.wait());
    }
}

fn answer(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

// ---------------- один запуск и просьба показать окно ----------------
fn runtime_file(name: &str) -> PathBuf {
    crate::config::data_dir().unwrap_or_default().join(name)
}

/// true, если другой копии с этой папкой нет. Замок снимет сама система, когда программа закроется.
pub fn first_copy(_name: &str) -> bool {
    static LOCK: OnceLock<std::fs::File> = OnceLock::new();
    let Ok(file) = std::fs::File::create(runtime_file("running.lock")) else { return true };
    let taken = matches!(file.try_lock(), Err(std::fs::TryLockError::WouldBlock));
    let _ = LOCK.set(file);
    !taken
}

/// Фон просит спрятанное окно показаться.
pub struct Signal;

impl Signal {
    pub fn new(_name: &str) -> Signal {
        Signal
    }

    pub fn set(&self) {
        if let Ok(socket) = UnixDatagram::unbound() {
            let _ = socket.send_to(b"show", runtime_file("show.sock"));
        }
    }

    pub fn wait(&self) {
        static SOCKET: OnceLock<Option<UnixDatagram>> = OnceLock::new();
        let socket = SOCKET.get_or_init(|| {
            let path = runtime_file("show.sock");
            let _ = std::fs::remove_file(&path);
            UnixDatagram::bind(path).ok()
        });
        match socket {
            Some(socket) => _ = socket.recv(&mut [0; 8]),
            None => loop {
                thread::park(); // без просьбы окно не показываем
            },
        }
    }
}

// ---------------- буфер обмена и клавиатура ----------------
/// В Linux скопированное живёт, пока жив хозяин, поэтому буфер держим открытым.
fn with_clipboard<T>(work: impl FnOnce(&mut Clipboard) -> T) -> Option<T> {
    static CLIPBOARD: Mutex<Option<Clipboard>> = Mutex::new(None);
    let mut clipboard = CLIPBOARD.lock().unwrap_or_else(|e| e.into_inner());
    if clipboard.is_none() {
        *clipboard = Clipboard::new().ok();
    }
    clipboard.as_mut().map(work)
}

pub fn set_clipboard(text: &str) -> bool {
    with_clipboard(|c| c.set_text(text).is_ok()).unwrap_or(false)
}

/// Очистить буфер, если в нём всё ещё лежит этот код.
pub fn clear_clipboard(code: &str) {
    with_clipboard(|c| {
        if c.get_text().is_ok_and(|text| text == code) {
            let _ = c.clear();
        }
    });
}

/// Напечатать текст туда, где сейчас курсор. На Mac система один раз спросит разрешение.
pub fn type_text(text: &str) {
    use enigo::{Enigo, Keyboard, Settings};
    // человек ещё держит Ctrl и Alt: дадим их отпустить
    thread::sleep(Duration::from_millis(400));
    if let Ok(mut keyboard) = Enigo::new(&Settings::default()) {
        let _ = keyboard.text(text);
    }
}

#[cfg(target_os = "macos")]
pub fn idle_seconds() -> u64 {
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, kind: u32) -> f64;
    }
    // 1: события самих устройств, все виды сразу
    unsafe { CGEventSourceSecondsSinceLastEventType(1, u32::MAX) as u64 }
}

/// Сколько секунд человек не трогал мышь и клавиатуру. В Wayland это узнать нельзя: считаем, что он здесь.
#[cfg(not(target_os = "macos"))]
pub fn idle_seconds() -> u64 {
    use x11rb::connection::Connection;
    use x11rb::protocol::screensaver::ConnectionExt;
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return 0;
    }
    let ask = || {
        let (connection, screen) = x11rb::connect(None).ok()?;
        let root = connection.setup().roots.get(screen)?.root;
        let info = connection.screensaver_query_info(root).ok()?.reply().ok()?;
        Some(info.ms_since_user_input as u64 / 1000)
    };
    ask().unwrap_or(0)
}

/// Язык системы: «ru_RU».
pub fn language() -> String {
    if MAC {
        if let Some(name) = answer("defaults", &["read", "-g", "AppleLocale"]) {
            return name;
        }
    }
    ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(|name| std::env::var(name).ok().filter(|v| !v.is_empty())).unwrap_or_default()
}

// ---------------- запуск вместе с системой ----------------
fn autostart_file() -> Option<PathBuf> {
    let home = std::env::home_dir()?;
    Some(if MAC {
        home.join("Library/LaunchAgents/codecatcher.plist")
    } else {
        std::env::var_os("XDG_CONFIG_HOME").map_or(home.join(".config"), PathBuf::from).join("autostart/codecatcher.desktop")
    })
}

fn autostart_text(exe: &str) -> String {
    if MAC {
        let exe = exe.replace('&', "&amp;").replace('<', "&lt;");
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict><key>Label</key><string>codecatcher</string>\
             <key>ProgramArguments</key><array><string>{exe}</string><string>--tray</string></array>\
             <key>RunAtLoad</key><true/></dict></plist>\n"
        )
    } else {
        let exe = exe.replace('\\', "\\\\\\\\").replace('"', "\\\\\"").replace('%', "%%");
        format!("[Desktop Entry]\nType=Application\nName=Code Catcher\nExec=\"{exe}\" --tray\nIcon=codecatcher\n")
    }
}

pub fn set_autostart(enabled: bool) {
    let Some(file) = autostart_file() else { return };
    if !enabled {
        let _ = std::fs::remove_file(file);
        return;
    }
    if let (Ok(exe), Some(folder)) = (std::env::current_exe(), file.parent()) {
        let _ = std::fs::create_dir_all(folder);
        let _ = std::fs::write(&file, autostart_text(&exe.to_string_lossy()));
    }
}

// ---------------- чужие программы ----------------
#[cfg(feature = "fake")]
fn note(what: &str) {
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(runtime_file("opened.log")) {
        let _ = writeln!(file, "{what}");
    }
}

#[cfg(not(feature = "fake"))]
fn open(what: &str) {
    start(if MAC { "open" } else { "xdg-open" }, &[what]);
}

#[cfg(feature = "fake")]
fn open(what: &str) {
    note(what);
}

/// Открыть сайт или почтовую ссылку программой по умолчанию.
pub fn open_link(url: &str) {
    if safe_link(url) {
        open(url);
    }
}

/// Показать файл в папке, но не открывать: вложению не доверяем.
pub fn reveal(path: &Path) {
    if MAC && cfg!(not(feature = "fake")) {
        start("open", &["-R", &path.to_string_lossy()]);
    } else if let Some(folder) = path.parent() {
        open(&folder.to_string_lossy());
    }
}

pub fn open_folder(path: &Path) {
    open(&path.to_string_lossy());
}

pub fn message_box(text: &str) {
    if MAC {
        // текст идёт отдельным параметром, а не внутри команды
        let script = "on run argv\ndisplay dialog (item 1 of argv) buttons {\"OK\"} default button 1 with title (item 2 of argv)\nend run";
        let _ = Command::new("osascript").args(["-e", script, text, &tr(TITLE)]).output();
    } else {
        let shown = Command::new("zenity").args(["--info", "--no-markup", "--title", &tr(TITLE), "--text", text]).output();
        if shown.is_err() {
            start("notify-send", &[&tr(TITLE), text]);
        }
    }
}

/// Отпечаток и лицо здесь пока не поддержаны, есть вход по паролю.
pub fn hello(_window: isize, _question: &str) -> Result<()> {
    Err(Error::text("Вход не подтверждён"))
}

/// Окно поднимает себя само, когда получает просьбу показаться.
pub fn focus_window() {}

/// Заголовок рисует система.
pub fn paint_title(_window: isize, _color: &str) {}

// ---------------- значок, клавиши и окошко ----------------
type Task = Box<dyn FnOnce() + Send>;
type OnMenu = Box<dyn Fn(&'static str)>;

enum Do {
    Task(Task),
    Choose(&'static str),
    Button(u32, String),
    Quit,
}

const ITEMS: [(&str, &str); 4] =
    [("open", "Открыть"), ("check", "Проверить почту сейчас"), ("copy", "Скопировать последний код"), ("quit", "Выход")];

struct Shown {
    number: u32,
    data: Popup,
    _view: WebView, // закрывается раньше окна
    _window: Window,
}

#[derive(Default)]
struct Ui {
    events: Option<EventLoop<Do>>,
    proxy: Option<EventLoopProxy<Do>>,
    on_menu: Option<OnMenu>,
    hotkeys: Option<GlobalHotKeyManager>,
    taken: [Option<HotKey>; 2],
    wanted: Option<Popup>,
    shown: Option<Shown>,
    count: u32,
}

thread_local! {
    static UI: RefCell<Ui> = RefCell::new(Ui::default());
}

/// Номера клавиш, понятные обработчику: 0 проверить, 1 вставить.
static KEYS: Mutex<[Option<u32>; 2]> = Mutex::new([None; 2]);

/// Выполняет работу в потоке окна, звать можно откуда угодно.
pub struct Shell(Mutex<EventLoopProxy<Do>>);

impl Shell {
    pub fn post(&self, task: impl FnOnce() + Send + 'static) {
        let _ = self.0.lock().unwrap().send_event(Do::Task(Box::new(task)));
    }

    pub fn quit(&self) {
        let _ = self.0.lock().unwrap().send_event(Do::Quit);
    }
}

/// Дальше этот же (главный) поток должен вызвать run().
pub fn create_shell(on_menu: impl Fn(&'static str) + 'static) -> Shell {
    #[allow(unused_mut)]
    let mut events = EventLoopBuilder::<Do>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        events.set_activation_policy(ActivationPolicy::Accessory); // без значка внизу экрана
    }
    let proxy = events.create_proxy();
    let sender = Mutex::new(events.create_proxy());
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        if let Some((action, _)) = ITEMS.iter().find(|(action, _)| event.id.as_ref() == *action) {
            let _ = sender.lock().unwrap().send_event(Do::Choose(action));
        }
    })));
    let sender = Mutex::new(events.create_proxy());
    GlobalHotKeyEvent::set_event_handler(Some(move |event: GlobalHotKeyEvent| {
        let number = KEYS.lock().unwrap().iter().position(|key| *key == Some(event.id));
        // вставляем, когда клавишу уже отпустили
        let action = match (number, event.state) {
            (Some(0), HotKeyState::Pressed) => "check",
            (Some(1), HotKeyState::Released) => "paste",
            _ => return,
        };
        let _ = sender.lock().unwrap().send_event(Do::Choose(action));
    }));
    let shell = Shell(Mutex::new(proxy.clone()));
    UI.with_borrow_mut(|ui| {
        ui.hotkeys = GlobalHotKeyManager::new().ok();
        ui.proxy = Some(proxy);
        ui.on_menu = Some(Box::new(on_menu));
        ui.events = Some(events);
    });
    shell
}

fn tray() -> Option<TrayIcon> {
    let menu = Menu::new();
    for (action, title) in ITEMS {
        menu.append(&MenuItem::with_id(action, tr(title), true, None)).ok()?;
    }
    let icon = tray_icon::Icon::from_rgba(ICON.to_vec(), 64, 64).ok()?;
    TrayIconBuilder::new().with_menu(Box::new(menu)).with_tooltip(tr(TITLE)).with_icon(icon).build().ok()
}

fn choose(action: &'static str) {
    // забираем обработчик на время вызова: он может позвать нас снова
    let Some(on_menu) = UI.with_borrow_mut(|ui| ui.on_menu.take()) else { return };
    on_menu(action);
    UI.with_borrow_mut(|ui| ui.on_menu = Some(on_menu));
}

pub fn run() {
    let Some(mut events) = UI.with_borrow_mut(|ui| ui.events.take()) else { return };
    let mut icon = None;
    events.run_return(|event, target, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::NewEvents(StartCause::Init) => icon = tray(),
            // программу открыли ещё раз
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => choose("open"),
            Event::UserEvent(Do::Task(task)) => task(),
            Event::UserEvent(Do::Choose(action)) => choose(action),
            Event::UserEvent(Do::Button(number, name)) => press(number, &name),
            Event::UserEvent(Do::Quit) => *flow = ControlFlow::Exit,
            _ => {}
        }
        if let Some(data) = UI.with_borrow_mut(|ui| ui.wanted.take()) {
            let old = UI.with_borrow_mut(|ui| ui.shown.take());
            drop(old);
            let shown = show(target, data);
            UI.with_borrow_mut(|ui| ui.shown = shown);
        }
    });
    drop(icon);
}

/// «Ctrl+Alt+C». Без Ctrl, Alt или Win (на Mac это Command) не берём.
fn parse_hotkey(text: &str) -> Option<HotKey> {
    let parts: Vec<String> = text.split('+').map(|p| p.trim().to_uppercase()).filter(|p| !p.is_empty()).collect();
    let (key, flags) = parts.split_last()?;
    let mut mods = Modifiers::empty();
    for flag in flags {
        mods |= match flag.as_str() {
            "ALT" => Modifiers::ALT,
            "CTRL" => Modifiers::CONTROL,
            "SHIFT" => Modifiers::SHIFT,
            "WIN" => Modifiers::META,
            _ => return None,
        };
    }
    let name = match key.as_bytes() {
        [c] if c.is_ascii_digit() => format!("Digit{key}"),
        [c] if c.is_ascii_alphabetic() => format!("Key{key}"),
        [b'F', number @ ..] if matches!(std::str::from_utf8(number).ok()?.parse::<u8>().ok()?, 1..=12) => key.clone(),
        _ => return None,
    };
    let code: Code = name.parse().ok()?;
    mods.intersects(Modifiers::ALT | Modifiers::CONTROL | Modifiers::META).then(|| HotKey::new(Some(mods), code))
}

/// Только из потока окна (через post). Номер 1: проверить почту, 2: вставить код. Пустая строка снимает клавишу.
pub fn set_hotkey(id: i32, text: &str) -> bool {
    let slot = usize::from(id == 2);
    UI.with_borrow_mut(|ui| {
        let Some(manager) = &ui.hotkeys else { return text.is_empty() };
        if let Some(old) = ui.taken[slot].take() {
            let _ = manager.unregister(old);
        }
        KEYS.lock().unwrap()[slot] = None;
        if text.is_empty() {
            return true;
        }
        let Some(key) = parse_hotkey(text).filter(|key| manager.register(*key).is_ok()) else { return false };
        KEYS.lock().unwrap()[slot] = Some(key.id());
        ui.taken[slot] = Some(key);
        true
    })
}

/// Показать окошко. Только из потока окна (через post).
pub fn popup(data: Popup) {
    UI.with_borrow_mut(|ui| ui.wanted = Some(data));
}

fn press(number: u32, name: &str) {
    let shown = UI.with_borrow_mut(|ui| ui.shown.take_if(|s| s.number == number));
    let Some(Shown { data, .. }) = shown else { return };
    let button = match name {
        "main" => data.main,
        "second" => data.second,
        _ => None,
    };
    if let Some((_, act)) = button {
        act();
    }
}

fn sound(kind: &str) {
    if MAC {
        let name = match kind {
            "alert" => "Sosumi",
            "strong" => "Basso",
            "soft" => "Tink",
            _ => "Glass",
        };
        start("afplay", &[&format!("/System/Library/Sounds/{name}.aiff")]);
    } else {
        let name = match kind {
            "alert" => "dialog-warning",
            "strong" => "dialog-error",
            "soft" => "message",
            _ => "message-new-instant",
        };
        start("canberra-gtk-play", &["-i", name]);
    }
}

fn page(data: &Popup) -> String {
    let safe = |text: &str| text.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;");
    let color = |[r, g, b]: [u8; 3]| format!("rgb({r},{g},{b})");
    let [bg, text, accent] = data.colors;
    let main = data.main.as_ref().map_or(String::new(), |(label, _)| format!("<button id=main>{}</button>", safe(label)));
    let second = data.second.as_ref().map_or_else(|| tr("Закрыть"), |(label, _)| label.clone());
    format!(
        "<!doctype html><meta charset=utf-8><style>*{{box-sizing:border-box;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}\
         body{{margin:0;height:100vh;padding:10px 16px 16px;background:{bg};color:{text};border:1px solid color-mix(in srgb,{text} 25%,{bg});\
         font:12px system-ui,sans-serif;display:flex;flex-direction:column;cursor:default;user-select:none}}\
         b{{font-size:15px;line-height:24px}}i{{font-style:normal;opacity:.6;line-height:18px}}\
         p{{margin:auto 0;font-size:{size}px;font-weight:700}}div{{display:flex;gap:8px}}\
         button{{font:13px system-ui,sans-serif;height:34px;padding:0 10px;background:none;color:inherit;border:1px solid color-mix(in srgb,{text} 25%,{bg})}}\
         #main{{flex:1.7;background:{accent};color:{on};border:0}}#second{{flex:1;margin-left:auto;max-width:110px}}</style>\
         <b>{title}</b><i>{subtitle}</i><p>{code}</p><div>{main}<button id=second>{second}</button></div>\
         <script>const say=n=>window.ipc.postMessage(n);let t;const wait=()=>{{clearTimeout(t);t=setTimeout(()=>say('close'),{time})}};\
         for(const b of document.querySelectorAll('button'))b.onclick=()=>say(b.id);\
         document.documentElement.onmouseenter=()=>clearTimeout(t);document.documentElement.onmouseleave=wait;wait()</script>",
        bg = color(bg), text = color(text), accent = color(accent), on = if is_light(accent) { "#000" } else { "#fff" },
        size = data.code_size(), title = safe(&data.title), subtitle = safe(&data.subtitle), code = safe(&data.code),
        second = safe(&second), time = data.seconds.max(3) * 1000,
    )
}

fn show(target: &EventLoopWindowTarget<Do>, data: Popup) -> Option<Shown> {
    if data.sound {
        sound(&data.sound_kind);
    }
    let number = UI.with_borrow_mut(|ui| {
        ui.count += 1;
        ui.count
    });
    let proxy = UI.with_borrow(|ui| ui.proxy.clone())?;
    let (width, height, gap) = (340.0, 172.0, 16.0);
    let mut builder = WindowBuilder::new()
        .with_title(tr(TITLE)).with_inner_size(LogicalSize::new(width, height)).with_resizable(false)
        .with_decorations(false).with_always_on_top(true).with_focused(false);
    if let Some(monitor) = target.primary_monitor() {
        let scale = monitor.scale_factor();
        let (at, size) = (monitor.position().to_logical::<f64>(scale), monitor.size().to_logical::<f64>(scale));
        let bar = 48.0; // место под панель или строку меню
        let x = if data.corner.ends_with('l') { at.x + gap } else { at.x + size.width - width - gap };
        let y = if data.corner.starts_with('t') { at.y + bar } else { at.y + size.height - height - bar };
        builder = builder.with_position(LogicalPosition::new(x, y));
    }
    #[cfg(not(target_os = "macos"))]
    {
        use tao::platform::unix::WindowBuilderExtUnix;
        builder = builder.with_skip_taskbar(true);
    }
    let window = builder.build(target).ok()?;
    let view = WebViewBuilder::new().with_html(page(&data)).with_devtools(false).with_ipc_handler(move |request| {
        let _ = proxy.send_event(Do::Button(number, request.body().clone()));
    });
    #[cfg(target_os = "macos")]
    let view = view.build(&window);
    #[cfg(not(target_os = "macos"))]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        view.build_gtk(window.default_vbox()?)
    };
    Some(Shown { number, data, _view: view.ok()?, _window: window })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_needs_modifier() {
        assert_eq!(parse_hotkey("Ctrl+Alt+C"), Some(HotKey::new(Some(Modifiers::CONTROL | Modifiers::ALT), Code::KeyC)));
        assert_eq!(parse_hotkey("Win+F9"), Some(HotKey::new(Some(Modifiers::META), Code::F9)));
        for bad in ["C", "Shift+C", "Ctrl+Привет", "Ctrl+F13", "", "Ctrl"] {
            assert_eq!(parse_hotkey(bad), None, "{bad}");
        }
    }

    #[test]
    fn popup_text_is_not_markup() {
        let page = page(&Popup { code: "<img src=x>".into(), title: "a&b".into(), ..Popup::default() });
        assert!(page.contains("&lt;img src=x>") && page.contains("a&amp;b") && !page.contains("<img"));
    }
}
