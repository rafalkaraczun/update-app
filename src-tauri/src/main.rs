#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod trayicon;

use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{async_runtime::spawn_blocking, AppHandle, Emitter, Manager, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt as AutostartExt};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_updater::UpdaterExt;
use updatehub_core::config::Config;
use updatehub_core::engine::{AdapterReport, Engine, OpResult, UpgradeKind, UpgradeOpts};
use updatehub_core::history::{CommandRecord, OperationRecord};
use updatehub_core::model::Outdated;
use updatehub_core::projects::ProjectReport;
use updatehub_core::inventory::{Inventory, VersionHint};
use updatehub_core::ledger::{RecordSummary, SoftwareQuery, SoftwareRow, SourceStatus};
use updatehub_core::usage::UnusedReport;
use updatehub_core::scheduler::CycleOutcome;

struct AppState(Arc<Engine>);

const TRAY_ID: &str = "main";

fn err<E: std::fmt::Display>(e: E) -> String {
    format!("{e:#}")
}

// ---------------------------------------------------------------- UI helpers

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn is_pl(cfg: &Config) -> bool {
    cfg.language != "en"
}

fn update_tray(app: &AppHandle, count: usize, cfg: &Config) {
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_icon(Some(trayicon::image(count)));
        let tip = match (is_pl(cfg), count) {
            (true, 0) => "UpdateHub: wszystko aktualne".to_string(),
            (true, n) => format!("UpdateHub: dostępne aktualizacje: {n}"),
            (false, 0) => "UpdateHub: everything is up to date".to_string(),
            (false, n) => format!("UpdateHub: {n} update(s) available"),
        };
        let _ = tray.set_tooltip(Some(tip));
        // macOS menu bar can show the number as text next to the icon.
        #[cfg(target_os = "macos")]
        let _ = tray.set_title(if count > 0 { Some(count.to_string()) } else { None });
    }
}

fn notify(app: &AppHandle, title: &str, body: &str) {
    let _ = app.notification().builder().title(title).body(body).show();
}

fn summarize(names: &[String]) -> String {
    let mut s = names.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > 4 {
        s.push_str(&format!(" +{}", names.len() - 4));
    }
    s
}

/// Shared by the scheduler, the tray "Check now" item and the UI check: updates the
/// tray, tells the UI, and (optionally) shows native notifications.
fn publish(app: &AppHandle, engine: &Engine, out: &CycleOutcome, notifications: bool) {
    let cfg = engine.config();
    update_tray(app, out.actionable, &cfg);
    let _ = app.emit("checked", &out.reports);
    if !(notifications && cfg.schedule.notifications) {
        return;
    }
    let pl = is_pl(&cfg);
    if !out.new_updates.is_empty() {
        let names: Vec<String> = out.new_updates.iter().map(|u| u.name.clone()).collect();
        let (title, body) = if pl {
            (format!("UpdateHub: nowe aktualizacje ({})", names.len()), summarize(&names))
        } else {
            (format!("UpdateHub: new updates ({})", names.len()), summarize(&names))
        };
        notify(app, &title, &body);
    }
    let ok: Vec<String> = out.auto_results.iter().filter(|r| r.status == "success").map(|r| r.package.clone()).collect();
    let bad: Vec<String> = out.auto_results.iter().filter(|r| r.status == "failed").map(|r| r.package.clone()).collect();
    let skipped: Vec<String> = out.auto_results.iter().filter(|r| r.status == "skipped-running").map(|r| r.package.clone()).collect();
    if !ok.is_empty() {
        notify(app, if pl { "UpdateHub: zaktualizowano automatycznie" } else { "UpdateHub: updated automatically" }, &summarize(&ok));
    }
    if !bad.is_empty() {
        notify(app, if pl { "UpdateHub: błąd aktualizacji" } else { "UpdateHub: update failed" }, &summarize(&bad));
    }
    if !skipped.is_empty() {
        let t = if pl { "UpdateHub: pominięto uruchomione aplikacje" } else { "UpdateHub: skipped running apps" };
        notify(app, t, &summarize(&skipped));
    }
}

