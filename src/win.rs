//! Трей, окошко с кодом, буфер обмена и горячая клавиша на чистом Win32,
//! чтобы фоновая часть занимала минимум памяти.

use std::cell::RefCell;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Mutex;

use windows_sys::Win32::Foundation::{GetLastError, GlobalFree, ERROR_ALREADY_EXISTS, COLORREF, HANDLE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Globalization::GetUserDefaultLocaleName;
use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegDeleteTreeW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, SetEvent, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetLastInputInfo, RegisterHotKey, SendInput, UnregisterHotKey, INPUT, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    KEYEVENTF_UNICODE, LASTINPUTINFO, MOD_NOREPEAT,
};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::lang::tr;
pub use crate::popup::{rgb, Act, Popup, TITLE};
use crate::popup::{is_light, safe_link};
use crate::util::wide;

const WM_TRAY: u32 = WM_APP + 1;

// ---------------- мелочи ----------------
/// true, если другой копии с этим именем нет. Замок держится до конца программы, Windows снимет его сама.
pub fn first_copy(name: &str) -> bool {
    unsafe {
        CreateMutexW(null(), 0, wide(name).as_ptr());
        GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// Именованное событие Windows: фон просит спрятанное окно показаться.
pub struct Signal(isize);

impl Signal {
    pub fn new(name: &str) -> Signal {
        Signal(unsafe { CreateEventW(null(), 0, 0, wide(&format!("{name}-show")).as_ptr()) } as isize)
    }

    pub fn set(&self) {
        unsafe { SetEvent(self.0 as HANDLE) };
    }

    pub fn wait(&self) {
        unsafe { WaitForSingleObject(self.0 as HANDLE, INFINITE) };
    }
}

/// «Ctrl+Alt+C» -> (модификаторы, код клавиши). Без Ctrl, Alt или Win не берём.
pub fn parse_hotkey(text: &str) -> Option<(u32, u32)> {
    let parts: Vec<String> = text.split('+').map(|p| p.trim().to_uppercase()).filter(|p| !p.is_empty()).collect();
    let (key, flags) = parts.split_last()?;
    let mut mods = 0;
    for flag in flags {
        mods |= match flag.as_str() {
            "ALT" => 1,
            "CTRL" => 2,
            "SHIFT" => 4,
            "WIN" => 8,
            _ => return None,
        };
    }
    let code = match key.as_bytes() {
        [c] if c.is_ascii_alphanumeric() => *c as u32,
        [b'F', number @ ..] => {
            0x6F + std::str::from_utf8(number).ok()?.parse::<u32>().ok().filter(|n| (1..=12).contains(n))?
        }
        _ => return None,
    };
    (mods & 0b1011 != 0).then_some((mods, code))
}

/// Буфер может быть на миг занят другой программой: пробуем несколько раз.
fn open_clipboard(owner: HWND) -> bool {
    (0..20).any(|_| unsafe { OpenClipboard(owner) } != 0 || { std::thread::sleep(std::time::Duration::from_millis(30)); false })
}

pub fn set_clipboard(text: &str) -> bool {
    let data = wide(text);
    let size = data.len() * 2;
    // без хозяина Windows не обещает принять данные после очистки буфера
    let owner = ui(|ui| ui.hwnd).unwrap_or(null_mut());
    unsafe {
        if !open_clipboard(owner) {
            return false;
        }
        EmptyClipboard();
        let handle = GlobalAlloc(GMEM_MOVEABLE, size);
        let target = if handle.is_null() { null_mut() } else { GlobalLock(handle) };
        let mut ok = false;
        if !target.is_null() {
            std::ptr::copy_nonoverlapping(data.as_ptr() as *const u8, target as *mut u8, size);
            GlobalUnlock(handle);
            ok = !SetClipboardData(13, handle).is_null(); // CF_UNICODETEXT
        }
        if !ok && !handle.is_null() {
            GlobalFree(handle);
        }
        CloseClipboard();
        ok
    }
}

pub fn set_autostart(enabled: bool) {
    let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let name = wide("CodeCatcher");
    let Ok(exe) = std::env::current_exe() else { return };
    unsafe {
        if enabled {
            let value = wide(&format!("\"{}\" --tray", exe.display()));
            RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), REG_SZ, value.as_ptr() as _, value.len() as u32 * 2);
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr());
        }
    }
}

