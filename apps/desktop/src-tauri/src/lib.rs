pub mod config;
pub mod desktop_api;
pub mod postgres;
pub mod runtime;

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use neuroute_observability::redaction::redact_sensitive_text;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WindowEvent};
use tokio::sync::Mutex;

use crate::runtime::{start_desktop_engine, DesktopEngineHandle};

fn append_boot_log(data_dir: &Path, level: &str, message: &str) {
    let _ = std::fs::create_dir_all(data_dir);
    let sanitized = redact_sensitive_text(message);
    let line = format!(
        "[{}] [{level}] {sanitized}\n",
        chrono::Utc::now().to_rfc3339()
    );
    if let Ok(mut file) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(data_dir.join("desktop-boot.log"))
    {
        let _ = file.write_all(line.as_bytes());
    }
}

struct ManagedEngineState {
    handle: Mutex<Option<Arc<DesktopEngineHandle>>>,
    gateway_url: std::sync::RwLock<String>,
    data_dir: PathBuf,
}

fn resolve_dashboard_dist_dir(app: &AppHandle) -> Result<PathBuf, String> {
    if let Ok(res_dir) = app.path().resource_dir() {
        let bundled = res_dir.join("dashboard");
        if bundled.join("index.html").is_file() {
            return Ok(bundled);
        }
    }

    // Fallback for `tauri dev` or direct `target/release/neuroute-desktop.exe` runs inside repo
    let mut dev_candidates = vec![
        PathBuf::from("../../dashboard/dist"),
        PathBuf::from("apps/dashboard/dist"),
    ];
    if let Ok(exe_path) = std::env::current_exe() {
        for ancestor in exe_path.ancestors().take(6) {
            dev_candidates.push(ancestor.join("dashboard/dist"));
            dev_candidates.push(ancestor.join("apps/dashboard/dist"));
        }
    }
    for candidate in dev_candidates {
        if candidate.join("index.html").is_file() {
            return Ok(candidate);
        }
    }

    Err(
        "File tampilan Dashboard (index.html) tidak ditemukan. Jalankan build Dashboard terlebih dahulu."
            .to_owned(),
    )
}

fn send_splash_progress(app: &AppHandle, pct: u8, status: &str, hint: &str) {
    if let Some(win) = app.get_webview_window("main") {
        let status_json = serde_json::to_string(status).unwrap_or_else(|_| "\"...\"".to_owned());
        let hint_json = serde_json::to_string(hint).unwrap_or_else(|_| "\"\"".to_owned());
        let js = format!(
            "if (window.__neurouteBootUpdate) window.__neurouteBootUpdate({pct}, {status_json}, {hint_json});"
        );
        let _ = win.eval(&js);
    }
}

fn send_splash_error(app: &AppHandle, message: &str) {
    if let Some(win) = app.get_webview_window("main") {
        let msg_json = serde_json::to_string(message).unwrap_or_else(|_| "\"Error\"".to_owned());
        let js = format!("if (window.__neurouteBootError) window.__neurouteBootError({msg_json});");
        let _ = win.eval(&js);
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    }
}