/// One-line summary shown when a manual upgrade run finishes. `None` for dry runs and empty
/// runs (nothing happened, nothing to announce).
fn completion_message(results: &[OpResult], pl: bool) -> Option<(String, String)> {
    let real: Vec<&OpResult> = results.iter().filter(|r| r.status != "dry-run").collect();
    if real.is_empty() {
        return None;
    }
    let ok = real.iter().filter(|r| matches!(r.status.as_str(), "success" | "unverified")).count();
    let failed: Vec<String> = real.iter().filter(|r| r.status == "failed").map(|r| r.package.clone()).collect();
    let other = real.len() - ok - failed.len();
    let title = match (pl, failed.is_empty()) {
        (true, true) => "UpdateHub: aktualizacje zakończone",
        (true, false) => "UpdateHub: aktualizacje zakończone z błędami",
        (false, true) => "UpdateHub: updates finished",
        (false, false) => "UpdateHub: updates finished with errors",
    };
    let mut body = if pl { format!("Zaktualizowano: {ok}") } else { format!("Updated: {ok}") };
    if !failed.is_empty() {
        body.push_str(&format!("{}{}", if pl { ", błędy: " } else { ", failed: " }, summarize(&failed)));
    }
    if other > 0 {
        body.push_str(&format!("{}{}", if pl { ", pominięto: " } else { ", skipped: " }, other));
    }
    Some((title.to_string(), body))
}

fn run_cycle_and_publish(app: &AppHandle, engine: &Engine, auto: bool, notifications: bool) {
    let out = engine.run_cycle(chrono::Local::now().time(), auto, false);
    publish(app, engine, &out, notifications);
}

fn sync_autostart(app: &AppHandle, want: bool) {
    let mgr = app.autolaunch();
    let have = mgr.is_enabled().unwrap_or(false);
    if want && !have {
        let _ = mgr.enable();
    } else if !want && have {
        let _ = mgr.disable();
    }
}

// ------------------------------------------------------------------ commands

/// UI check: refreshes the tray count and returns the reports. Never upgrades anything.
#[tauri::command]
async fn check_all(app: AppHandle, state: State<'_, AppState>) -> Result<Vec<AdapterReport>, String> {
    let e = state.0.clone();
    let out = spawn_blocking(move || e.run_cycle(chrono::Local::now().time(), false, false))
        .await
        .map_err(err)?;
    update_tray(&app, out.actionable, &state.0.config());
    Ok(out.reports)
}

/// `kind`: "selected" (explicit click) or "safe" (no major / unknown jumps).
#[tauri::command]
async fn upgrade(
    app: AppHandle,
    state: State<'_, AppState>,
    items: Vec<Outdated>,
    kind: String,
    dry_run: bool,
    ignore_running: bool,
) -> Result<Vec<OpResult>, String> {
    let e = state.0.clone();
    let kind = if kind == "safe" { UpgradeKind::Safe } else { UpgradeKind::Selected };
    let cfg = e.config();
    let results = spawn_blocking(move || e.upgrade(&items, kind, UpgradeOpts { dry_run, ignore_running }))
        .await
        .map_err(err)?;
    if !dry_run {
        record_in_background(state.0.clone());
    }
    // Tell the user when the window is not in front (hidden in the tray or another app focused).
    let focused = app.get_webview_window("main").and_then(|w| w.is_focused().ok()).unwrap_or(false);
    if cfg.schedule.notifications && !focused {
        if let Some((title, body)) = completion_message(&results, is_pl(&cfg)) {
            notify(&app, &title, &body);
        }
    }
    Ok(results)
}

/// Read-only scan of the configured project folders. Never modifies a project.
#[tauri::command]
async fn scan_projects(state: State<'_, AppState>) -> Result<Vec<ProjectReport>, String> {
    let e = state.0.clone();
    spawn_blocking(move || e.scan_projects()).await.map_err(err)
}

#[tauri::command]
fn rollbackable_ops(state: State<'_, AppState>, limit: usize) -> Vec<i64> {
    state.0.rollbackable_ops(limit)
}

/// Explicit user action. With `dry_run` it only returns the exact commands.
#[tauri::command]
async fn rollback(state: State<'_, AppState>, op_id: i64, dry_run: bool) -> Result<OpResult, String> {
    let e = state.0.clone();
    spawn_blocking(move || e.rollback(op_id, dry_run)).await.map_err(err)
}

#[derive(serde::Serialize)]
struct AppUpdateInfo {
    current: String,
    version: String,
    notes: Option<String>,
}

