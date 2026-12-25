//! 4Eve Library for desktop computers (AR-05, Tauri 2).
//!
//! A launcher window opens libraries kept in real folders: a curator workspace, a copy restored
//! or checked before, or a copy on removable media checked first against a trusted reference
//! obtained separately. Each library opens in its own window, served by the `4eve` node shipped
//! with the app on a loopback port, with the same web interface as every other 4Eve node.
//! Library windows show pages from that node only and get no access to the app; their own links
//! elsewhere open in the system browser. Nothing is uploaded; libraries stay where they are.
//! A person may also choose to help preserve collections (volunteer mode, [olunteer]).

mod library;
mod node;
mod volunteer;

use library::{Check, Inspection, Kind, Recent, Settings};
use node::{Node, Tools};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager, RunEvent, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use volunteer::{Copy, Limits, Synced, Volunteer};

/// The shared interface strings (English canonical, Romanian), the launcher's among them.
const EN: &str = include_str!("../../../../packages/i18n/messages/en.json");
const RO: &str = include_str!("../../../../packages/i18n/messages/ro.json");

/// Running nodes by the label of the window that shows them.
#[derive(Default)]
struct Nodes {
    running: Mutex<HashMap<String, Node>>,
    next: AtomicU32,
}

/// Set while a volunteer update, check or change runs (manual or automatic): one at a time.
#[derive(Default)]
struct Updating(Arc<AtomicBool>);

/// Clears [Updating] when the work ends, also when it fails.
struct Busy(Arc<AtomicBool>);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

fn begin(app: &AppHandle) -> Result<Busy, String> {
    let flag = app.state::<Updating>().0.clone();
    if flag.swap(true, Ordering::SeqCst) {
        return Err("desktop.volunteer.busy".into());
    }
    Ok(Busy(flag))
}

/// Commands are for the launcher only (the capability grants them to it alone; this is a second check).
fn launcher(window: &tauri::Window) -> Result<(), String> {
    if window.label() == "main" { Ok(()) } else { Err("not available in this window".into()) }
}

/// `FOUR_EVE_DESKTOP_CONFIG` (a portable setup on removable media, or tests), else the
/// platform's configuration folder for this app.
fn config_dir(app: &AppHandle) -> Result<PathBuf, String> {
    match std::env::var_os("FOUR_EVE_DESKTOP_CONFIG") {
        Some(dir) => Ok(PathBuf::from(dir)),
        None => app.path().app_config_dir().map_err(|e| e.to_string()),
    }
}

fn tools(app: &AppHandle) -> Result<Tools, String> {
    Tools::locate(app.path().resource_dir().ok().as_deref())
}

#[tauri::command]
fn messages(window: tauri::Window, language: String) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    launcher(&window)?;
    let all: serde_json::Map<String, serde_json::Value> = serde_json::from_str(if language == "ro" { RO } else { EN }).map_err(|e| e.to_string())?;
    Ok(all.into_iter().filter(|(k, _)| k.starts_with("desktop.") || k == "app.name" || k == "app.tagline").collect())
}

#[tauri::command]
fn settings(window: tauri::Window, app: AppHandle) -> Result<Settings, String> {
    launcher(&window)?;
    Ok(library::load_settings(&config_dir(&app)?))
}

#[tauri::command]
fn set_language(window: tauri::Window, app: AppHandle, language: String) -> Result<(), String> {
    launcher(&window)?;
    if !["en", "ro"].contains(&language.as_str()) {
        return Err(format!("unsupported language {language}"));
    }
    library::save_settings(&config_dir(&app)?, &Settings { language })
}

#[tauri::command]
fn recent(window: tauri::Window, app: AppHandle) -> Result<Vec<Recent>, String> {
    launcher(&window)?;
    Ok(library::load_recent(&config_dir(&app)?))
}

#[tauri::command]
fn forget(window: tauri::Window, app: AppHandle, path: String) -> Result<(), String> {
    launcher(&window)?;
    library::forget(&config_dir(&app)?, &path)
}

#[tauri::command]
async fn pick_folder(window: tauri::Window, app: AppHandle) -> Result<Option<String>, String> {
    launcher(&window)?;
    Ok(app.dialog().file().set_parent(&window).blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.display().to_string()))
}

#[tauri::command]
async fn pick_trust(window: tauri::Window, app: AppHandle) -> Result<Option<String>, String> {
    launcher(&window)?;
    Ok(app
        .dialog()
        .file()
        .set_parent(&window)
        .add_filter("trust.json", &["json"])
        .blocking_pick_file()
        .and_then(|p| p.into_path().ok())
        .map(|p| p.display().to_string()))
}

#[tauri::command]
fn inspect(window: tauri::Window, path: String) -> Result<Inspection, String> {
    launcher(&window)?;
    Ok(library::inspect(Path::new(&path)))
}

