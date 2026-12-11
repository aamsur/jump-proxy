// Release builds on Windows: no console window behind the GUI.
#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod askpass;
mod model;
mod sshcmd;
mod sshbin;
mod sshconfig;
mod tray;
mod tunnel;

use std::path::PathBuf;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};

use model::{Profile, Store};
use tunnel::{Status, Tunnels};

type CmdResult<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn err_chain(e: anyhow::Error) -> String {
    format!("{e:#}")
}

// ---------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------

fn profiles_path(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(app.path().app_config_dir().map_err(err)?.join("profiles.json"))
}

/// Config folder of the app before it was renamed to JumpProxy.
const LEGACY_CONFIG_DIR: &str = "app.ssh-forwarder.client";

/// First start after the rename: bring the old profiles along (copied, so
/// the old file stays as a backup).
fn migrate_legacy_config(app: &AppHandle) {
    let Ok(new_file) = profiles_path(app) else { return };
    if new_file.exists() {
        return;
    }
    let Some(old_file) = new_file.parent().and_then(|d| d.parent()).map(|p| p.join(LEGACY_CONFIG_DIR).join("profiles.json")) else {
        return;
    };
    if !old_file.exists() {
        return;
    }
    if let Some(dir) = new_file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match std::fs::copy(&old_file, &new_file) {
        Ok(_) => eprintln!("jump-proxy: imported profiles from {}", old_file.display()),
        Err(e) => eprintln!("jump-proxy: cannot import {}: {e}", old_file.display()),
    }
}

#[tauri::command]
fn profiles_load(app: AppHandle) -> CmdResult<Vec<Profile>> {
    let path = profiles_path(&app)?;
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let store: Store = serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
            Ok(store.profiles)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

#[tauri::command]
fn profiles_save(app: AppHandle, profiles: Vec<Profile>) -> CmdResult<()> {
    let path = profiles_path(&app)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    let text = serde_json::to_string_pretty(&Store { version: 1, profiles }).map_err(err)?;
    // Write-then-rename so a crash never leaves a half-written file.
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).map_err(err)?;
    std::fs::rename(&tmp, &path).map_err(err)?;
    Ok(())
}

#[tauri::command]
fn profiles_path_get(app: AppHandle) -> CmdResult<String> {
    Ok(profiles_path(&app)?.to_string_lossy().into_owned())
}

#[tauri::command]
fn command_preview(profile: Profile) -> CmdResult<String> {
    sshcmd::preview(&profile).map_err(err_chain)
}

#[tauri::command]
fn parse_ssh_command(command: String) -> CmdResult<Profile> {
    sshcmd::parse_command(&command).map_err(err_chain)
}

#[tauri::command]
fn ssh_hosts() -> Vec<sshconfig::HostAlias> {
    sshconfig::host_aliases()
}

/// Native file chooser for the identity file; `~/` stands for the home folder.
#[tauri::command]
async fn pick_identity_file(app: AppHandle) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Choose identity file")
        .set_directory(sshconfig::expand_home("~/.ssh"))
        .pick_file(move |f| {
            let _ = tx.send(f);
        });
    let path = rx.await.ok().flatten()?.into_path().ok()?;
    Some(sshconfig::tilde_path(&path))
}

/// Whether something already listens on a local address/port.
#[tauri::command]
fn port_in_use(address: String, port: u16) -> bool {
    let addr = match address.trim() {
        "" | "localhost" => "127.0.0.1",
        "*" => "0.0.0.0",
        a => a.trim_matches(['[', ']']),
    };
    std::net::TcpListener::bind((addr, port)).is_err()
}

// ---------------------------------------------------------------------------
// Settings (which ssh program)
// ---------------------------------------------------------------------------

fn settings_path(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(app.path().app_config_dir().map_err(err)?.join("settings.json"))
}

