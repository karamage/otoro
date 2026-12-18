mod backend;
mod menu;
mod pages;
mod workspace;

use backend::{fetch_local_bytes, start_backend, BackendProcess, LaunchTarget};
use menu::AppMenu;
use muda::{MenuEvent, MenuId};
use serde::Deserialize;
use std::path::PathBuf;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Theme, WindowBuilder};
use wry::WebViewBuilder;

#[cfg(target_os = "macos")]
use tao::platform::macos::WindowBuilderExtMacOS;

use workspace::{
    default_demo_dir, has_workspace_db, resolve_existing_workspace, DesktopConfig,
};

#[derive(Debug, Deserialize)]
struct IpcRequest {
    id: String,
    method: String,
    #[serde(default)]
    params: serde_json::Value,
}

enum UserEvent {
    Menu(MenuId),
    Ipc(String),
    BackendStarted {
        generation: u64,
        result: Result<BackendProcess, String>,
    },
}

struct CliArgs {
    workspace: Option<PathBuf>,
    demo: bool,
    dev_url: Option<String>,
}

fn parse_args() -> CliArgs {
    let mut args = std::env::args().skip(1);
    let mut out = CliArgs {
        workspace: None,
        demo: false,
        dev_url: None,
    };
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-w" | "--workspace" => {
                if let Some(p) = args.next() {
                    out.workspace = Some(PathBuf::from(p));
                }
            }
            "--demo" => out.demo = true,
            "--dev-url" => {
                if let Some(u) = args.next() {
                    out.dev_url = Some(u);
                }
            }
            _ => {}
        }
    }
    if out.workspace.is_none() {
        if let Ok(env_ws) = std::env::var("OTORO_WORKSPACE") {
            if !env_ws.is_empty() {
                out.workspace = Some(PathBuf::from(env_ws));
            }
        }
    }
    out
}

fn init_bridge_script() -> &'static str {
    r#"
(function() {
  if (window.__OTORO_DESKTOP__) return;
  const platform = navigator.platform.toLowerCase().includes("mac") ? "macos" : (navigator.platform.toLowerCase().includes("win") ? "windows" : "linux");
  if (platform === "macos") {
    document.documentElement.classList.add("otoro-desktop-macos");
  }
  const pending = new Map();
  let seq = 1;
  function callNative(method, params) {
    return new Promise((resolve, reject) => {
      const id = String(seq++);
      pending.set(id, { resolve, reject });
      window.ipc.postMessage(JSON.stringify({ id, method, params: params || {} }));
    });
  }
  window.__OTORO_RESOLVE__ = function(id, ok, value) {
    const entry = pending.get(id);
    if (!entry) return;
    pending.delete(id);
    if (ok) entry.resolve(value);
    else entry.reject(new Error(String(value)));
  };
  window.__OTORO_DESKTOP__ = {
    platform,
    pickDirectory: (title) => callNative("pickDirectory", { title: title || "" }),
    saveDownload: (urlPath, suggestedName) => callNative("saveDownload", { urlPath, suggestedName }),
    openWorkspace: (mode, path) => callNative("openWorkspace", { mode, path: path || null }),
    startDrag: () => { window.ipc.postMessage(JSON.stringify({ id: "0", method: "startDrag", params: {} })); },
    toggleZoom: () => { window.ipc.postMessage(JSON.stringify({ id: "0", method: "toggleZoom", params: {} })); },
  };
})();
"#
}

fn resolve_ipc(webview: &wry::WebView, id: &str, ok: bool, value: serde_json::Value) {
    if id == "0" {
        return;
    }
    let id_json = serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into());
    let val_json = serde_json::to_string(&value).unwrap_or_else(|_| "null".into());
    let script = format!("window.__OTORO_RESOLVE__({id_json}, {ok}, {val_json});");
    let _ = webview.evaluate_script(&script);
}

fn dispatch_menu_to_web(webview: &wry::WebView, action: &str) {
    let action_json = serde_json::to_string(action).unwrap_or_else(|_| "\"\"".into());
    let _ = webview.evaluate_script(&format!(
        "window.dispatchEvent(new CustomEvent('otoro:menu', {{ detail: {{ action: {action_json} }} }}));"
    ));
}