/// Открыть сайт или почтовую ссылку программой по умолчанию.
pub fn open_link(url: &str) {
    if !safe_link(url) {
        return;
    }
    #[cfg(feature = "fake")]
    return note(url);
    #[cfg(not(feature = "fake"))]
    unsafe {
        ShellExecuteW(null_mut(), wide("open").as_ptr(), wide(url).as_ptr(), null(), null(), SW_SHOWNORMAL);
    }
}

/// Показать файл в проводнике, но не открывать: вложению не доверяем.
pub fn reveal(path: &Path) {
    #[cfg(feature = "fake")]
    note(&path.display().to_string());
    #[cfg(not(feature = "fake"))]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
    }
}

/// При проверках вместо открытия чужих программ пишем, что открылось бы.
#[cfg(feature = "fake")]
fn note(what: &str) {
    use std::io::Write;
    let Ok(folder) = crate::config::data_dir() else { return };
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(folder.join("opened.log")) {
        let _ = writeln!(file, "{what}");
    }
}

/// Вопрос с кнопками «Да» и «Нет».
pub fn ask(text: &str) -> bool {
    let style = MB_ICONQUESTION | MB_YESNO | MB_SETFOREGROUND;
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(&tr(TITLE)).as_ptr(), style) == IDYES }
}

pub fn registry_set(key: &str, name: &str, value: &str) {
    let value = wide(value);
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr(), REG_SZ, value.as_ptr() as _, value.len() as u32 * 2);
    }
}

pub fn registry_delete_tree(key: &str) {
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(key).as_ptr()) };
}

/// Рабочий стол: его часто переносят в OneDrive.
pub fn desktop_folder() -> Option<std::path::PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_Desktop, SHGetKnownFolderPath, KF_FLAG_DEFAULT};
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Desktop, KF_FLAG_DEFAULT, None).ok()?;
        let text = path.to_string().ok();
        windows::Win32::System::Com::CoTaskMemFree(Some(path.0 as _));
        text.map(Into::into)
    }
}

pub fn message_box(text: &str) {
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(&tr(TITLE)).as_ptr(), MB_ICONINFORMATION | MB_SETFOREGROUND) };
}

/// Очистить буфер, если в нём всё ещё лежит этот код.
pub fn clear_clipboard(code: &str) {
    let owner = ui(|ui| ui.hwnd).unwrap_or(null_mut());
    unsafe {
        if !open_clipboard(owner) {
            return;
        }
        let handle = GetClipboardData(13);
        let data = if handle.is_null() { null() } else { GlobalLock(handle) as *const u16 };
        if !data.is_null() {
            let wanted = wide(code);
            // размер блока известен, дальше него не читаем
            let size = GlobalSize(handle) / 2;
            let same = size >= wanted.len() && (0..wanted.len()).all(|i| *data.add(i) == wanted[i]);
            GlobalUnlock(handle);
            if same {
                EmptyClipboard();
            }
        }
        CloseClipboard();
    }
}

/// Напечатать текст туда, где сейчас курсор.
pub fn type_text(text: &str) {
    let key = |code: u16, scan: u16, flags: u32| {
        let mut input: INPUT = unsafe { std::mem::zeroed() };
        input.r#type = INPUT_KEYBOARD;
        input.Anonymous.ki = KEYBDINPUT { wVk: code, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
        input
    };
    // зажатые Ctrl и Alt превратили бы буквы в команды: ждём, пока человек их отпустит
    let held = || [0x10, 0x11, 0x12, 0x5B, 0x5C].iter().any(|k| unsafe { GetAsyncKeyState(*k) } < 0);
    for _ in 0..100 {
        if !held() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    if held() {
        return;
    }
    let inputs: Vec<INPUT> = text.encode_utf16()
        .flat_map(|c| [key(0, c, KEYEVENTF_UNICODE), key(0, c, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP)]).collect();
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
}

/// Сколько секунд человек не трогал мышь и клавиатуру.
pub fn idle_seconds() -> u64 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        if GetLastInputInfo(&mut info) == 0 {
            return 0;
        }
        (GetTickCount().wrapping_sub(info.dwTime) / 1000) as u64
    }
}

