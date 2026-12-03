//! System tray: tunnels keep running with the window closed, and can be
//! toggled from the tray menu.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager, Wry};

use crate::tunnel::Tunnels;

const TRAY_ID: &str = "main";

/// Whether the tray icon exists; without it the window must never hide.
#[derive(Default)]
pub struct TrayState(AtomicBool);

impl TrayState {
    pub fn available(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrayProfile {
    id: String,
    name: String,
    state: String,
}

fn is_running(state: &str) -> bool {
    matches!(state, "connected" | "connecting" | "reconnecting")
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// Quit right away when nothing runs; otherwise let the window ask first.
pub fn request_quit(app: &AppHandle) {
    if app.state::<Tunnels>().running_count() == 0 {
        app.exit(0);
    } else {
        show_main(app);
        let _ = app.emit("quit-requested", ());
    }
}

fn build_menu(app: &AppHandle, profiles: &[TrayProfile]) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::with_id(app, "show", "Show SSH Forwarder", true, None::<&str>)?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    if profiles.is_empty() {
        menu.append(&MenuItem::with_id(app, "none", "No profiles yet", false, None::<&str>)?)?;
    }
    for p in profiles {
        let label = match p.state.as_str() {
            "connecting" | "reconnecting" => format!("{} (connecting…)", p.name),
            "failed" => format!("{} (failed)", p.name),
            _ => p.name.clone(),
        };
        let item = CheckMenuItem::with_id(app, format!("p:{}", p.id), label, true, is_running(&p.state), None::<&str>)?;
        menu.append(&item)?;
    }
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    let any = profiles.iter().any(|p| is_running(&p.state));
    menu.append(&MenuItem::with_id(app, "disconnect-all", "Disconnect all", any, None::<&str>)?)?;
    menu.append(&MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?)?;
    Ok(menu)
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_menu(app, &[])?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("SSH Forwarder")
        .show_menu_on_left_click(true)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "show" => show_main(app),
            "disconnect-all" => app.state::<Tunnels>().stop_all(),
            "quit" => request_quit(app),
            id => {
                if let Some(profile) = id.strip_prefix("p:") {
                    // Profiles live in the UI, which starts or stops the tunnel.
                    let _ = app.emit("tray-toggle", profile);
                }
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    app.state::<TrayState>().0.store(true, Ordering::Relaxed);
    Ok(())
}

/// Rebuild the tray menu from the UI's profile list and tunnel states.
#[tauri::command]
pub fn tray_update(app: AppHandle, profiles: Vec<TrayProfile>) -> Result<(), String> {
    let Some(tray) = app.tray_by_id(TRAY_ID) else { return Ok(()) };
    let menu = build_menu(&app, &profiles).map_err(|e| e.to_string())?;
    tray.set_menu(Some(menu)).map_err(|e| e.to_string())?;
    let n = profiles.iter().filter(|p| is_running(&p.state)).count();
    let tip = if n == 0 { "SSH Forwarder".to_string() } else { format!("SSH Forwarder — {n} tunnel(s) running") };
    let _ = tray.set_tooltip(Some(tip));
    Ok(())
}