#[tauri::command]
async fn check_copy(window: tauri::Window, app: AppHandle, path: String, trust: String) -> Result<Check, String> {
    launcher(&window)?;
    let tools = tools(&app)?;
    tauri::async_runtime::spawn_blocking(move || library::check_copy(&tools, Path::new(&path), Path::new(&trust))).await.map_err(|e| e.to_string())?
}

/// Start the library's node and show it in a window of its own; returns the window label.
#[tauri::command]
async fn open_library(window: tauri::Window, app: AppHandle, path: String, trust: Option<String>) -> Result<String, String> {
    launcher(&window)?;
    let mut found = library::inspect(Path::new(&path));
    if found.kind == Kind::Unknown {
        return Err("desktop.error.notLibrary".into());
    }
    let trust = trust.filter(|t| !t.trim().is_empty());
    if found.kind == Kind::Bundle && !found.local_trust && trust.is_none() {
        return Err("desktop.error.needTrust".into());
    }
    let dir = config_dir(&app)?;
    if volunteer::load(&dir).is_some_and(|v| v.folder == found.path) {
        found.kind = Kind::Volunteer;
    }
    let previous = library::load_recent(&dir).into_iter().find(|r| r.path == found.path);
    let port = node::free_port(previous.as_ref().and_then(|r| r.port))?;
    let tools = tools(&app)?;
    let (root, trust_path) = (PathBuf::from(&path), trust.clone().map(PathBuf::from));
    let node = tauri::async_runtime::spawn_blocking(move || Node::start(&tools, &root, trust_path.as_deref(), port)).await.map_err(|e| e.to_string())??;
    let language = library::load_settings(&dir).language;
    let url: tauri::Url = format!("{}/{language}/", node.url).parse().map_err(|e| format!("{e}"))?;
    let state = app.state::<Nodes>();
    let label = format!("library-{}", state.next.fetch_add(1, Ordering::Relaxed) + 1);
    let opener = app.clone();
    let shown = WebviewWindowBuilder::new(&app, &label, WebviewUrl::External(url))
        .title(format!("{} \u{b7} 4Eve Library", found.title))
        .inner_size(1200.0, 860.0)
        .min_inner_size(360.0, 480.0)
        .on_navigation(move |to| {
            let own = to.scheme() == "http" && to.host_str() == Some("127.0.0.1") && to.port() == Some(port);
            if !own && matches!(to.scheme(), "http" | "https" | "mailto") {
                let _ = opener.opener().open_url(to.as_str(), None::<&str>);
            }
            own
        })
        .build()
        .map_err(|e| e.to_string())?;
    let (closing, handle) = (label.clone(), app.clone());
    shown.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event {
            if let Some(nodes) = handle.try_state::<Nodes>() {
                if let Ok(mut running) = nodes.running.lock() {
                    running.remove(&closing);
                }
            }
        }
    });
    state.running.lock().map_err(|e| e.to_string())?.insert(label.clone(), node);
    library::remember(&dir, Recent { path: found.path, title: found.title, kind: found.kind, trust, port: Some(port), opened: 0 })?;
    Ok(label)
}

/// The volunteer's choices and folder, or the error saying how to start.
fn helping(app: &AppHandle) -> Result<Volunteer, String> {
    volunteer::load(&config_dir(app)?).ok_or_else(|| "desktop.volunteer.error.notHelping".into())
}

