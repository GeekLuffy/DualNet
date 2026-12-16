#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod downloader;
mod net;
mod proxy;
mod sysproxy;
mod tun;
mod usage;

use downloader::{default_download_dir, DownloadManager, DownloadSnapshot};

use net::{
    detect_interfaces, run_combined_speed_test, test_interface_connectivity, DetectedInterface,
    ProbeResult, SpeedTestResult,
};
use proxy::{InterfaceConfigInput, ProxyController, ProxyStatus, RoutingRule};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, TrayIconBuilder, TrayIconEvent};
use tauri::{Manager, State, WindowEvent};
use usage::{current_day_month, UsageStore};

struct AppState {
    controller: Arc<ProxyController>,
    downloads: Arc<DownloadManager>,
    config_path: PathBuf,
    usage_path: PathBuf,
    usage: Arc<Mutex<UsageStore>>,
    auto_start_tun: AtomicBool,
}

fn flush_usage_store(
    controller: &ProxyController,
    usage: &Mutex<UsageStore>,
    path: &PathBuf,
) -> bool {
    let deltas = controller.drain_unflushed_usage();
    let (day, month) = current_day_month();
    let mut store = usage.lock().unwrap();
    let mut changed = store.rollover_all(&day, &month);
    for (name, delta) in deltas {
        if delta > 0 {
            store.add_delta(&name, delta, &day, &month);
            changed = true;
        }
    }
    if changed {
        store.save(path);
    }
    changed
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedAdapter {
    enabled: bool,
    weight: u32,
    max_gb: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedConfig {
    port: u16,
    #[serde(default)]
    auto_weight: bool,
    #[serde(default)]
    auto_connect: bool,
    #[serde(default)]
    tun_mode: bool,
    #[serde(default)]
    sys_proxy: bool,
    #[serde(default)]
    download_dir: Option<String>,
    #[serde(default = "default_strategy")]
    strategy: String,
    #[serde(default)]
    rules: Vec<RoutingRule>,
    #[serde(default)]
    dns_servers: Option<String>,
    interfaces: HashMap<String, SavedAdapter>,
}

fn default_strategy() -> String {
    "combine".to_string()
}

impl Default for SavedConfig {
    fn default() -> Self {
        Self {
            port: 1080,
            auto_weight: false,
            auto_connect: false,
            tun_mode: false,
            sys_proxy: false,
            download_dir: None,
            strategy: default_strategy(),
            rules: Vec::new(),
            dns_servers: None,
            interfaces: HashMap::new(),
        }
    }
}

fn load_config_file(path: &PathBuf) -> SavedConfig {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_config_file(path: &PathBuf, cfg: &SavedConfig) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = std::fs::write(path, json);
    }
}

#[tauri::command]
fn get_interfaces() -> Vec<DetectedInterface> {
    detect_interfaces()
}

#[tauri::command]
fn get_status(state: State<AppState>) -> ProxyStatus {
    state.controller.get_status()
}

#[tauri::command]
fn get_config(state: State<AppState>) -> SavedConfig {
    let mut cfg = load_config_file(&state.config_path);
    if cfg.download_dir.is_none() {
        cfg.download_dir = Some(default_download_dir().to_string_lossy().to_string());
    }
    cfg
}

#[tauri::command]
fn take_auto_start_tun(state: State<AppState>) -> bool {
    state.auto_start_tun.swap(false, Ordering::SeqCst)
}

#[tauri::command]
async fn start_proxy(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    mut interfaces: Vec<InterfaceConfigInput>,
    port: u16,
    auto_weight: Option<bool>,
    tun_mode: Option<bool>,
    sys_proxy: Option<bool>,
    strategy: Option<String>,
    rules: Option<Vec<RoutingRule>>,
    dns_servers: Option<String>,
    config_state: Option<HashMap<String, SavedAdapter>>,
) -> Result<u16, String> {
    let aw = auto_weight.unwrap_or(false);
    let tm = tun_mode.unwrap_or(false);
    let sp = sys_proxy.unwrap_or(false);
    let prev = load_config_file(&state.config_path);
    let strat = strategy.unwrap_or_else(|| prev.strategy.clone());
    let rule_list = rules.unwrap_or_else(|| prev.rules.clone());
    let dns_str = dns_servers.or(prev.dns_servers).unwrap_or_else(|| "1.1.1.1, 8.8.8.8".into());

    if let Some(map) = &config_state {
        save_config_file(
            &state.config_path,
            &SavedConfig {
                port,
                auto_weight: aw,
                auto_connect: prev.auto_connect,
                tun_mode: tm,
                sys_proxy: sp,
                download_dir: prev.download_dir,
                strategy: strat.clone(),
                rules: rule_list.clone(),
                dns_servers: Some(dns_str.clone()),
                interfaces: map.clone(),
            },
        );
    }

    if tm && !tun::is_elevated() {
        tun::relaunch_as_admin("--auto-tun")?;
        state.controller.stop();
        app.exit(0);
        return Ok(port);
    }

    flush_usage_store(&state.controller, &state.usage, &state.usage_path);
    {
        let store = state.usage.lock().unwrap();
        for iface in &mut interfaces {
            let key = iface.name.as_deref().unwrap_or(&iface.ip);
            iface.prior_cap_bytes = Some(store.prior_bytes_for(key));
        }
    }

    state.controller.set_strategy(&strat);
    state.controller.set_rules(rule_list);
    state.controller.set_dns_servers(&dns_str);
    let actual_port = state.controller.start(interfaces, port, aw, tm, sp).await?;
    Ok(actual_port)
}

#[tauri::command]
fn stop_proxy(state: State<AppState>) {
    flush_usage_store(&state.controller, &state.usage, &state.usage_path);
    state.controller.stop();
}

#[tauri::command]
fn get_usage_history(state: State<AppState>) -> UsageStore {
    flush_usage_store(&state.controller, &state.usage, &state.usage_path);
    state.usage.lock().unwrap().clone()
}

#[tauri::command]
fn set_cap_period(state: State<AppState>, period: String) -> UsageStore {
    flush_usage_store(&state.controller, &state.usage, &state.usage_path);
    let norm = if period == "monthly" { "monthly" } else { "daily" }.to_string();
    let (snapshot, prior_map) = {
        let mut store = state.usage.lock().unwrap();
        store.cap_period = norm;
        store.save(&state.usage_path);
        (store.clone(), store.prior_map())
    };
    state.controller.set_prior_cap_bytes(&prior_map);
    snapshot
}

#[tauri::command]
fn reset_usage_history(state: State<AppState>, name: Option<String>) -> UsageStore {
    flush_usage_store(&state.controller, &state.usage, &state.usage_path);
    let (day, month) = current_day_month();
    let snapshot = {
        let mut store = state.usage.lock().unwrap();
        store.reset(name.as_deref(), &day, &month);
        store.save(&state.usage_path);
        store.clone()
    };
    state.controller.reset_cap_usage(name.as_deref());
    snapshot
}

#[tauri::command]
fn update_config(
    state: State<AppState>,
    interfaces: Vec<InterfaceConfigInput>,
    port: u16,
    auto_weight: Option<bool>,
    auto_connect: Option<bool>,
    download_dir: Option<String>,
    strategy: Option<String>,
    rules: Option<Vec<RoutingRule>>,
    dns_servers: Option<String>,
    config_state: Option<HashMap<String, SavedAdapter>>,
) -> bool {
    let prev = load_config_file(&state.config_path);
    let strat = strategy.unwrap_or(prev.strategy);
    let rule_list = rules.unwrap_or(prev.rules);
    let dns_str = dns_servers.or(prev.dns_servers).unwrap_or_else(|| "1.1.1.1, 8.8.8.8".into());
    save_config_file(
        &state.config_path,
        &SavedConfig {
            port,
            auto_weight: auto_weight.unwrap_or(prev.auto_weight),
            auto_connect: auto_connect.unwrap_or(prev.auto_connect),
            tun_mode: prev.tun_mode,
            sys_proxy: prev.sys_proxy,
            download_dir: download_dir.or(prev.download_dir),
            strategy: strat.clone(),
            rules: rule_list.clone(),
            dns_servers: Some(dns_str.clone()),
            interfaces: config_state.unwrap_or(prev.interfaces),
        },
    );
    state.controller.set_strategy(&strat);
    state.controller.set_rules(rule_list);
    state.controller.set_dns_servers(&dns_str);
    state.controller.update_config(interfaces, auto_weight)
}

#[tauri::command]
fn clear_events(state: State<AppState>) {
    state.controller.clear_events();
}

#[tauri::command]
fn reset_connections(state: State<AppState>) {
    state.controller.reset_connections();
}

#[tauri::command]
async fn test_interface(ip: String) -> ProbeResult {
    test_interface_connectivity(ip).await
}

#[tauri::command]
async fn run_speed_test(interfaces: Vec<(String, String)>) -> SpeedTestResult {
    run_combined_speed_test(interfaces).await
}

#[tauri::command]
fn export_csv(state: State<AppState>) -> String {
    state.controller.export_csv()
}

#[tauri::command]
async fn start_download(
    state: State<'_, AppState>,
    url: String,
    save_dir: Option<String>,
    interfaces: Vec<(String, String, u32)>,
    streams: Option<u32>,
) -> Result<u64, String> {
    let dir = save_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| load_config_file(&state.config_path).download_dir.map(PathBuf::from))
        .unwrap_or_else(default_download_dir);
    state
        .downloads
        .start_with_streams(url, dir, interfaces, Some(state.controller.clone()), streams.unwrap_or(8))
}