fn pick_folder(title: &str) -> Option<PathBuf> {
    let mut dlg = rfd::FileDialog::new();
    if !title.is_empty() {
        dlg = dlg.set_title(title);
    }
    dlg.pick_folder()
}

fn spawn_target(
    target: LaunchTarget,
    generation: u64,
    proxy: EventLoopProxy<UserEvent>,
) {
    std::thread::spawn(move || {
        let result = start_backend(&target);
        let _ = proxy.send_event(UserEvent::BackendStarted { generation, result });
    });
}

fn main() {
    let cli = parse_args();
    let mut config = DesktopConfig::load();

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let app_menu = AppMenu::build();
    #[cfg(target_os = "macos")]
    app_menu.menu.init_for_nsapp();

    {
        let menu_proxy = proxy.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let _ = menu_proxy.send_event(UserEvent::Menu(event.id));
        }));
    }

    let mut wb = WindowBuilder::new()
        .with_title("大トロ — Otoro")
        .with_inner_size(LogicalSize::new(1420.0, 900.0))
        .with_min_inner_size(LogicalSize::new(960.0, 620.0))
        .with_theme(Some(Theme::Dark));

    #[cfg(target_os = "macos")]
    {
        wb = wb
            .with_titlebar_transparent(true)
            .with_fullsize_content_view(true)
            .with_title_hidden(true);
    }

    let window = wb.build(&event_loop).expect("failed to create window");

    // Determine initial startup target.
    let initial_target: Option<LaunchTarget> = if cli.dev_url.is_some() {
        None
    } else if cli.demo {
        Some(LaunchTarget::Demo {
            dir: default_demo_dir(),
            reset: false,
        })
    } else if let Some(ws) = cli.workspace {
        let resolved = resolve_existing_workspace(&ws);
        let create = !has_workspace_db(&resolved);
        Some(LaunchTarget::Workspace {
            dir: resolved,
            create,
        })
    } else if let Some(last) = config.last_workspace.clone().map(PathBuf::from) {
        if has_workspace_db(&last) {
            Some(LaunchTarget::Workspace {
                dir: last,
                create: false,
            })
        } else {
            None
        }
    } else if let Ok(cwd) = std::env::current_dir() {
        let local = cwd.join(".otoro");
        if has_workspace_db(&local) {
            Some(LaunchTarget::Workspace {
                dir: local,
                create: false,
            })
        } else {
            None
        }
    } else {
        None
    };

    let ipc_proxy = proxy.clone();
    let mut builder = WebViewBuilder::new()
        .with_background_color((17, 22, 31, 255))
        .with_devtools(true)
        .with_initialization_script(init_bridge_script())
        .with_ipc_handler(move |req| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc(req.into_body()));
        });

    if let Some(ref dev_url) = cli.dev_url {
        builder = builder.with_url(dev_url);
    } else if initial_target.is_some() {
        builder = builder.with_html(pages::loading_html("ワークスペースを起動しています…"));
    } else {
        builder = builder.with_html(pages::launcher_html(&config.valid_recent()));
    }

    let webview = builder.build(&window).expect("failed to build webview");

    let mut active_backend: Option<BackendProcess> = None;
    let mut generation: u64 = 0;

    if let Some(target) = initial_target {
        generation += 1;
        spawn_target(target, generation, proxy.clone());
    }

    let dev_url_override = cli.dev_url.clone();

    let start_switch = |target: LaunchTarget,
                        label: &str,
                        active: &mut Option<BackendProcess>,
                        gen: &mut u64,
                        webview: &wry::WebView,
                        proxy: &EventLoopProxy<UserEvent>| {
        if let Some(mut old) = active.take() {
            old.stop();
        }
        *gen += 1;
        let _ = webview.load_html(&pages::loading_html(label));
        spawn_target(target, *gen, proxy.clone());
    };

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;

        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if let Some(mut proc) = active_backend.take() {
                    proc.stop();
                }
                *control_flow = ControlFlow::Exit;
            }
            Event::LoopDestroyed => {
                if let Some(mut proc) = active_backend.take() {
                    proc.stop();
                }
            }
            Event::UserEvent(UserEvent::BackendStarted {
                generation: finished_gen,
                result,
            }) => {
                if finished_gen != generation {
                    // Superseded by a newer workspace switch; drop old process cleanly.
                    if let Ok(mut stale) = result {
                        stale.stop();
                    }
                    return;
                }
                match result {
                    Ok(proc) => {
                        let url = proc.info.url.clone();
                        let name = proc.info.name.clone();
                        config.record_workspace(&PathBuf::from(&proc.info.workspace));
                        window.set_title(&format!("{name} — 大トロ"));
                        active_backend = Some(proc);
                        let _ = webview.load_url(&url);
                    }
                    Err(err) => {
                        let _ = webview.load_html(&pages::error_html(
                            "起動に失敗しました / Failed to Start",
                            &err,
                        ));
                    }
                }
            }
            Event::UserEvent(UserEvent::Menu(id)) => {
                if id == app_menu.open_workspace {
                    if let Some(dir) = pick_folder("Open Otoro Workspace") {
                        let resolved = resolve_existing_workspace(&dir);
                        let create = !has_workspace_db(&resolved);
                        start_switch(
                            LaunchTarget::Workspace {
                                dir: resolved,
                                create,
                            },
                            "ワークスペースを開いています…",
                            &mut active_backend,
                            &mut generation,
                            &webview,
                            &proxy,
                        );
                    }
                } else if id == app_menu.new_workspace {
                    if let Some(dir) = pick_folder("Select Folder for New Otoro Workspace") {
                        let ws_dir = if has_workspace_db(&dir)
                            || dir.file_name().map(|n| n == ".otoro").unwrap_or(false)
                        {
                            dir
                        } else {
                            dir.join(".otoro")
                        };
                        start_switch(
                            LaunchTarget::Workspace {
                                dir: ws_dir,
                                create: true,
                            },
                            "新しいワークスペースを作成しています…",
                            &mut active_backend,
                            &mut generation,
                            &webview,
                            &proxy,
                        );
                    }
                } else if id == app_menu.open_demo {
                    start_switch(
                        LaunchTarget::Demo {
                            dir: default_demo_dir(),
                            reset: false,
                        },
                        "デモワークスペースを準備しています…",
                        &mut active_backend,
                        &mut generation,
                        &webview,
                        &proxy,
                    );
                } else if id == app_menu.add_repo {
                    dispatch_menu_to_web(&webview, "add-repo");
                } else if id == app_menu.export_json {
                    dispatch_menu_to_web(&webview, "export");
                } else if id == app_menu.save_backup {
                    dispatch_menu_to_web(&webview, "backup");
                } else if id == app_menu.palette {
                    dispatch_menu_to_web(&webview, "palette");
                } else if id == app_menu.analyze_all {
                    dispatch_menu_to_web(&webview, "analyze");
                } else if id == app_menu.toggle_split {
                    dispatch_menu_to_web(&webview, "toggle-split");
                } else if id == app_menu.toggle_inspector {
                    dispatch_menu_to_web(&webview, "toggle-inspector");
                } else if id == app_menu.toggle_panel {
                    dispatch_menu_to_web(&webview, "toggle-panel");
                } else if id == app_menu.reload {
                    let _ = webview.evaluate_script("window.location.reload()");
                } else if id == app_menu.devtools {
                    if webview.is_devtools_open() {
                        webview.close_devtools();
                    } else {
                        webview.open_devtools();
                    }
                }
            }
            Event::UserEvent(UserEvent::Ipc(raw)) => {
                let Ok(req) = serde_json::from_str::<IpcRequest>(&raw) else {
                    return;
                };
                match req.method.as_str() {
                    "startDrag" => {
                        let _ = window.drag_window();
                    }
                    "toggleZoom" => {
                        window.set_maximized(!window.is_maximized());
                    }
                    "pickDirectory" => {
                        let title = req
                            .params
                            .get("title")
                            .and_then(|v| v.as_str())
                            .unwrap_or("Select Folder");
                        let picked = pick_folder(title)
                            .map(|p| serde_json::Value::String(p.to_string_lossy().to_string()))
                            .unwrap_or(serde_json::Value::Null);
                        resolve_ipc(&webview, &req.id, true, picked);
                    }
                    "saveDownload" => {
                        let url_path = req
                            .params
                            .get("urlPath")
                            .and_then(|v| v.as_str())
                            .unwrap_or("/api/export");
                        let suggested = req
                            .params
                            .get("suggestedName")
                            .and_then(|v| v.as_str())
                            .unwrap_or("otoro-export.json");
                        let base_url = active_backend
                            .as_ref()
                            .map(|b| b.info.url.as_str())
                            .or(dev_url_override.as_deref());
                        let Some(base_url) = base_url else {
                            resolve_ipc(
                                &webview,
                                &req.id,
                                false,
                                serde_json::Value::String("No active backend".into()),
                            );
                            return;
                        };
                        let Some(dest) = rfd::FileDialog::new().set_file_name(suggested).save_file()
                        else {
                            resolve_ipc(&webview, &req.id, true, serde_json::Value::Bool(false));
                            return;
                        };
                        match fetch_local_bytes(base_url, url_path)
                            .and_then(|bytes| {
                                std::fs::write(&dest, bytes)
                                    .map_err(|e| format!("Failed to write file: {e}"))
                            }) {
                            Ok(()) => resolve_ipc(
                                &webview,
                                &req.id,
                                true,
                                serde_json::Value::Bool(true),
                            ),
                            Err(e) => resolve_ipc(
                                &webview,
                                &req.id,
                                false,
                                serde_json::Value::String(e),
                            ),
                        }
                    }
                    "openWorkspace" => {
                        let mode = req
                            .params
                            .get("mode")
                            .and_then(|v| v.as_str())
                            .unwrap_or("open");
                        let explicit = req
                            .params
                            .get("path")
                            .and_then(|v| v.as_str())
                            .map(PathBuf::from);
                        resolve_ipc(&webview, &req.id, true, serde_json::Value::Null);
                        match mode {
                            "demo" => {
                                start_switch(
                                    LaunchTarget::Demo {
                                        dir: default_demo_dir(),
                                        reset: false,
                                    },
                                    "デモワークスペースを準備しています…",
                                    &mut active_backend,
                                    &mut generation,
                                    &webview,
                                    &proxy,
                                );
                            }
                            "create" => {
                                if let Some(dir) = explicit
                                    .or_else(|| pick_folder("Select Folder for New Otoro Workspace"))
                                {
                                    let ws_dir = if has_workspace_db(&dir)
                                        || dir.file_name().map(|n| n == ".otoro").unwrap_or(false)
                                    {
                                        dir
                                    } else {
                                        dir.join(".otoro")
                                    };
                                    start_switch(
                                        LaunchTarget::Workspace {
                                            dir: ws_dir,
                                            create: true,
                                        },
                                        "新しいワークスペースを作成しています…",
                                        &mut active_backend,
                                        &mut generation,
                                        &webview,
                                        &proxy,
                                    );
                                }
                            }
                            _ => {
                                if let Some(dir) =
                                    explicit.or_else(|| pick_folder("Open Otoro Workspace"))
                                {
                                    let resolved = resolve_existing_workspace(&dir);
                                    let create = !has_workspace_db(&resolved);
                                    start_switch(
                                        LaunchTarget::Workspace {
                                            dir: resolved,
                                            create,
                                        },
                                        "ワークスペースを開いています…",
                                        &mut active_backend,
                                        &mut generation,
                                        &webview,
                                        &proxy,
                                    );
                                }
                            }
                        }
                    }
                    _ => {
                        resolve_ipc(
                            &webview,
                            &req.id,
                            false,
                            serde_json::Value::String(format!("Unknown method: {}", req.method)),
                        );
                    }
                }
            }
            _ => {}
        }
    });
}
