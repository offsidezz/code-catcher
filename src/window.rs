//! Окно программы. Отдельный процесс: закрыли окно, и память браузерного движка освободилась.

use std::borrow::Cow;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
#[cfg(windows)]
use tao::platform::windows::{IconExtWindows, WindowExtWindows};
use tao::window::{Icon, WindowBuilder};
use wry::http::{Method, Request, Response};
use wry::{NewWindowResponse, WebContext, WebViewBuilder};

use crate::api::Api;
use crate::config::{self, instance_name, number};
use crate::{files, lang};
use crate::sys::{self, Signal};

const HOME: &str = if cfg!(windows) { "http://app.localhost/" } else { "app://localhost/" };

/// Мост вместо pywebview: ui.js остаётся без изменений.
/// Письма живут во вложенной рамке без скриптов и позвать его не могут.
const BRIDGE: &str = r#"
if (window === window.top) {
  const call = (name) => async (...args) => {
    const answer = await fetch('/api/' + name, { method: 'POST', headers: { 'X-Bridge': '1' }, body: JSON.stringify(args) });
    return answer.json();
  };
  window.pywebview = { api: new Proxy({}, { get: (made, name) => made[name] ||= call(name) }) };
}
"#;

enum Do {
    Show,
    Repaint,
    Leave,
}

fn kind_of(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("html") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("json") => "application/json",
        Some("wasm") => "application/wasm",
        _ => "application/octet-stream",
    }
}

/// Файл скачанной модели: `/models/en-ru/model.bin`. Ничего другого с диска окно не получит.
fn model_file(api: &Api, path: &str) -> Option<Vec<u8>> {
    let (pair, name) = path.strip_prefix("/models/")?.split_once('/')?;
    let good = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if !good(pair) || !good(name.strip_suffix(".bin")?) {
        return None;
    }
    std::fs::read(api.models.folder.join(pair).join(name)).ok()
}

fn answer(api: &Arc<Api>, request: Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = request.uri().path();
    let reply = |status: u16, kind: &str, body: Vec<u8>| {
        let head = Response::builder().status(status).header("Content-Type", kind).header("Cache-Control", "no-store");
        head.body(Cow::Owned(body)).unwrap_or_default()
    };
    if let Some(name) = path.strip_prefix("/api/") {
        // такой заголовок может поставить только наш скрипт, картинка из письма не может
        if request.method() != Method::POST || !request.headers().contains_key("X-Bridge") {
            return reply(403, "text/plain", Vec::new());
        }
        let args: Vec<Value> = serde_json::from_slice(request.body()).unwrap_or_default();
        let result = catch_unwind(AssertUnwindSafe(|| api.call(name, &args)));
        let result = result.unwrap_or_else(|_| json!({"ok": false, "error": "Сбой программы, попробуйте ещё раз"}));
        return reply(200, "application/json", result.to_string().into_bytes());
    }
    let name = if path == "/" { "/ui.html" } else { path };
    let packed = files::get(name);
    match packed.or_else(|| model_file(api, path)) {
        Some(body) => reply(200, kind_of(name), body),
        None => reply(404, "text/plain", Vec::new()),
    }
}

#[cfg(windows)]
fn icon() -> Option<Icon> {
    Icon::from_resource(1, None).ok()
}

#[cfg(not(windows))]
fn icon() -> Option<Icon> {
    Icon::from_rgba(include_bytes!("../assets/icon.rgba").to_vec(), 64, 64).ok()
}

