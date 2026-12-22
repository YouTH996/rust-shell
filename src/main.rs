#![windows_subsystem = "windows"]
mod credentials;
mod drag;
mod files;
mod local;
mod monitor;
mod ssh;
#[cfg(test)]
mod tests;

use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;
use std::{borrow::Cow, collections::HashMap, path::PathBuf};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy},
    window::{Icon, WindowBuilder},
};
use tokio::sync::{mpsc, oneshot};
use wry::{WebContext, WebViewBuilder, WebViewBuilderExtWindows, http::Response};

enum UiEvent {
    Drag(wry::DragDropEvent),
    Request(u32, Command),
    Send(String),
}

#[derive(Clone)]
struct Ui {
    id: u32,
    uploads: files::upload::Prompts,
    sender: std::sync::Arc<dyn Fn(serde_json::Value) + Send + Sync>,
}

impl Ui {
    fn new(id: u32, proxy: EventLoopProxy<UiEvent>) -> Self {
        Self {
            id,
            uploads: Default::default(),
            sender: std::sync::Arc::new(move |event| {
                let _ = proxy.send_event(UiEvent::Send(format!("window.receive?.({event})")));
            }),
        }
    }

    fn emit(&self, kind: &str, value: impl serde::Serialize) {
        let event = json!({"id":self.id, "kind":kind, "value":value});
        (self.sender)(event);
    }

    fn output(&self, bytes: &[u8]) {
        self.emit("data", STANDARD.encode(bytes));
    }
}

#[derive(Deserialize, Clone, Copy)]
struct Size {
    cols: u16,
    rows: u16,
}

#[derive(Deserialize)]
struct Request {
    id: u32,
    #[serde(flatten)]
    command: Command,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "camelCase")]
enum Command {
    Start {
        target: Option<ssh::Target>,
        size: Size,
    },
    Input {
        data: String,
    },
    Resize {
        size: Size,
    },
    Files {
        request: files::Request,
    },
    FileDrop {
        token: u64,
        path: Option<String>,
        #[serde(default)]
        current: String,
    },
    Trust {
        accept: bool,
    },
    UploadDecision {
        token: u64,
        choice: files::upload::Choice,
        #[serde(rename = "applyAll")]
        apply_all: bool,
    },
    Close,
    ChooseKey,
    ForgetPassword {
        profile: credentials::Account,
        token: u32,
    },
}