/// Run CLI work for the volunteer folder off the main thread, one piece of work at a time.
async fn volunteer_work<T: Send + 'static>(app: &AppHandle, work: impl FnOnce(&Tools, &Volunteer) -> Result<T, String> + Send + 'static) -> Result<T, String> {
    let (v, tools) = (helping(app)?, tools(app)?);
    let busy = begin(app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _busy = busy;
        work(&tools, &v)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn volunteer_state(window: tauri::Window, app: AppHandle) -> Result<Option<Volunteer>, String> {
    launcher(&window)?;
    Ok(volunteer::load(&config_dir(&app)?))
}

/// Start helping with copies kept in `folder` (new and empty, or prepared before).
#[tauri::command]
async fn volunteer_start(window: tauri::Window, app: AppHandle, folder: String) -> Result<Volunteer, String> {
    launcher(&window)?;
    let tools = tools(&app)?;
    let path = PathBuf::from(folder.trim());
    let prepared = tauri::async_runtime::spawn_blocking(move || volunteer::prepare(&tools, &path)).await.map_err(|e| e.to_string())??;
    let folder = prepared.display().to_string();
    volunteer::change(&config_dir(&app)?, |v| {
        *v = Some(Volunteer { folder, limits: Limits::default(), last_auto: None, last_auto_result: Vec::new(), last_auto_error: None });
    })?
    .ok_or_else(|| "desktop.volunteer.error.notHelping".into())
}

#[tauri::command]
fn volunteer_limits(window: tauri::Window, app: AppHandle, limits: Limits) -> Result<Volunteer, String> {
    launcher(&window)?;
    limits.validate()?;
    volunteer::change(&config_dir(&app)?, |v| {
        if let Some(v) = v {
            v.limits = limits;
        }
    })?
    .ok_or_else(|| "desktop.volunteer.error.notHelping".into())
}

/// Stop helping: automatic updates end; the folder and its copies stay where they are.
#[tauri::command]
fn volunteer_stop(window: tauri::Window, app: AppHandle) -> Result<(), String> {
    launcher(&window)?;
    volunteer::change(&config_dir(&app)?, |v| *v = None).map(|_| ())
}

#[tauri::command]
async fn volunteer_copies(window: tauri::Window, app: AppHandle) -> Result<Vec<Copy>, String> {
    launcher(&window)?;
    let (v, tools) = (helping(&app)?, tools(&app)?);
    tauri::async_runtime::spawn_blocking(move || volunteer::copies(&tools, Path::new(&v.folder))).await.map_err(|e| e.to_string())?
}

#[tauri::command]
async fn volunteer_add(window: tauri::Window, app: AppHandle, trust: String, source: String, quota_bytes: Option<u64>) -> Result<Synced, String> {
    launcher(&window)?;
    volunteer_work(&app, move |tools, v| volunteer::add(tools, Path::new(&v.folder), &trust, &source, quota_bytes, v.limits.run_bytes)).await
}

/// Update one collection, or all of them, within the volunteer's data limit.
#[tauri::command]
async fn volunteer_update(window: tauri::Window, app: AppHandle, name: Option<String>) -> Result<Vec<Synced>, String> {
    launcher(&window)?;
    volunteer_work(&app, move |tools, v| volunteer::update(tools, Path::new(&v.folder), name.as_deref(), v.limits.run_bytes)).await
}

#[tauri::command]
async fn volunteer_check(window: tauri::Window, app: AppHandle, name: String) -> Result<Check, String> {
    launcher(&window)?;
    volunteer_work(&app, move |tools, v| volunteer::check(tools, Path::new(&v.folder), &name)).await
}

#[tauri::command]
async fn volunteer_pause(window: tauri::Window, app: AppHandle, name: String, paused: bool) -> Result<(), String> {
    launcher(&window)?;
    volunteer_work(&app, move |tools, v| volunteer::set_paused(tools, Path::new(&v.folder), &name, paused)).await
}

/// Stop preserving one collection: its copy is deleted unless `keep`.
#[tauri::command]
async fn volunteer_remove(window: tauri::Window, app: AppHandle, name: String, keep: bool) -> Result<(), String> {
    launcher(&window)?;
    volunteer_work(&app, move |tools, v| volunteer::remove(tools, Path::new(&v.folder), &name, keep)).await
}

/// Automatic volunteer updates, while the app runs: checked every minute (or every
/// `FOUR_EVE_DESKTOP_TICK` seconds, for tests), run when due and outside quiet hours, never
/// alongside another volunteer update; the launcher is told when one ends.
fn keep_current(app: AppHandle) {
    let tick = std::env::var("FOUR_EVE_DESKTOP_TICK").ok().and_then(|s| s.parse().ok()).filter(|s| *s > 0).unwrap_or(60);
    loop {
        std::thread::sleep(Duration::from_secs(tick));
        let (Ok(dir), Ok(tools)) = (config_dir(&app), tools(&app)) else { continue };
        let Some(v) = volunteer::load(&dir) else { continue };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let hour = u8::try_from(jiff::Zoned::now().hour()).unwrap_or(0);
        if !volunteer::due(&v, now, hour) {
            continue;
        }
        let Ok(busy) = begin(&app) else { continue };
        let ran = volunteer::auto_update(&tools, &dir, now, hour);
        drop(busy);
        if !matches!(ran, Ok(false)) {
            let _ = app.emit_to("main", "volunteer-updated", ());
        }
    }
}

pub fn run() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(Nodes::default())
        .manage(Updating::default())
        .setup(|app| {
            let handle = app.handle().clone();
            std::thread::spawn(move || keep_current(handle));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            messages,
            settings,
            set_language,
            recent,
            forget,
            pick_folder,
            pick_trust,
            inspect,
            check_copy,
            open_library,
            volunteer_state,
            volunteer_start,
            volunteer_limits,
            volunteer_stop,
            volunteer_copies,
            volunteer_add,
            volunteer_update,
            volunteer_check,
            volunteer_pause,
            volunteer_remove
        ])
        .build(tauri::generate_context!())
        .expect("4Eve Library could not start");
    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            // Every node stops with the app.
            if let Some(nodes) = handle.try_state::<Nodes>() {
                if let Ok(mut running) = nodes.running.lock() {
                    running.clear();
                }
            }
        }
    });
}