/// Язык Windows: «ru-RU».
pub fn language() -> String {
    let mut name = [0u16; 85];
    let size = unsafe { GetUserDefaultLocaleName(name.as_mut_ptr(), 85) };
    String::from_utf16_lossy(&name[..(size as usize).saturating_sub(1)])
}

/// Windows Hello: лицо, палец или PIN. Ошибка означает «не пускать».
pub fn hello(hwnd: isize, question: &str) -> crate::error::Result<()> {
    use crate::error::Error;
    use windows::Security::Credentials::UI::{UserConsentVerificationResult as Answer, UserConsentVerifier};
    use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
    let ask = || -> windows::core::Result<Answer> {
        let shell = windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()?;
        let hwnd = windows::Win32::Foundation::HWND(hwnd as *mut std::ffi::c_void);
        let wait: windows_future::IAsyncOperation<Answer> =
            unsafe { shell.RequestVerificationForWindowAsync(hwnd, &windows::core::HSTRING::from(question))? };
        wait.join()
    };
    match ask() {
        Ok(Answer::Verified) => Ok(()),
        Ok(Answer::DeviceNotPresent | Answer::NotConfiguredForUser | Answer::DisabledByPolicy) => {
            Err(Error::text("Windows Hello на этом компьютере не настроен"))
        }
        Ok(_) => Err(Error::text("Вход не подтверждён")),
        Err(_) => Err(Error::text("Windows Hello на этом компьютере не настроен")),
    }
}

/// Открыть папку программы в проводнике.
pub fn open_folder(path: &Path) {
    #[cfg(feature = "fake")]
    note(&path.display().to_string());
    #[cfg(not(feature = "fake"))]
    let _ = std::process::Command::new("explorer").arg(path).spawn();
}

/// Поднять окно программы, если оно есть.
pub fn focus_window() {
    unsafe {
        let window = FindWindowW(null(), wide(&tr(TITLE)).as_ptr());
        if !window.is_null() {
            SetForegroundWindow(window);
        }
    }
}

fn color_ref([red, green, blue]: [u8; 3]) -> COLORREF {
    red as u32 | (green as u32) << 8 | (blue as u32) << 16
}

fn mix(one: [u8; 3], two: [u8; 3], share: f32) -> [u8; 3] {
    std::array::from_fn(|i| (one[i] as f32 * share + two[i] as f32 * (1.0 - share)) as u8)
}

/// Заголовок окна в цвет темы.
pub fn paint_title(hwnd: isize, color: &str) {
    let [red, green, blue] = rgb(color);
    let dark = u32::from(red as f32 * 0.3 + green as f32 * 0.6 + blue as f32 * 0.1 < 140.0);
    // 20: тёмный заголовок, 35: цвет заголовка (Windows 11)
    for (attribute, value) in [(20, dark), (35, color_ref([red, green, blue]))] {
        unsafe { DwmSetWindowAttribute(hwnd as HWND, attribute, &value as *const u32 as _, 4) };
    }
}