#[tauri::command]
fn open_downloads_folder(state: State<AppState>, save_dir: Option<String>) -> Result<(), String> {
    let dir = save_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| load_config_file(&state.config_path).download_dir.map(PathBuf::from))
        .unwrap_or_else(default_download_dir);
    let _ = std::fs::create_dir_all(&dir);
    let canon = std::fs::canonicalize(&dir).map_err(|e| format!("Invalid folder: {e}"))?;
    if !canon.is_dir() {
        return Err("Target path is not a directory.".into());
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(&canon)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&canon)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(&canon)
            .spawn()
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn pick_downloads_folder() -> Result<Option<String>, String> {
    tokio::task::spawn_blocking(|| {
        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            let script = "Add-Type -AssemblyName System.Windows.Forms; $d = New-Object System.Windows.Forms.FolderBrowserDialog; $d.Description = 'Select DualNet Downloads Folder'; if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) { Write-Output $d.SelectedPath }";
            let out = std::process::Command::new("powershell")
                .args(["-NoProfile", "-STA", "-Command", script])
                .creation_flags(0x08000000)
                .output()
                .map_err(|e| e.to_string())?;
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Ok(if path.is_empty() { None } else { Some(path) });
        }
        #[cfg(target_os = "macos")]
        {
            let out = std::process::Command::new("osascript")
                .args(["-e", "POSIX path of (choose folder with prompt \"Select DualNet Downloads Folder\")"])
                .output()
                .map_err(|e| e.to_string())?;
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Ok(if path.is_empty() { None } else { Some(path) });
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let out = std::process::Command::new("zenity")
                .args(["--file-selection", "--directory", "--title=Select DualNet Downloads Folder"])
                .output()
                .map_err(|e| e.to_string())?;
            let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return Ok(if path.is_empty() { None } else { Some(path) });
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_downloads(state: State<AppState>) -> Vec<DownloadSnapshot> {
    state.downloads.list()
}

#[tauri::command]
fn cancel_download(state: State<AppState>, id: u64) {
    state.downloads.cancel(id);
}

#[tauri::command]
fn pause_download(state: State<AppState>, id: u64) -> Result<(), String> {
    state.downloads.pause(id)
}

#[tauri::command]
async fn resume_download(
    state: State<'_, AppState>,
    id: u64,
    interfaces: Vec<(String, String, u32)>,
) -> Result<(), String> {
    state
        .downloads
        .resume_with_controller(id, interfaces, Some(state.controller.clone()))
}

#[tauri::command]
fn remove_download(state: State<AppState>, id: u64) {
    state.downloads.remove(id);
}

#[tauri::command]
fn clear_finished_downloads(state: State<AppState>) {
    state.downloads.clear_finished();
}

#[tauri::command]
async fn retry_download(
    state: State<'_, AppState>,
    id: u64,
    save_dir: Option<String>,
    interfaces: Vec<(String, String, u32)>,
) -> Result<u64, String> {
    let url = state
        .downloads
        .url_for(id)
        .ok_or_else(|| "Download entry not found.".to_string())?;
    state.downloads.remove(id);
    let dir = save_dir
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| load_config_file(&state.config_path).download_dir.map(PathBuf::from))
        .unwrap_or_else(default_download_dir);
    state
        .downloads
        .start_with_controller(url, dir, interfaces, Some(state.controller.clone()))
}

#[derive(Debug, Clone, Serialize)]
struct UpdateCheckResult {
    has_update: bool,
    current_version: String,
    latest_version: String,
    release_url: String,
}

fn parse_semver_tuple(v: &str) -> (u64, u64, u64) {
    let clean = v.trim().trim_start_matches(['v', 'V']);
    let mut parts = clean.split('.').map(|s| s.split('-').next().unwrap_or("0").parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn is_newer_version(current: &str, latest: &str) -> bool {
    parse_semver_tuple(latest) > parse_semver_tuple(current)
}

#[tauri::command]
async fn check_for_updates() -> Result<UpdateCheckResult, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(6))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;
    let resp = client
        .get("https://api.github.com/repos/GeekLuffy/DualNet/releases/latest")
        .header("User-Agent", "DualNet")
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Update check failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub API returned {}", resp.status()));
    }
    let body = resp.text().await.map_err(|e| format!("Read failed: {e}"))?;
    let json: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("Invalid JSON: {e}"))?;
    let latest_raw = json["tag_name"].as_str().unwrap_or("").trim().to_string();
    let release_url = json["html_url"]
        .as_str()
        .filter(|u| u.starts_with("https://github.com/GeekLuffy/DualNet/"))
        .unwrap_or("https://github.com/GeekLuffy/DualNet/releases/latest")
        .to_string();
    let current = env!("CARGO_PKG_VERSION").to_string();
    let latest = latest_raw.trim_start_matches(['v', 'V']).to_string();
    let has_update = !latest.is_empty() && is_newer_version(&current, &latest);
    Ok(UpdateCheckResult {
        has_update,
        current_version: current,
        latest_version: if latest.is_empty() { env!("CARGO_PKG_VERSION").to_string() } else { latest },
        release_url,
    })
}

