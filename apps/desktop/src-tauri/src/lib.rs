pub mod config;
pub mod desktop_agent;
pub mod desktop_api;
pub mod desktop_chats;
pub mod postgres;
pub mod runtime;

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use neuroute_observability::redaction::redact_sensitive_text;
use serde::Serialize;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WindowEvent};
use tokio::sync::Mutex;

use crate::runtime::{start_desktop_engine, DesktopEngineHandle};

const BOOT_LOG_FILE_NAME: &str = "desktop-boot.log";

/// Live startup snapshot shared between the Rust boot task and `splash/index.html` via Tauri IPC.
/// Guarantees zero race conditions when errors or fast completions happen before WebView2 finishes
/// evaluating the splash page script.
#[derive(Debug, Clone, Serialize)]
pub struct BootState {
    pub phase: String,
    pub pct: u8,
    pub status: String,
    pub hint: String,
    pub error: Option<String>,
    pub gateway_url: Option<String>,
    pub log_path: String,
}

impl BootState {
    fn initial(data_dir: &Path) -> Self {
        Self {
            phase: "booting".to_owned(),
            pct: 10,
            status: "Menyiapkan mesin NEUROUTE Desktop...".to_owned(),
            hint: "Pada pembukaan pertama kali, NEUROUTE menyiapkan mesin database lokal otomatis (~35 MB, sekali saja).".to_owned(),
            error: None,
            gateway_url: None,
            log_path: data_dir.join(BOOT_LOG_FILE_NAME).display().to_string(),
        }
    }
}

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
        .open(data_dir.join(BOOT_LOG_FILE_NAME))
    {
        let _ = file.write_all(line.as_bytes());
    }
}

struct ManagedEngineState {
    handle: Mutex<Option<Arc<DesktopEngineHandle>>>,
    gateway_url: std::sync::RwLock<String>,
    boot_state: std::sync::RwLock<BootState>,
    boot_in_progress: AtomicBool,
    data_dir: PathBuf,
}