fn read_settings(app: &AppHandle) -> sshbin::Settings {
    settings_path(app)
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Settings plus what they mean on this computer, for the Settings dialog.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SshReport {
    settings: sshbin::Settings,
    resolved: sshbin::Resolved,
    /// `ssh -V` of the resolved program.
    version: String,
    candidates: Vec<sshbin::Candidate>,
}

async fn ssh_report(settings: sshbin::Settings) -> SshReport {
    let resolved = sshbin::resolve(&settings);
    let version = if resolved.path.is_empty() { String::new() } else { sshbin::version(std::path::Path::new(&resolved.path)).await };
    SshReport { settings, resolved, version, candidates: sshbin::candidates() }
}

#[tauri::command]
async fn settings_get(app: AppHandle) -> SshReport {
    ssh_report(read_settings(&app)).await
}

/// What `settings` would select, without saving them.
#[tauri::command]
async fn settings_check(settings: sshbin::Settings) -> SshReport {
    ssh_report(settings).await
}

/// Save and apply; tunnels started from now on use the new program.
#[tauri::command]
async fn settings_save(app: AppHandle, settings: sshbin::Settings) -> CmdResult<SshReport> {
    let path = settings_path(&app)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    std::fs::write(&path, serde_json::to_string_pretty(&settings).map_err(err)?).map_err(err)?;
    let report = ssh_report(settings).await;
    app.state::<sshbin::SshProgram>().set(report.resolved.clone());
    Ok(report)
}

/// Native file chooser for a custom ssh program.
#[tauri::command]
async fn pick_program(app: AppHandle) -> Option<String> {
    use tauri_plugin_dialog::DialogExt;
    let (tx, rx) = tokio::sync::oneshot::channel();
    let mut dlg = app.dialog().file().set_title("Choose the ssh program");
    if cfg!(windows) {
        dlg = dlg.add_filter("Programs", &["exe"]);
    }
    dlg.pick_file(move |f| {
        let _ = tx.send(f);
    });
    let path = rx.await.ok().flatten()?.into_path().ok()?;
    Some(path.to_string_lossy().into_owned())
}

// ---------------------------------------------------------------------------
// Tunnels
// ---------------------------------------------------------------------------

#[tauri::command]
fn tunnel_start(app: AppHandle, tunnels: State<'_, Tunnels>, profile: Profile) -> CmdResult<()> {
    tunnels.start(&app, profile).map_err(err_chain)
}

#[tauri::command]
fn tunnel_stop(tunnels: State<'_, Tunnels>, id: String) -> bool {
    tunnels.stop(&id)
}

#[tauri::command]
fn tunnel_stop_all(tunnels: State<'_, Tunnels>) {
    tunnels.stop_all();
}

#[tauri::command]
fn tunnel_states(tunnels: State<'_, Tunnels>) -> Vec<Status> {
    tunnels.snapshot()
}

#[tauri::command]
fn askpass_answer(prompts: State<'_, askpass::Prompts>, id: u64, answer: Option<String>) {
    prompts.answer(id, answer);
}

// ---------------------------------------------------------------------------
// App
// ---------------------------------------------------------------------------

/// Version shown in Help > About. Release builds get the git tag through
/// `JUMP_PROXY_VERSION` (set by .github/workflows/release.yml); local
/// builds fall back to the version in Cargo.toml.
const APP_VERSION: &str = match option_env!("JUMP_PROXY_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppInfo {
    name: String,
    version: String,
    ssh_version: String,
    ssh_path: String,
    config_path: String,
}

#[tauri::command]
async fn app_info(app: AppHandle) -> CmdResult<AppInfo> {
    let ssh = app.state::<sshbin::SshProgram>().get();
    let ssh_version = match ssh.path.as_str() {
        "" => ssh.error.clone(),
        p => sshbin::version(std::path::Path::new(p)).await,
    };
    Ok(AppInfo {
        name: app.package_info().name.clone(),
        version: APP_VERSION.to_string(),
        ssh_version,
        ssh_path: ssh.path,
        config_path: profiles_path(&app)?.to_string_lossy().into_owned(),
    })
}

/// Development aid: UI self-test scripts print their results through this.
#[tauri::command]
fn selftest_report(text: String) {
    if cfg!(debug_assertions) {
        println!("SELFTEST: {text}");
    }
}

/// Stop every tunnel and leave.
#[tauri::command]
async fn quit(app: AppHandle) {
    app.state::<Tunnels>().stop_all();
    // Give the supervisors a moment to kill their ssh processes.
    for _ in 0..20 {
        if app.state::<Tunnels>().running_count() == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    app.exit(0);
}

fn main() {
    // Started by ssh as its askpass helper: answer the prompt and exit.
    if let Ok(sock) = std::env::var(askpass::SOCK_ENV) {
        std::process::exit(askpass::client_main(&sock));
    }

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Tunnels::default())
        .manage(sshbin::SshProgram::default())
        .manage(tray::TrayState::default())
        .setup(|app| {
            migrate_legacy_config(app.handle());
            let ssh = sshbin::resolve(&read_settings(app.handle()));
            if !ssh.error.is_empty() {
                eprintln!("jump-proxy: {}", ssh.error);
            }
            app.state::<sshbin::SshProgram>().set(ssh);
            if let Err(e) = tray::create(app.handle()) {
                eprintln!("jump-proxy: no tray icon: {e}");
            }
            app.manage(askpass::Prompts::default());
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = askpass::serve(handle.clone()).await {
                    tunnel::log(&handle, "error", "", format!("Password prompts unavailable: {e}"));
                }
            });
            // Development aid: JUMP_PROXY_SELFTEST=<file.js> runs a UI test
            // script inside the real webview (debug builds only).
            #[cfg(debug_assertions)]
            if let Ok(script) = std::env::var("JUMP_PROXY_SELFTEST") {
                let js = std::fs::read_to_string(&script)?;
                let win = app.get_webview_window("main").ok_or("no main window")?;
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
                    let _ = win.eval(&js);
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing the window with tunnels up: keep them running in the
            // tray, or (no tray) let the UI ask before quitting.
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                if app.state::<Tunnels>().running_count() > 0 {
                    api.prevent_close();
                    if app.state::<tray::TrayState>().available() {
                        let _ = window.hide();
                        let _ = window.emit("hidden-to-tray", ());
                    } else {
                        let _ = window.emit("quit-requested", ());
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            profiles_load,
            profiles_save,
            profiles_path_get,
            command_preview,
            parse_ssh_command,
            ssh_hosts,
            pick_identity_file,
            port_in_use,
            tunnel_start,
            tunnel_stop,
            tunnel_stop_all,
            tunnel_states,
            askpass_answer,
            settings_get,
            settings_check,
            settings_save,
            pick_program,
            app_info,
            selftest_report,
            tray::tray_update,
            quit,
        ])
        .build(tauri::generate_context!())
        .expect("error while building JumpProxy");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            handle.state::<Tunnels>().stop_all();
            askpass::cleanup(handle);
        }
    });
}