// ---------------- трей и окошко ----------------
type Task = Box<dyn FnOnce() + Send>;
type OnMenu = Box<dyn Fn(&'static str)>;

struct Ui {
    hwnd: HWND,
    icon: HICON,
    scale: f64,
    taskbar: u32,
    tasks: Receiver<Task>,
    popup: Option<(HWND, Popup)>,
}

thread_local! {
    static UI: RefCell<Option<Ui>> = const { RefCell::new(None) };
    static ON_MENU: RefCell<Option<OnMenu>> = const { RefCell::new(None) };
}

/// Коротко заглянуть в состояние. Внутри нельзя звать функции Windows, которые шлют сообщения окнам.
fn ui<T>(work: impl FnOnce(&mut Ui) -> T) -> Option<T> {
    UI.with(|ui| ui.borrow_mut().as_mut().map(work))
}

/// Выполняет работу в потоке цикла сообщений, звать можно откуда угодно.
pub struct Shell {
    tasks: Mutex<Sender<Task>>,
    hwnd: isize,
}

impl Shell {
    pub fn post(&self, task: impl FnOnce() + Send + 'static) {
        let _ = self.tasks.lock().unwrap().send(Box::new(task));
        unsafe { PostMessageW(self.hwnd as HWND, WM_APP, 0, 0) };
    }

    pub fn quit(&self) {
        self.post(|| unsafe { PostQuitMessage(0) });
    }
}

/// Создать значок. Дальше этот же поток должен вызвать run().
pub fn create_shell(on_menu: impl Fn(&'static str) + 'static) -> Shell {
    let (sender, tasks) = channel();
    unsafe {
        let instance = GetModuleHandleW(null());
        let classes: [(&str, WNDPROC); 2] = [("CodeCatcherTray", Some(on_main)), ("CodeCatcherPopup", Some(on_popup))];
        for (name, proc) in classes {
            let name = wide(name);
            let mut class: WNDCLASSW = std::mem::zeroed();
            class.lpfnWndProc = proc;
            class.hInstance = instance;
            class.lpszClassName = name.as_ptr();
            class.hCursor = LoadCursorW(null_mut(), IDC_ARROW);
            RegisterClassW(&class);
        }
        let size = GetSystemMetrics(SM_CXSMICON);
        let mut icon = LoadImageW(instance, 1 as _, IMAGE_ICON, size, size, 0) as HICON;
        if icon.is_null() {
            icon = LoadIconW(null_mut(), IDI_APPLICATION);
        }
        let hwnd = CreateWindowExW(
            0, wide("CodeCatcherTray").as_ptr(), wide("").as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), instance, null(),
        );
        let taskbar = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        let scale = GetDpiForSystem().max(96) as f64 / 96.0;
        UI.set(Some(Ui { hwnd, icon, scale, taskbar, tasks, popup: None }));
        ON_MENU.set(Some(Box::new(on_menu)));
        tray(NIM_ADD);
        Shell { tasks: Mutex::new(sender), hwnd: hwnd as isize }
    }
}

pub fn run() {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
    tray(NIM_DELETE);
}

fn tray(action: u32) {
    let Some((hwnd, icon)) = ui(|ui| (ui.hwnd, ui.icon)) else { return };
    unsafe {
        let mut data: NOTIFYICONDATAW = std::mem::zeroed();
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = hwnd;
        data.uID = 1;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        data.uCallbackMessage = WM_TRAY;
        data.hIcon = icon;
        for (to, from) in data.szTip.iter_mut().zip(wide(&tr(TITLE))) {
            *to = from;
        }
        Shell_NotifyIconW(action, &data);
    }
}

/// Только из потока цикла (через post). Номер 1: проверить почту, 2: вставить код. Пустая строка снимает клавишу.
pub fn set_hotkey(id: i32, text: &str) -> bool {
    let Some(hwnd) = ui(|ui| ui.hwnd) else { return false };
    unsafe {
        UnregisterHotKey(hwnd, id);
        // удержание клавиши не повторяет действие
        text.is_empty() || parse_hotkey(text).is_some_and(|(mods, key)| RegisterHotKey(hwnd, id, mods | MOD_NOREPEAT, key) != 0)
    }
}

fn choose(action: &'static str) {
    ON_MENU.with(|on_menu| {
        if let Some(on_menu) = on_menu.borrow().as_ref() {
            on_menu(action);
        }
    });
}

unsafe extern "system" fn on_main(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_APP => {
            while let Some(Ok(task)) = ui(|ui| ui.tasks.try_recv()) {
                task();
            }
        }
        WM_HOTKEY => choose(if wparam == 2 { "paste" } else { "check" }),
        WM_TRAY => match lparam as u32 {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK => choose("open"),
            WM_RBUTTONUP => menu(hwnd),
            _ => {}
        },
        // проводник перезапустился: вернуть значок
        _ if ui(|ui| ui.taskbar) == Some(message) => tray(NIM_ADD),
        _ => {}
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

unsafe fn menu(hwnd: HWND) {
    const ITEMS: [(&str, &str); 4] = [
        ("open", "Открыть"),
        ("check", "Проверить почту сейчас"),
        ("copy", "Скопировать последний код"),
        ("quit", "Выход"),
    ];
    let menu = CreatePopupMenu();
    for (number, (_, title)) in ITEMS.iter().enumerate() {
        AppendMenuW(menu, MF_STRING, number + 1, wide(&tr(title)).as_ptr());
    }
    let mut point = POINT { x: 0, y: 0 };
    GetCursorPos(&mut point);
    SetForegroundWindow(hwnd);
    let choice = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, point.x, point.y, 0, hwnd, null());
    DestroyMenu(menu);
    if let Some((action, _)) = (choice as usize).checked_sub(1).and_then(|i| ITEMS.get(i)) {
        choose(action);
    }
}

fn px(value: i32) -> i32 {
    ui(|ui| (value as f64 * ui.scale) as i32).unwrap_or(value)
}

fn area(x: i32, y: i32, width: i32, height: i32) -> RECT {
    RECT { left: px(x), top: px(y), right: px(x + width), bottom: px(y + height) }
}

/// Показать окошко. Только из потока цикла (через post).
pub fn popup(data: Popup) {
    unsafe {
        if let Some((old, _)) = ui(|ui| ui.popup.take()).flatten() {
            DestroyWindow(old);
        }
        if data.sound {
            MessageBeep(match data.sound_kind.as_str() {
                "alert" => MB_ICONWARNING,
                "strong" => MB_ICONERROR,
                "soft" => MB_OK,
                _ => MB_ICONINFORMATION,
            });
        }
        let (width, height, gap) = (px(340), px(172), px(16));
        let mut work = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut work as *mut RECT as _, 0);
        let x = if data.corner.ends_with('l') { work.left + gap } else { work.right - width - gap };
        let y = if data.corner.starts_with('t') { work.top + gap } else { work.bottom - height - gap };
        // поверх всех, без кнопки на панели задач и не забирая фокус
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, wide("CodeCatcherPopup").as_ptr(), wide("").as_ptr(),
            WS_POPUP, x, y, width, height, null_mut(), null_mut(), GetModuleHandleW(null()), null(),
        );
        let [bg, text, _] = data.colors;
        // Windows 11 сама скруглит углы и даст тень: 33 форма углов, 34 цвет рамки
        for (attribute, value) in [(33, 2), (34, color_ref(mix(text, bg, 0.25)))] {
            DwmSetWindowAttribute(hwnd, attribute, &value as *const u32 as _, 4);
        }
        let time = data.seconds.max(3) as u32 * 1000;
        ui(|ui| ui.popup = Some((hwnd, data)));
        ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        SetTimer(hwnd, 1, time, None);
    }
}