#[tauri::command]
fn get_boot_state(state: tauri::State<'_, ManagedEngineState>) -> BootState {
    state
        .boot_state
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

#[tauri::command]
fn retry_boot(app: AppHandle) -> bool {
    let state = app.state::<ManagedEngineState>();
    let can_retry = {
        let current = state
            .boot_state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        current.phase == "error"
    };
    if !can_retry {
        return false;
    }
    spawn_boot_sequence(app)
}

#[tauri::command]
fn open_boot_folder(state: tauri::State<'_, ManagedEngineState>) {
    open_folder_in_os(&state.data_dir);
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

fn record_and_push_progress(app: &AppHandle, pct: u8, status: &str, hint: &str) {
    let state = app.state::<ManagedEngineState>();
    append_boot_log(&state.data_dir, "INFO", &format!("Boot {pct}%: {status}"));
    {
        let mut guard = state
            .boot_state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.phase = "booting".to_owned();
        guard.pct = pct;
        guard.status = status.to_owned();
        guard.hint = hint.to_owned();
        guard.error = None;
    }
    if let Some(win) = app.get_webview_window("main") {
        let status_json = serde_json::to_string(status).unwrap_or_else(|_| "\"...\"".to_owned());
        let hint_json = serde_json::to_string(hint).unwrap_or_else(|_| "\"\"".to_owned());
        let js = format!(
            "if (window.__neurouteBootUpdate) window.__neurouteBootUpdate({pct}, {status_json}, {hint_json});"
        );
        let _ = win.eval(&js);
    }
}

fn record_and_push_error(app: &AppHandle, message: &str) {
    let sanitized = redact_sensitive_text(message);
    let state = app.state::<ManagedEngineState>();
    append_boot_log(&state.data_dir, "ERROR", &sanitized);
    {
        let mut guard = state
            .boot_state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.phase = "error".to_owned();
        guard.status = "Gagal memulai mesin lokal NEUROUTE".to_owned();
        guard.error = Some(sanitized.clone());
    }
    if let Some(win) = app.get_webview_window("main") {
        let msg_json = serde_json::to_string(&sanitized).unwrap_or_else(|_| "\"Error\"".to_owned());
        let js = format!("if (window.__neurouteBootError) window.__neurouteBootError({msg_json});");
        let _ = win.eval(&js);
    }
}

fn spawn_boot_sequence(app_handle: AppHandle) -> bool {
    let state = app_handle.state::<ManagedEngineState>();
    if state
        .boot_in_progress
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return false;
    }
    let data_dir = state.data_dir.clone();
    {
        let mut guard = state
            .boot_state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = BootState::initial(&data_dir);
    }

    tauri::async_runtime::spawn(async move {
        append_boot_log(
            &data_dir,
            "INFO",
            &format!("Starting NEUROUTE Desktop v{}", env!("CARGO_PKG_VERSION")),
        );

        let dashboard_dir = match resolve_dashboard_dist_dir(&app_handle) {
            Ok(dir) => dir,
            Err(msg) => {
                record_and_push_error(&app_handle, &msg);
                app_handle
                    .state::<ManagedEngineState>()
                    .boot_in_progress
                    .store(false, Ordering::SeqCst);
                return;
            }
        };

        let progress_app = app_handle.clone();
        match start_desktop_engine(
            app_handle.clone(),
            data_dir.clone(),
            dashboard_dir,
            move |pct, status, hint| {
                record_and_push_progress(&progress_app, pct, status, hint);
            },
        )
        .await
        {
            Ok(engine) => {
                let url = engine.gateway_url.clone();
                append_boot_log(&data_dir, "INFO", &format!("Desktop engine ready at {url}"));
                let state = app_handle.state::<ManagedEngineState>();
                {
                    let mut url_guard = state
                        .gateway_url
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    *url_guard = url.clone();
                }
                {
                    let mut boot_guard = state
                        .boot_state
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    boot_guard.phase = "ready".to_owned();
                    boot_guard.pct = 100;
                    boot_guard.status = "NEUROUTE siap digunakan!".to_owned();
                    boot_guard.error = None;
                    boot_guard.gateway_url = Some(url.clone());
                }
                *state.handle.lock().await = Some(Arc::new(engine));
                state.boot_in_progress.store(false, Ordering::SeqCst);

                if let Some(win) = app_handle.get_webview_window("main") {
                    if let Ok(parsed) = url::Url::parse(&url) {
                        let _ = win.navigate(parsed);
                    }
                }
            }
            Err(err_msg) => {
                record_and_push_error(&app_handle, &err_msg);
                app_handle
                    .state::<ManagedEngineState>()
                    .boot_in_progress
                    .store(false, Ordering::SeqCst);
            }
        }
    });

    true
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
        .invoke_handler(tauri::generate_handler![
            get_boot_state,
            retry_boot,
            open_boot_folder
        ])
        .setup(|app| {
            let app_handle = app.handle().clone();
            let data_dir = app_handle.path().app_local_data_dir().map_err(|e| {
                std::io::Error::other(format!("Gagal menemukan folder data OS: {e}"))
            })?;

            let initial_boot = BootState::initial(&data_dir);
            app.manage(ManagedEngineState {
                handle: Mutex::new(None),
                gateway_url: std::sync::RwLock::new("http://127.0.0.1:8080".to_owned()),
                boot_state: std::sync::RwLock::new(initial_boot),
                boot_in_progress: AtomicBool::new(false),
                data_dir,
            });

            build_system_tray(&app_handle)?;
            let _ = spawn_boot_sequence(app_handle);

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

                // If boot failed (engine never started), close cleanly instead of hiding a broken splash window.
                let is_error_phase = app
                    .state::<ManagedEngineState>()
                    .boot_state
                    .read()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .phase
                    == "error";

                if should_minimize && !is_error_phase {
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

    match builder.build(tauri::generate_context!()) {
        Ok(app) => {
            app.run(|app_handle, event| {
                if let tauri::RunEvent::Exit = event {
                    let state = app_handle.state::<ManagedEngineState>();
                    let maybe_engine =
                        tauri::async_runtime::block_on(async { state.handle.lock().await.take() });
                    if let Some(engine) = maybe_engine {
                        tauri::async_runtime::block_on(engine.shutdown());
                    }
                }
            });
        }
        Err(err) => {
            eprintln!("NEUROUTE Desktop failed to start: {err}");
        }
    }
}