fn updater_for(app: &AppHandle, cfg: &Config) -> Result<Option<tauri_plugin_updater::Updater>, String> {
    let u = &cfg.updater;
    if !u.enabled || u.endpoint.trim().is_empty() {
        return Ok(None);
    }
    let url: tauri::Url = u.endpoint.trim().parse().map_err(|_| "invalid update endpoint URL".to_string())?;
    let local = matches!(url.host_str(), Some("localhost") | Some("127.0.0.1"));
    if url.scheme() != "https" && !local {
        return Err("the update endpoint must use https".into());
    }
    let b = app.updater_builder().endpoints(vec![url]).map_err(err)?;
    Ok(Some(b.build().map_err(err)?))
}

/// `None` when self-update is off, or when UpdateHub is current. Never installs anything.
#[tauri::command]
async fn check_app_update(app: AppHandle, state: State<'_, AppState>) -> Result<Option<AppUpdateInfo>, String> {
    let Some(updater) = updater_for(&app, &state.0.config())? else { return Ok(None) };
    Ok(updater.check().await.map_err(err)?.map(|u| AppUpdateInfo {
        current: u.current_version.clone(),
        version: u.version.clone(),
        notes: u.body.clone(),
    }))
}

/// Downloads, verifies the signature against the key embedded in the app, installs, restarts.
/// Only ever called from an explicit click.
#[tauri::command]
async fn install_app_update(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let Some(updater) = updater_for(&app, &state.0.config())? else { return Err("self-update is not enabled".into()) };
    let Some(update) = updater.check().await.map_err(err)? else { return Err("already up to date".into()) };
    update.download_and_install(|_, _| {}, || {}).await.map_err(err)?;
    app.restart()
}

/// Read-only report of apps not opened for `days`. UpdateHub never uninstalls anything.
#[tauri::command]
async fn unused_apps(state: State<'_, AppState>, days: u32) -> Result<UnusedReport, String> {
    let e = state.0.clone();
    spawn_blocking(move || e.unused_apps(days)).await.map_err(err)
}

/// Read-only list of everything installed (managed by a package manager or not).
#[tauri::command]
async fn inventory(state: State<'_, AppState>, days: u32) -> Result<Inventory, String> {
    let e = state.0.clone();
    spawn_blocking(move || e.inventory(days)).await.map_err(err)
}

/// Hints about newer versions for apps no package manager manages. Never installs anything.
#[tauri::command]
async fn version_hints(state: State<'_, AppState>, apps: Vec<(String, String, String)>) -> Result<Vec<VersionHint>, String> {
    let e = state.0.clone();
    spawn_blocking(move || e.version_hints(&apps)).await.map_err(err)
}

#[derive(serde::Serialize)]
struct Register {
    rows: Vec<SoftwareRow>,
    sources: Vec<SourceStatus>,
}

/// Search in the version register (local database only).
#[tauri::command]
async fn software_search(state: State<'_, AppState>, query: SoftwareQuery) -> Result<Register, String> {
    let e = state.0.clone();
    spawn_blocking(move || Ok(Register { rows: e.history.search_software(&query).map_err(err)?, sources: e.history.software_sources().map_err(err)? }))
        .await
        .map_err(err)?
}

/// Scans everything installed (read-only) and adds the result to the register.
#[tauri::command]
async fn software_record(state: State<'_, AppState>) -> Result<RecordSummary, String> {
    let e = state.0.clone();
    spawn_blocking(move || e.record_software().map_err(err)).await.map_err(err)?
}

#[tauri::command]
fn software_csv(state: State<'_, AppState>, query: SoftwareQuery) -> Result<String, String> {
    state.0.history.software_csv(&query).map_err(err)
}

fn record_in_background(engine: Arc<Engine>) {
    std::thread::spawn(move || {
        let _ = engine.record_software();
    });
}

#[tauri::command]
fn get_config(state: State<'_, AppState>) -> Config {
    state.0.config()
}

#[tauri::command]
fn set_config(app: AppHandle, state: State<'_, AppState>, config: Config) -> Result<(), String> {
    let want_autostart = config.schedule.autostart;
    state.0.set_config(config).map_err(err)?;
    sync_autostart(&app, want_autostart);
    Ok(())
}

#[tauri::command]
fn operations(state: State<'_, AppState>, limit: usize) -> Result<Vec<OperationRecord>, String> {
    state.0.history.recent_operations(limit).map_err(err)
}

#[tauri::command]
fn command_log(state: State<'_, AppState>, limit: usize) -> Result<Vec<CommandRecord>, String> {
    state.0.history.recent_commands(limit).map_err(err)
}

#[tauri::command]
fn operations_csv(state: State<'_, AppState>, limit: usize) -> Result<String, String> {
    state.0.history.operations_csv(limit).map_err(err)
}