struct Session {
    tx: mpsc::UnboundedSender<Command>,
    uploads: files::upload::Prompts,
    trust: Option<oneshot::Sender<bool>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type Commands = mpsc::UnboundedReceiver<Command>;

fn dispatch(sessions: &mut HashMap<u32, Session>, ui: Ui, cmd: Command) {
    let id = ui.id;
    match cmd {
        Command::Start { target, size } => {
            sessions.remove(&id);
            let (tx, rx) = mpsc::unbounded_channel();
            let (trust, verify) = oneshot::channel();
            let uploads = ui.uploads.clone();
            let task = tokio::spawn(async move {
                let result = if let Some(target) = target {
                    ssh::run(ui.clone(), target, size, rx, verify).await
                } else {
                    local::run(ui.clone(), size, rx).await
                };
                ui.emit("closed", result.err().map(|e| format!("{e:#}")));
            });
            sessions.insert(
                id,
                Session {
                    tx,
                    uploads,
                    trust: Some(trust),
                    task,
                },
            );
        }
        Command::Close => {
            sessions.remove(&id);
        }
        Command::ForgetPassword { profile, token } => {
            tokio::task::spawn_blocking(move || {
                let error = profile.forget().err().map(|e| format!("{e:#}"));
                ui.emit("passwordForgotten", json!({"token":token,"error":error}));
            });
        }
        Command::ChooseKey => {
            tokio::task::spawn_blocking(move || {
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("选择 SSH 私钥")
                    .pick_file()
                {
                    ui.emit("key", path);
                }
            });
        }
        Command::UploadDecision {
            token,
            choice,
            apply_all,
        } => {
            if let Some(session) = sessions.get(&id) {
                session.uploads.answer(token, choice, apply_all);
            }
        }
        Command::Trust { accept } => {
            if let Some(tx) = sessions.get_mut(&id).and_then(|s| s.trust.take()) {
                let _ = tx.send(accept);
            }
        }
        other => {
            if let Some(session) = sessions.get(&id) {
                let _ = session.tx.send(other);
            }
        }
    }
}

#[cfg(not(test))]
fn data_dir() -> PathBuf {
    PathBuf::from(std::env::var_os("LOCALAPPDATA").expect("LOCALAPPDATA")).join("RustShell")
}
#[cfg(test)]
fn data_dir() -> PathBuf {
    let dir = std::env::current_dir()
        .unwrap()
        .join("target")
        .join(format!("test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn asset(path: &str) -> Response<Cow<'static, [u8]>> {
    let data: &'static [u8] = match path {
        "/" | "/index.html" => include_bytes!("../ui/index.html"),
        "/app.js" => include_bytes!("../ui/app.js"),
        "/quick.js" => include_bytes!("../ui/quick.js"),
        "/quick.css" => include_bytes!("../ui/quick.css"),
        "/files.js" => include_bytes!("../ui/files.js"),
        "/context.js" => include_bytes!("../ui/context.js"),
        "/context.css" => include_bytes!("../ui/context.css"),
        "/panels.js" => include_bytes!("../ui/panels.js"),
        "/app.css" => include_bytes!("../ui/app.css"),
        "/vendor/icons.js" => include_bytes!("../ui/vendor/icons.js"),
        "/vendor/xterm.js" => include_bytes!("../ui/vendor/xterm.js"),
        "/vendor/xterm.css" => include_bytes!("../ui/vendor/xterm.css"),
        "/vendor/addon-fit.js" => include_bytes!("../ui/vendor/addon-fit.js"),
        "/vendor/addon-search.js" => include_bytes!("../ui/vendor/addon-search.js"),
        _ => {
            return Response::builder()
                .status(404)
                .body(Cow::Borrowed(&[][..]))
                .unwrap();
        }
    };
    let mime = if path.ends_with(".js") {
        "text/javascript"
    } else if path.ends_with(".css") {
        "text/css"
    } else {
        "text/html"
    };
    Response::builder()
        .header("Content-Type", format!("{mime}; charset=utf-8"))
        .header("Cache-Control","no-store")
        .header("Content-Security-Policy", "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'")
        .body(Cow::Borrowed(data)).unwrap()
}

fn icon() -> Icon {
    let mut rgba = Vec::new();
    for y in 0i32..64 {
        for x in 0i32..64 {
            let dx = (x - x.clamp(14, 49)).abs();
            let dy = (y - y.clamp(14, 49)).abs();
            let fg = ((12..32).contains(&x) && ((y - 30).abs() - (27 - x)).abs() < 5)
                || ((32..52).contains(&x) && (41..47).contains(&y));
            let color = if dx * dx + dy * dy > 196 {
                [0, 0, 0, 0]
            } else if fg {
                [255; 4]
            } else {
                [44, 126 - y as u8 / 2, 243, 255]
            };
            rgba.extend(color);
        }
    }
    Icon::from_rgba(rgba, 64, 64).unwrap()
}

fn webview(context: &mut WebContext) -> WebViewBuilder<'_> {
    WebViewBuilder::new_with_web_context(context)
        .with_custom_protocol("rustshell".into(), |_, req| asset(req.uri().path()))
        .with_https_scheme(true)
        .with_navigation_handler(|url| {
            matches!(
                url.as_str(),
                "https://rustshell.localhost/" | "rustshell://localhost/"
            )
        })
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_clipboard(true)
        .with_browser_accelerator_keys(false)
        .with_devtools(false)
        .with_url("rustshell://localhost/")
}

fn desktop() -> Result<()> {
    std::fs::create_dir_all(data_dir())?;
    let runtime = tokio::runtime::Runtime::new()?;
    let _enter = runtime.enter();
    let events = EventLoopBuilder::<UiEvent>::with_user_event().build();
    let proxy = events.create_proxy();
    let sender = proxy.clone();
    let screen = events
        .primary_monitor()
        .map(|m| m.size().to_logical::<f64>(m.scale_factor()));
    let size = match screen {
        Some(s) => LogicalSize::new(
            (s.width - 60.).clamp(850., 1380.),
            (s.height - 104.).clamp(560., 880.),
        ),
        None => LogicalSize::new(1200., 760.),
    };
    let window = WindowBuilder::new()
        .with_title("RustShell")
        .with_window_icon(Some(icon()))
        .with_inner_size(size)
        .with_min_inner_size(LogicalSize::new(850, 560))
        .build(&events)?;
    let mut context = WebContext::new(Some(data_dir().join("WebView")));
    let drag_sender = proxy.clone();
    let mut drops = drag::Drops::default();
    let view = webview(&mut context)
        .with_drag_drop_handler(move |event| {
            let _ = drag_sender.send_event(UiEvent::Drag(event));
            true
        })
        .with_ipc_handler(move |req| {
            if let Ok(Request { id, command }) = serde_json::from_str(req.body()) {
                let _ = sender.send_event(UiEvent::Request(id, command));
            }
        })
        .build(&window)?;
    let mut sessions = HashMap::new();
    let monitor = Ui::new(0, proxy.clone());
    std::thread::spawn(move || {
        if let Err(e) = monitor::local(&monitor) {
            monitor.emit("monitorError", e.to_string());
        }
    });
    events.run(move |event, _, flow| {
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(UiEvent::Send(script)) => {
                let _ = view.evaluate_script(&script);
            }
            Event::UserEvent(UiEvent::Drag(event)) => {
                let data = drops.event(event);
                let _ = view.evaluate_script(&format!("window.fileDrag?.({data})"));
            }
            Event::UserEvent(UiEvent::Request(id, cmd)) => {
                let ui = Ui::new(id, proxy.clone());
                match drops.resolve(cmd) {
                    Ok(Some(cmd)) => dispatch(&mut sessions, ui, cmd),
                    Ok(None) => {}
                    Err(err) => ui.emit("fileError", err.to_string()),
                }
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                sessions.clear();
                *flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}

fn main() {
    if let Err(e) = desktop() {
        rfd::MessageDialog::new()
            .set_title("RustShell")
            .set_description(format!("无法启动，请检查 WebView2 运行时。\n{e:#}"))
            .show();
    }
}