#[tauri::command]
fn get_auto_start_status() -> bool {
    sysproxy::get_auto_start()
}

#[tauri::command]
fn set_auto_start_status(enabled: bool) -> Result<bool, String> {
    sysproxy::set_auto_start(enabled)
}

#[cfg(target_os = "windows")]
fn trim_process_working_set() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> isize;
        fn SetProcessWorkingSetSize(process: isize, min: usize, max: usize) -> i32;
    }
    unsafe {
        let _ = SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX);
    }
}

#[cfg(not(target_os = "windows"))]
fn trim_process_working_set() {}

fn set_window_low_memory(w: &tauri::WebviewWindow, low: bool) {
    #[cfg(target_os = "windows")]
    {
        let _ = w.with_webview(move |wv| {
            use webview2_com::Microsoft::Web::WebView2::Win32::{
                ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL,
            };
            use windows_core::Interface;
            unsafe {
                if let Ok(core) = wv.controller().CoreWebView2() {
                    if let Ok(wv19) = core.cast::<ICoreWebView2_19>() {
                        let lvl = COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL(if low { 1 } else { 0 });
                        let _ = wv19.SetMemoryUsageTargetLevel(lvl);
                    }
                }
            }
        });
        if low {
            trim_process_working_set();
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (w, low);
}

fn main() {
    let controller = Arc::new(ProxyController::new());
    let downloads = Arc::new(DownloadManager::new());
    let ctrl_exit = controller.clone();

    tauri::Builder::default()
        .setup(move |app| {
            sysproxy::cleanup_orphan_system_proxy();
            tun::cleanup_orphan_routes();
            let cfg_dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| PathBuf::from("."));
            let cfg_path = cfg_dir.join("config.json");
            let usage_path = cfg_dir.join("usage.json");
            let usage = Arc::new(Mutex::new(UsageStore::load(&usage_path)));

            let flush_ctrl = controller.clone();
            let flush_usage = usage.clone();
            let flush_path = usage_path.clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                    flush_usage_store(&flush_ctrl, &flush_usage, &flush_path);
                }
            });

            let auto_tun_flag = std::env::args().any(|a| a == "--auto-tun");
            let minimized_flag = std::env::args().any(|a| a == "--minimized");
            app.manage(AppState {
                controller: controller.clone(),
                downloads: downloads.clone(),
                config_path: cfg_path,
                usage_path: usage_path.clone(),
                usage: usage.clone(),
                auto_start_tun: AtomicBool::new(auto_tun_flag),
            });

            if let Some(w) = app.get_webview_window("main") {
                if let Ok(Some(mon)) = w.current_monitor() {
                    let sz = mon.size();
                    let scale = mon.scale_factor();
                    let lw = ((sz.width as f64 / scale) * 0.70).max(960.0);
                    let lh = ((sz.height as f64 / scale) * 0.70).max(640.0);
                    let _ = w.set_size(tauri::LogicalSize::new(lw, lh));
                    let _ = w.center();
                }
                if minimized_flag {
                    let _ = w.hide();
                    set_window_low_memory(&w, true);
                }
            }

            let show_item = MenuItemBuilder::with_id("show", "Open DualNet").build(app)?;
            let quit_item = MenuItemBuilder::with_id("quit", "Exit DualNet").build(app)?;
            let menu = MenuBuilder::new(app).items(&[&show_item, &quit_item]).build()?;

            let mut tray = TrayIconBuilder::new()
                .tooltip("DualNet — Multi-WAN Load Balancer")
                .menu(&menu)
                .on_menu_event(move |app_handle, event| match event.id().as_ref() {
                    "show" => {
                        if let Some(w) = app_handle.get_webview_window("main") {
                            set_window_low_memory(&w, false);
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                    "quit" => {
                        flush_usage_store(&ctrl_exit, &usage, &usage_path);
                        ctrl_exit.stop();
                        app_handle.exit(0);
                    }
                    _ => {}
                })
                .on_tray_icon_event(|tray_handle, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        ..
                    } = event
                    {
                        if let Some(w) = tray_handle.app_handle().get_webview_window("main") {
                            set_window_low_memory(&w, false);
                            let _ = w.show();
                            let _ = w.set_focus();
                        }
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray = tray.icon(icon);
            }
            tray.build(app)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
                if let Some(w) = window.app_handle().get_webview_window(window.label()) {
                    set_window_low_memory(&w, true);
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_interfaces,
            get_status,
            get_config,
            get_usage_history,
            set_cap_period,
            reset_usage_history,
            take_auto_start_tun,
            start_proxy,
            stop_proxy,
            update_config,
            clear_events,
            reset_connections,
            test_interface,
            run_speed_test,
            export_csv,
            start_download,
            open_downloads_folder,
            pick_downloads_folder,
            get_downloads,
            cancel_download,
            pause_download,
            resume_download,
            remove_download,
            clear_finished_downloads,
            retry_download,
            get_auto_start_status,
            set_auto_start_status,
            check_for_updates
        ])
        .run(tauri::generate_context!())
        .expect("error while running DualNet");
}

#[cfg(test)]
mod tests {
    use super::is_newer_version;

    #[test]
    fn semver_update_comparison_works() {
        assert!(is_newer_version("2.1.0", "2.2.0"));
        assert!(is_newer_version("2.1.0", "v2.1.1"));
        assert!(!is_newer_version("2.2.0", "v2.1.0"));
        assert!(!is_newer_version("2.1.0", "v2.1.0"));
    }
}