// ---------------------------------------------------------------------- main

fn main() {
    let engine = Arc::new(Engine::new().expect("failed to initialise UpdateHub core"));
    let minimized = std::env::args().any(|a| a == "--minimized");

    tauri::Builder::default()
        // Must be first: a second launch just brings the existing window forward.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--minimized"])))
        .manage(AppState(engine.clone()))
        .invoke_handler(tauri::generate_handler![
            check_all, upgrade, scan_projects, unused_apps, inventory, version_hints, software_search, software_record, software_csv, rollbackable_ops, rollback, check_app_update, install_app_update, get_config, set_config, operations, command_log, operations_csv
        ])
        .on_window_event(|window, event| {
            // Closing the window keeps UpdateHub alive in the tray (Quit is in the tray menu).
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            let cfg = engine.config();
            let pl = is_pl(&cfg);

            let open = MenuItem::with_id(app, "open", if pl { "Otwórz UpdateHub" } else { "Open UpdateHub" }, true, None::<&str>)?;
            let check = MenuItem::with_id(app, "check", if pl { "Sprawdź teraz" } else { "Check now" }, true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", if pl { "Zakończ" } else { "Quit" }, true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let menu = Menu::with_items(app, &[&open, &check, &sep, &quit])?;

            let eng_menu = engine.clone();
            TrayIconBuilder::with_id(TRAY_ID)
                .icon(trayicon::image(0))
                .tooltip("UpdateHub")
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, ev| match ev.id.as_ref() {
                    "open" => show_main(app),
                    "check" => {
                        let (app, e) = (app.clone(), eng_menu.clone());
                        std::thread::spawn(move || run_cycle_and_publish(&app, &e, false, true));
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;

            if !minimized {
                show_main(&handle);
            }
            sync_autostart(&handle, cfg.schedule.autostart);
            #[cfg(target_os = "macos")]
            let _ = handle.notification().request_permission();

            // Version register: once a day, whether or not scheduled checks are on.
            let reg = engine.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(20));
                loop {
                    // Wall-clock age from the database, so time spent asleep counts too.
                    if reg.software_record_due(24) {
                        let _ = reg.record_software();
                    }
                    std::thread::sleep(Duration::from_secs(15 * 60));
                }
            });

            // Scheduler loop: check at start, then every `check_interval_hours`.
            // Upgrades happen only through policies + the gates in `run_cycle`.
            let (h, e) = (handle.clone(), engine.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(5));
                if e.config().schedule.check_on_start {
                    run_cycle_and_publish(&h, &e, true, true);
                }
                let mut last = Instant::now();
                loop {
                    std::thread::sleep(Duration::from_secs(30));
                    let cfg = e.config();
                    if !cfg.schedule.enabled {
                        continue;
                    }
                    let every = Duration::from_secs(u64::from(cfg.check_interval_hours.max(1)) * 3600);
                    if last.elapsed() >= every {
                        run_cycle_and_publish(&h, &e, true, true);
                        record_in_background(e.clone());
                        last = Instant::now();
                    }
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building UpdateHub")
        .run(|app, event| {
            // macOS: clicking the Dock icon while the window is hidden in the menu bar must reopen it.
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                show_main(app);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}

#[cfg(test)]
mod completion_tests {
    use super::*;

    fn r(pkg: &str, status: &str) -> OpResult {
        OpResult {
            key: format!("npm:{pkg}"), adapter: "npm".into(), package: pkg.into(), from: "1".into(), to: "2".into(),
            status: status.into(), commands: vec![], message: String::new(),
        }
    }

    #[test]
    fn dry_run_and_empty_runs_say_nothing() {
        assert!(completion_message(&[], true).is_none());
        assert!(completion_message(&[r("a", "dry-run"), r("b", "dry-run")], false).is_none());
    }

    #[test]
    fn all_successful() {
        let (t, b) = completion_message(&[r("a", "success"), r("b", "unverified")], false).unwrap();
        assert_eq!(t, "UpdateHub: updates finished");
        assert_eq!(b, "Updated: 2");
    }

    #[test]
    fn failures_and_skips_are_reported_in_polish() {
        let (t, b) = completion_message(&[r("a", "success"), r("b", "failed"), r("c", "skipped-running")], true).unwrap();
        assert_eq!(t, "UpdateHub: aktualizacje zakończone z błędami");
        assert_eq!(b, "Zaktualizowano: 1, błędy: b, pominięto: 1");
    }
}