fn copy_text_to_clipboard(text: &str) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        use std::process::{Command, Stdio};
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if let Ok(mut child) = Command::new("cmd")
            .args(["/C", "clip"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .spawn()
        {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            let _ = child.wait();
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = text;
    }
}

fn open_folder_in_os(dir: &std::path::Path) {
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("explorer").arg(dir).spawn();
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(dir).spawn();
    #[cfg(target_os = "linux")]
    let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
}

fn build_system_tray(app: &AppHandle) -> Result<(), tauri::Error> {
    let open_item = MenuItem::with_id(app, "open", "Buka NEUROUTE", true, None::<&str>)?;
    let copy_item = MenuItem::with_id(
        app,
        "copy_url",
        "Salin Alamat Gateway (/v1)",
        true,
        None::<&str>,
    )?;
    let folder_item = MenuItem::with_id(
        app,
        "open_data",
        "Buka Folder Data Lokal",
        true,
        None::<&str>,
    )?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item =
        MenuItem::with_id(app, "quit", "Keluar & Matikan NEUROUTE", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[&open_item, &copy_item, &folder_item, &sep, &quit_item],
    )?;

    let mut tray_builder = TrayIconBuilder::with_id("neuroute-tray")
        .menu(&menu)
        .tooltip("NEUROUTE — AI Model Router & Gateway (Aktif)")
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main_window(app),
            "copy_url" => {
                let state = app.state::<ManagedEngineState>();
                let base = state
                    .gateway_url
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clone();
                copy_text_to_clipboard(&format!("{base}/v1"));
            }
            "open_data" => {
                let state = app.state::<ManagedEngineState>();
                open_folder_in_os(&state.data_dir);
            }
            "quit" => {
                let app_clone = app.clone();
                tauri::async_runtime::spawn(async move {
                    let state = app_clone.state::<ManagedEngineState>();
                    let maybe_engine = state.handle.lock().await.take();
                    if let Some(engine) = maybe_engine {
                        engine.shutdown().await;
                    }
                    app_clone.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Some(icon) = app.default_window_icon() {
        tray_builder = tray_builder.icon(icon.clone());
    }

    let _ = tray_builder.build(app)?;
    Ok(())
}

/// Entrypoint for NEUROUTE Desktop (`Tauri v2`).
pub fn run() {
    let builder = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(|app| {
            let app_handle = app.handle().clone();
            let data_dir = app_handle.path().app_local_data_dir().map_err(|e| {
                std::io::Error::other(format!("Gagal menemukan folder data OS: {e}"))
            })?;

            app.manage(ManagedEngineState {
                handle: Mutex::new(None),
                gateway_url: std::sync::RwLock::new("http://127.0.0.1:8080".to_owned()),
                data_dir: data_dir.clone(),
            });

            build_system_tray(&app_handle)?;

            let boot_handle = app_handle.clone();
            tauri::async_runtime::spawn(async move {
                append_boot_log(
                    &data_dir,
                    "INFO",
                    &format!("Starting NEUROUTE Desktop v{}", env!("CARGO_PKG_VERSION")),
                );
                let dashboard_dir = match resolve_dashboard_dist_dir(&boot_handle) {
                    Ok(dir) => dir,
                    Err(msg) => {
                        append_boot_log(&data_dir, "ERROR", &msg);
                        send_splash_error(&boot_handle, &msg);
                        return;
                    }
                };

                let progress_app = boot_handle.clone();
                let progress_log_dir = data_dir.clone();
                match start_desktop_engine(
                    boot_handle.clone(),
                    data_dir.clone(),
                    dashboard_dir,
                    move |pct, status, hint| {
                        append_boot_log(
                            &progress_log_dir,
                            "INFO",
                            &format!("Boot {pct}%: {status}"),
                        );
                        send_splash_progress(&progress_app, pct, status, hint);
                    },
                )
                .await
                {
                    Ok(engine) => {
                        let url = engine.gateway_url.clone();
                        append_boot_log(
                            &data_dir,
                            "INFO",
                            &format!("Desktop engine ready at {url}"),
                        );
                        let state = boot_handle.state::<ManagedEngineState>();
                        {
                            let mut url_guard = state
                                .gateway_url
                                .write()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            *url_guard = url.clone();
                        }
                        *state.handle.lock().await = Some(Arc::new(engine));

                        if let Some(win) = boot_handle.get_webview_window("main") {
                            if let Ok(parsed) = url::Url::parse(&url) {
                                let _ = win.navigate(parsed);
                            }
                        }
                    }
                    Err(err_msg) => {
                        append_boot_log(&data_dir, "ERROR", &err_msg);
                        send_splash_error(&boot_handle, &err_msg);
                    }
                }
            });

            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle().clone();
                let should_minimize = {
                    let state = app.state::<ManagedEngineState>();
                    let guard = state.handle.try_lock();
                    match guard {
                        Ok(opt) => opt.as_ref().is_none_or(|eng| {
                            eng.config
                                .read()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .minimize_to_tray
                        }),
                        Err(_) => true,
                    }
                };

                if should_minimize {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    api.prevent_close();
                    tauri::async_runtime::spawn(async move {
                        let state = app.state::<ManagedEngineState>();
                        let maybe_engine = state.handle.lock().await.take();
                        if let Some(engine) = maybe_engine {
                            engine.shutdown().await;
                        }
                        app.exit(0);
                    });
                }
            }
        });

    if let Err(err) = builder.run(tauri::generate_context!()) {
        eprintln!("NEUROUTE Desktop failed to start: {err}");
    }
}