unsafe fn fill(hdc: HDC, rect: &RECT, color: [u8; 3]) {
    let brush = CreateSolidBrush(color_ref(color));
    FillRect(hdc, rect, brush);
    DeleteObject(brush);
}

unsafe fn write(hdc: HDC, text: &str, mut rect: RECT, size: i32, color: [u8; 3], bold: bool, center: bool) {
    let weight = if bold { 700 } else { 400 };
    let font = CreateFontW(-px(size), 0, 0, 0, weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, wide("Segoe UI").as_ptr());
    let old = SelectObject(hdc, font);
    SetTextColor(hdc, color_ref(color));
    // в одну строку, с многоточием, без разбора «&»
    let style = DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS | if center { DT_CENTER } else { 0 };
    DrawTextW(hdc, wide(text).as_ptr(), -1, &mut rect, style);
    SelectObject(hdc, old);
    DeleteObject(font);
}

/// Скруглённые кнопки: GDI рисует края лесенкой, поэтому рисуем вчетверо крупнее и сжимаем.
unsafe fn shapes(hdc: HDC, size: (i32, i32), bg: [u8; 3], buttons: &[(RECT, [u8; 3], [u8; 3])]) {
    const ZOOM: i32 = 4;
    let (width, height) = size;
    let memory = CreateCompatibleDC(hdc);
    let bitmap = CreateCompatibleBitmap(hdc, width * ZOOM, height * ZOOM);
    let old = SelectObject(memory, bitmap);
    fill(memory, &RECT { left: 0, top: 0, right: width * ZOOM, bottom: height * ZOOM }, bg);
    for (rect, inside, border) in buttons {
        let brush = CreateSolidBrush(color_ref(*inside));
        let pen = CreatePen(PS_INSIDEFRAME, ZOOM, color_ref(*border));
        let (old_brush, old_pen) = (SelectObject(memory, brush), SelectObject(memory, pen));
        let round = px(18) * ZOOM;
        RoundRect(memory, rect.left * ZOOM, rect.top * ZOOM, rect.right * ZOOM, rect.bottom * ZOOM, round, round);
        SelectObject(memory, old_brush);
        SelectObject(memory, old_pen);
        DeleteObject(brush);
        DeleteObject(pen);
    }
    SetStretchBltMode(hdc, HALFTONE);
    StretchBlt(hdc, 0, 0, width, height, memory, 0, 0, width * ZOOM, height * ZOOM, SRCCOPY);
    SelectObject(memory, old);
    DeleteObject(bitmap);
    DeleteDC(memory);
}