pub fn run(folder: &Path) {
    let settings = config::load(folder);
    lang::set(&lang::choose(&settings));
    let events = EventLoopBuilder::<Do>::with_user_event().build();

    let [red, green, blue] = sys::rgb(settings["colors"]["bg"].as_str().unwrap_or_default());
    let back = (red, green, blue, 255);
    let window = WindowBuilder::new()
        .with_title(lang::tr(sys::TITLE))
        .with_inner_size(LogicalSize::new(1120.0, 740.0))
        .with_min_inner_size(LogicalSize::new(860.0, 560.0))
        .with_window_icon(icon())
        .with_background_color(back)
        .build(&events);
    let Ok(window) = window else { return sys::message_box(&lang::tr("Не получилось открыть окно")) };

    #[cfg(windows)]
    let hwnd = window.hwnd();
    #[cfg(not(windows))]
    let hwnd = 0;
    let paint = {
        let folder = folder.to_path_buf();
        move || sys::paint_title(hwnd, config::load(&folder)["colors"]["bg"].as_str().unwrap_or_default())
    };
    paint();

    let proxy = events.create_proxy();
    let api = Api::new(folder, move || _ = proxy.send_event(Do::Repaint));
    api.hwnd.store(hwnd, std::sync::atomic::Ordering::SeqCst);
    let locker = api.clone();
    let leaver = events.create_proxy();
    let _ = api.on_bye.set(Box::new(move || _ = leaver.send_event(Do::Leave)));

    // постоянный профиль вместо временного: окно открывается в разы быстрее
    let mut context = WebContext::new(Some(folder.join("webview")));
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_asynchronous_custom_protocol("app".into(), move |_, request, responder| {
            let api = api.clone();
            std::thread::spawn(move || responder.respond(answer(&api, request)));
        })
        .with_initialization_script_for_main_only(BRIDGE, true)
        .with_navigation_handler(|url| {
            // Mac и Linux спрашивают и о рамках: текст письма и просмотр файла
            url.starts_with(HOME) || (cfg!(not(windows)) && ["about:", "blob:"].iter().any(|kind| url.starts_with(kind)))
        })
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_background_color(back)
        .with_devtools(false)
        .with_url("app://localhost/");
    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows;
        builder.with_browser_accelerator_keys(false).with_default_context_menus(false)
    };
    #[cfg(not(target_os = "linux"))]
    let view = builder.build(&window);
    #[cfg(target_os = "linux")]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().expect("tao сам создаёт место под страницу"))
    };
    let view = match view {
        Ok(view) => view,
        Err(_) if cfg!(not(windows)) => return sys::message_box(&lang::tr("Не получилось открыть окно")),
        Err(_) => {
            sys::message_box(&lang::tr("Для окна нужен Microsoft Edge WebView2. Сейчас откроется страница, где его можно скачать."));
            return sys::open_link("https://go.microsoft.com/fwlink/p/?LinkId=2124703");
        }
    };

    let (proxy, signal) = (events.create_proxy(), Signal::new(&instance_name(folder)));
    std::thread::spawn(move || loop {
        signal.wait();
        if proxy.send_event(Do::Show).is_err() {
            break;
        }
    });

    let folder = folder.to_path_buf();
    let (mut leaving, mut hidden) = (false, false);
    events.run(move |event, _, flow| {
        match event {
            // крестик: либо сразу выйти, либо спрятаться на заданные минуты
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => {
                // недописанные секунды «Отменить» прошли: доводим отправку и удаление до конца
                window.set_visible(false);
                hidden = true;
                let _ = view.evaluate_script("window.flushPending ? flushPending() : window.pywebview.api.bye()");
                match number(&config::load(&folder), "keep_minutes") {
                    0 => {
                        leaving = true;
                        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_secs(30));
                    }
                    minutes => {
                        *flow = ControlFlow::WaitUntil(Instant::now() + Duration::from_secs(minutes * 60));
                    }
                }
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => *flow = ControlFlow::Exit,
            Event::UserEvent(Do::Leave) if leaving => *flow = ControlFlow::Exit,
            // замок только после того, как отложенная отправка и черновик ушли: запертому окну в них откажут
            Event::UserEvent(Do::Leave) if hidden => locker.lock_again(),
            Event::UserEvent(Do::Show) => {
                if std::mem::take(&mut hidden) {
                    locker.lock_again();
                }
                leaving = false;
                *flow = ControlFlow::Wait;
                window.set_visible(true);
                window.set_minimized(false);
                window.set_focus();
            }
            Event::UserEvent(Do::Repaint) => paint(),
            Event::NewEvents(StartCause::Init) => *flow = ControlFlow::Wait,
            _ => {}
        }
    });
}