unsafe fn paint(hwnd: HWND, data: &Popup) {
    let [bg, text, accent] = data.colors;
    let border = mix(text, bg, 0.25);
    let mut paint: PAINTSTRUCT = std::mem::zeroed();
    let hdc = BeginPaint(hwnd, &mut paint);
    SetBkMode(hdc, TRANSPARENT as _);
    let (main, close) = (area(16, 122, 190, 34), area(214, 122, 110, 34));
    let mut buttons = vec![(close, mix(text, bg, 0.08), border)];
    if data.main.is_some() {
        buttons.push((main, accent, accent));
    }
    shapes(hdc, (px(340), px(172)), bg, &buttons);
    write(hdc, &data.title, area(16, 10, 308, 24), 15, text, true, false);
    write(hdc, &data.subtitle, area(16, 34, 308, 18), 12, mix(text, bg, 0.6), false, false);
    write(hdc, &data.code, area(16, 56, 308, 56), data.code_size(), text, true, false);
    if let Some((label, _)) = &data.main {
        write(hdc, label, main, 13, if is_light(accent) { [0; 3] } else { [255; 3] }, false, true);
    }
    write(hdc, &data.second.as_ref().map_or_else(|| tr("Закрыть"), |s| s.0.clone()), close, 13, text, false, true);
    EndPaint(hwnd, &paint);
}

unsafe extern "system" fn on_popup(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let data = || ui(|ui| ui.popup.as_ref().filter(|(h, _)| *h == hwnd).map(|(_, data)| data.clone())).flatten();
    match message {
        WM_PAINT => {
            if let Some(data) = data() {
                paint(hwnd, &data);
                return 0;
            }
        }
        WM_LBUTTONUP => {
            let (x, y) = (lparam as i16 as i32, (lparam >> 16) as i16 as i32);
            if (px(122)..=px(156)).contains(&y) {
                let button = if (px(214)..=px(324)).contains(&x) {
                    let second = data().and_then(|d| d.second);
                    DestroyWindow(hwnd);
                    second
                } else {
                    let main = data().and_then(|d| d.main).filter(|_| (px(16)..=px(206)).contains(&x));
                    if main.is_some() {
                        DestroyWindow(hwnd);
                    }
                    main
                };
                if let Some((_, act)) = button {
                    act();
                }
            }
            return 0;
        }
        WM_TIMER => {
            let mut point = POINT { x: 0, y: 0 };
            let mut rect = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetCursorPos(&mut point);
            GetWindowRect(hwnd, &mut rect);
            // пока мышь над окошком, не закрываем
            if !((rect.left..=rect.right).contains(&point.x) && (rect.top..=rect.bottom).contains(&point.y)) {
                DestroyWindow(hwnd);
            }
            return 0;
        }
        WM_DESTROY => {
            ui(|ui| ui.popup.take_if(|(h, _)| *h == hwnd));
        }
        _ => {}
    }
    DefWindowProcW(hwnd, message, wparam, lparam)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_needs_modifier() {
        assert_eq!(parse_hotkey("Ctrl+Alt+C"), Some((3, 'C' as u32)));
        assert_eq!(parse_hotkey("Win+F9"), Some((8, 0x78)));
        for bad in ["C", "Shift+C", "Ctrl+Привет", "Ctrl+F13", "", "Ctrl"] {
            assert_eq!(parse_hotkey(bad), None, "{bad}");
        }
    }

    #[test]
    fn colors() {
        assert_eq!(rgb("#0c10ff"), [12, 16, 255]);
        assert_eq!(mix([255; 3], [0; 3], 0.25), [63; 3]);
    }
}
