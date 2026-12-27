//! MultipleMuse stage 4 (P2): floating quota mini window, optional
//! per-account proxy (off by default), update-check framework — on top of
//! stage 3 (command palette, groups/tags, backup, external-browser mode,
//! autostart, low-quota reminders) and stage 1/2 (account windows,
//! dashboard quotas, shortcuts, skill fill).
//!
//! Mechanisms (own implementation, design inspired by Cockpit Tools):
//! - one WebView2 window per account with its own data_directory profile,
//!   so cookies / sign-in state never mix between accounts;
//! - no browser proxy arguments by default, so windows inherit the
//!   Windows system proxy / TUN; only an explicit per-account proxy
//!   (P2-2, off by default) adds one validated argument (see proxy_guard);
//! - single-instance plugin focuses the existing main window;
//! - tray icon with per-account quick-open menu; closing the main window
//!   hides to tray (configurable).

#[cfg_attr(not(windows), allow(dead_code))]
mod autostart;
mod backup;
mod downloads;
mod external;
mod inject;
mod layout;
mod network;
mod page_error;
mod popup;
mod proxy_guard;
mod quota;
mod reveal;
mod shortcuts;
mod store;
mod unread_notify;
mod update;

use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use shortcuts::ShortcutAction;
use store::{Account, Settings, Store, WindowBounds};
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    webview::{NewWindowFeatures, NewWindowResponse, WebviewBuilder},
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State,
    WebviewUrl, WebviewWindowBuilder, WindowEvent,
};
use tauri_plugin_notification::NotificationExt;

struct AppData {
    store: Mutex<Store>,
    data_dir: PathBuf,
    /// Last focused account id, for Ctrl+` (back to previous).
    previous_account: Mutex<Option<String>>,
    current_account: Mutex<Option<String>>,
    /// account id -> quota cycle key already notified about (P1-2 dedupe).
    notified_cycles: Mutex<std::collections::HashMap<String, String>>,
    /// Cached actual autostart state (registry read-back, P1-8).
    autostart_actual: Mutex<bool>,
    /// True while quitting via the tray, so window-destroyed handlers do
    /// not wipe persisted preferences (e.g. floating window) on exit.
    exiting: std::sync::atomic::AtomicBool,
    /// Global shortcuts that failed to register (taken by another app).
    shortcut_errors: Mutex<Vec<String>>,
    /// Last floating-position save (ms), to throttle move-event IO.
    floating_pos_saved_ms: Mutex<u128>,
    /// Accounts with unread markers (stage 8).
    unread: Mutex<std::collections::HashSet<String>>,
    /// Registered global shortcuts -> action (stage 8 customizable).
    shortcut_map: Mutex<Vec<(tauri_plugin_global_shortcut::Shortcut, ShortcutAction)>>,
    /// Per-account last bounds-save time (ms), throttling move/resize IO.
    bounds_saved_ms: Mutex<std::collections::HashMap<String, u128>>,
    /// Why quota is unknown per account (stage 8 diagnostics).
    quota_status: Mutex<std::collections::HashMap<String, String>>,
    /// Recent account-window downloads, newest first (stage 9).
    downloads: Mutex<Vec<downloads::DownloadRecord>>,
    /// Targets of downloads in flight (v0.12.2): in-memory name
    /// reservation replacing the old empty-placeholder file, so two
    /// same-name downloads cannot collide before the engine creates
    /// the file, and no empty file masquerades as a failed download.
    reserved_downloads: Mutex<std::collections::HashSet<PathBuf>>,
    /// Stage 10: embedded account pane rect (logical px) reported by the
    /// frontend layout; child webviews are positioned to match.
    embedded_bounds: Mutex<(f64, f64, f64, f64)>,
    /// Stage 11: last bounds actually applied per embedded pane, so
    /// switching accounts does not re-set position/size (flicker).
    embedded_applied: Mutex<std::collections::HashMap<String, (f64, f64, f64, f64)>>,
    /// Stage 12: resolved dark-mode flag reported by the frontend
    /// (settings theme may be "system", which Rust cannot resolve).
    /// Embedded panes use it for their background color so first paint
    /// and account switching never flash the wrong theme.
    embedded_dark: Mutex<bool>,
    /// Stage 12: last tray-menu signature; rebuilding the native menu
    /// on every state emit (quota scans included) is wasted work.
    tray_signature: Mutex<String>,
    /// Held suspect auto-quota readings awaiting a second agreeing
    /// reading (value + reset + held-at, TTL in quota::Suspect).
    quota_suspects: Mutex<std::collections::HashMap<String, quota::Suspect>>,
    /// Signal-poller generation per account: spawning a poller for a
    /// new surface supersedes the old one, which then exits instead
    /// of double-consuming signals (that bypassed suspect confirm).
    poller_generations: Mutex<std::collections::HashMap<String, u64>>,
    /// v0.10.2: first-open panes/windows hidden until first frame
    /// (see reveal.rs) — no white flash over the loading skeleton.
    reveal_gate: Mutex<reveal::RevealGate>,
    /// v0.12.1: main window starts hidden (tauri.conf visible:false)
    /// and is shown by the frontend after first paint, or by a
    /// setup timeout fallback — never a white startup flash, never
    /// a window that fails to appear.
    main_revealed: std::sync::atomic::AtomicBool,
    /// v0.12.3: muse.ai error-page auto-retry state per account,
    /// plus whether a scheduled reload is still pending (dedupe).
    page_errors: Mutex<std::collections::HashMap<String, page_error::PageErrorState>>,
    page_reload_pending: Mutex<std::collections::HashSet<String>>,
    /// v0.12.3: new-message reminder tracker (unread counts +
    /// per-account debounce). Counts only, never message content.
    unread_tracker: Mutex<unread_notify::UnreadTracker>,
    /// v0.12.3: whether the shell currently shows the account view
    /// (frontend layout report), for "is the user looking at this
    /// account" reminder suppression.
    embedded_visible: std::sync::atomic::AtomicBool,
    /// v0.12.3: system-notification id -> account id, so clicking a
    /// new-message notification opens that account.
    notification_targets: Mutex<std::collections::HashMap<i32, String>>,
}

/// Label of the floating quota mini window (P2-1). The frontend renders
/// the mini view when its window label matches this.
const FLOATING_LABEL: &str = "floating";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AppState {
    revision: u64,
    accounts: Vec<Account>,
    settings: Settings,
    running_ids: Vec<String>,
    quotas: std::collections::HashMap<String, quota::QuotaRecord>,
    autostart: bool,
    app_version: String,
    current_account_id: Option<String>,
    shortcut_errors: Vec<String>,
    /// Quota history per account for the trend sparkline (stage 8).
    quota_history: std::collections::HashMap<String, Vec<quota::QuotaRecord>>,
    /// Accounts with unread markers (stage 8).
    unread_ids: Vec<String>,
    quota_status: std::collections::HashMap<String, String>,
    downloads: Vec<downloads::DownloadRecord>,
    /// Where downloads actually land (setting or system Downloads),
    /// shown in Settings so the user can verify the folder.
    download_dir_resolved: String,
    imported_skills: Vec<store::ImportedSkill>,
    mcp_configs: Vec<store::McpConfig>,
    /// v0.12.3: accounts on muse.ai's error page (retrying/failed).
    page_errors: std::collections::HashMap<String, page_error::PageErrorInfo>,
    /// v0.12.3: unread count per account (badge-only signal = 1).
    unread_counts: std::collections::HashMap<String, u32>,
}

/// v0.12.3: payload of the `new-message` event to main/floating.
/// Account name + count only — message content is never read.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct NewMessageAlert {
    account_id: String,
    account_name: String,
    count: u32,
}

fn window_label(account_id: &str) -> String {
    format!("account-{account_id}")
}

/// Stage 10: label of the embedded (child webview) account pane inside
/// the main window. Same data_directory profile as the pop-out window,
/// so switching modes never requires re-login.
fn embed_label(account_id: &str) -> String {
    format!("embed-{account_id}")
}

/// An account is running when either its pop-out window or its embedded
/// pane exists.
fn is_running(app: &AppHandle, id: &str) -> bool {
    app.get_webview_window(&window_label(id)).is_some()
        || app.get_webview(&embed_label(id)).is_some()
}

/// Evaluate JS on whichever surface the account is using.
fn eval_account(app: &AppHandle, id: &str, js: &str) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(&window_label(id)) {
        return win.eval(js).map_err(|e| e.to_string());
    }
    if let Some(view) = app.get_webview(&embed_label(id)) {
        return view.eval(js).map_err(|e| e.to_string());
    }
    Err("请先打开该账号，再执行此操作".into())
}

fn snapshot(app: &AppHandle, data: &AppData) -> AppState {
    let store = data.store.lock().unwrap();
    let running_ids = store
        .data
        .accounts
        .iter()
        .filter(|a| is_running(app, &a.id))
        .map(|a| a.id.clone())
        .collect();
    static REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    AppState {
        revision: REVISION.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1,
        accounts: store.data.accounts.clone(),
        settings: store.data.settings.clone(),
        running_ids,
        quotas: store.latest_quotas(),
        autostart: *data.autostart_actual.lock().unwrap(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
        current_account_id: data.current_account.lock().unwrap().clone(),
        shortcut_errors: data.shortcut_errors.lock().unwrap().clone(),
        // v0.12: history only feeds the trend sparkline; ship percent
        // + time, not full records duplicated with `quotas`.
        quota_history: store.data.quotas.iter().map(|(id, history)| {
            (id.clone(), history.iter().map(|r| quota::QuotaRecord {
                remaining_percent: r.remaining_percent,
                reset_text: None,
                extra_text: None,
                source: String::new(),
                updated_at: r.updated_at,
            }).collect())
        }).collect(),
        unread_ids: data.unread.lock().unwrap().iter().cloned().collect(),
        unread_counts: data.unread_tracker.lock().unwrap().counts(),
        quota_status: data.quota_status.lock().unwrap().clone(),
        downloads: data.downloads.lock().unwrap().clone(),
        download_dir_resolved: downloads::download_dir_display(
            &store.data.settings.download_dir,
            app.path().download_dir().ok(),
            current_exe_string().as_deref(),
        ),
        // v0.12: skill bodies (up to 256KB each) no longer ride every
        // state emit; frontend fetches via get_skill_content on demand.
        imported_skills: store.data.imported_skills.iter().map(|skill| {
            let mut slim = skill.clone();
            slim.content_bytes = skill.content.len();
            slim.content = String::new();
            slim
        }).collect(),
        mcp_configs: store.data.mcp_configs.clone(),
        page_errors: data.page_errors.lock().unwrap().iter()
            .map(|(id, st)| (id.clone(), page_error::PageErrorInfo::from(st)))
            .collect(),
    }
}

fn emit_state(app: &AppHandle, data: &AppData) {
    // Targeted emit, never broadcast: account windows load remote content
    // and must not receive app state (it contains per-account proxy
    // settings, which may include a proxy password). Only the two local
    // windows listen for this event.
    let state = snapshot(app, data);
    if app.get_webview_window(FLOATING_LABEL).is_some() {
        let _ = app.emit_to(FLOATING_LABEL, "state-changed", state.clone());
    }
    let _ = app.emit_to("main", "state-changed", state);
    rebuild_tray_menu(app, data);
}

#[tauri::command]
fn get_state(app: AppHandle, data: State<AppData>) -> AppState {
    snapshot(&app, &data)
}

#[tauri::command]
fn get_skill_content(data: State<AppData>, id: String) -> Result<String, String> {
    let store = data.store.lock().unwrap();
    store.data.imported_skills.iter().find(|s| s.id == id)
        .map(|s| s.content.clone())
        .ok_or_else(|| "Skill 不存在或已被删除".to_string())
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn add_account(
    app: AppHandle, data: State<AppData>, name: String, note: String, color: String,
    group: String, tags: Vec<String>, open_mode: String, proxy_url: String,
) -> Result<AppState, String> {
    data.store.lock().unwrap().add_account(&name, &note, &color, &group, &tags, &open_mode, &proxy_url)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
fn rename_account(
    app: AppHandle, data: State<AppData>, id: String, name: String, note: String,
    color: String, group: String, tags: Vec<String>, open_mode: String, proxy_url: String,
) -> Result<AppState, String> {
    data.store.lock().unwrap().rename_account(&id, &name, &note, &color, &group, &tags, &open_mode, &proxy_url)?;
    if let Some(win) = app.get_webview_window(&window_label(&id)) {
        let _ = win.set_title(&format!("MultipleMuse · {}", name.trim()));
    }
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

/// Remove a profile directory, retrying briefly: after a WebView2
/// pane/window closes its browser process may hold profile files for
/// a moment. Bounded (10 x 300ms); on final failure the error names
/// the likely cause so the UI can show something actionable.
fn remove_profile_dir(dir: &std::path::Path) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    let mut last_err = String::new();
    for attempt in 0..10 {
        match std::fs::remove_dir_all(dir) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = e.to_string();
                if attempt < 9 {
                    std::thread::sleep(std::time::Duration::from_millis(300));
                }
            }
        }
    }
    Err(format!(
        "删除登录环境失败：{last_err}。文件可能仍被占用（外部浏览器窗口还开着，或 WebView2 进程未退出），请关闭相关窗口后重试；账号记录未删除"
    ))
}

/// Shared tail of delete / close-and-delete. Profiles go first: if
/// that fails the account record stays intact and the UI state
/// remains consistent with the error shown (never half-deleted).
fn finish_delete(app: &AppHandle, data: &AppData, id: &str, delete_profile: bool) -> Result<AppState, String> {
    data.store.lock().unwrap().find(id)?;
    if delete_profile {
        remove_profile_dir(&store::profile_dir(&data.data_dir, id)?)?;
        remove_profile_dir(&store::external_profile_dir(&data.data_dir, id)?)?;
    }
    data.store.lock().unwrap().delete_account(id)?;
    data.unread.lock().unwrap().remove(id);
    data.unread_tracker.lock().unwrap().reset_count(id);
    clear_page_error(data, id);
    data.reveal_gate.lock().unwrap().cancel(id);
    data.embedded_applied.lock().unwrap().remove(id);
    {
        let mut current = data.current_account.lock().unwrap();
        if current.as_deref() == Some(id) {
            *current = None;
        }
    }
    {
        let mut previous = data.previous_account.lock().unwrap();
        if previous.as_deref() == Some(id) {
            *previous = None;
        }
    }
    sync_last_open(app, data);
    emit_state(app, data);
    Ok(snapshot(app, data))
}

#[tauri::command]
fn delete_account(app: AppHandle, data: State<AppData>, id: String, delete_profile: bool) -> Result<AppState, String> {
    if is_running(&app, &id) {
        return Err("该账号正在运行，请先关闭再删除".into());
    }
    finish_delete(&app, &data, &id, delete_profile)
}

/// v0.10.2: the delete dialog's "关闭并删除" for a running account.
/// Async because destroying WebView2 surfaces from a synchronous
/// command can deadlock on Windows (same wry#583 family as creation).
/// Order: close pane/window -> wait until the surface is really gone
/// (bounded) -> delete profiles (bounded retry) -> delete record.
/// Any failure leaves the account record intact with a specific error.
#[tauri::command]
async fn close_and_delete_account(
    app: AppHandle, data: State<'_, AppData>, id: String, delete_profile: bool,
) -> Result<AppState, String> {
    data.store.lock().unwrap().find(&id)?;
    data.reveal_gate.lock().unwrap().cancel(&id);
    if let Some(win) = app.get_webview_window(&window_label(&id)) {
        win.close().map_err(|e| format!("关闭账号窗口失败，未删除账号：{e}"))?;
    }
    if let Some(view) = app.get_webview(&embed_label(&id)) {
        view.close().map_err(|e| format!("关闭账号页面失败，未删除账号：{e}"))?;
    }
    // close() is a request; the WebView2 process releases the profile
    // asynchronously. Wait (bounded) until the surface unregisters.
    for _ in 0..50 {
        if !is_running(&app, &id) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    if is_running(&app, &id) {
        return Err("账号窗口关闭超时，未删除账号。请手动关闭该账号窗口后重试".into());
    }
    finish_delete(&app, &data, &id, delete_profile)
}

#[tauri::command]
fn reorder_accounts(app: AppHandle, data: State<AppData>, ids: Vec<String>) -> Result<AppState, String> {
    data.store.lock().unwrap().reorder(&ids)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

/// Async on purpose: creating a WebView2 window from a synchronous
/// command deadlocks on Windows (wry#583; sync commands run on the main
/// thread, which window creation needs). Every command that may create
/// a window is async for the same reason.
#[tauri::command]
async fn open_account(app: AppHandle, data: State<'_, AppData>, id: String) -> Result<AppState, String> {
    open_account_dispatch(&app, &data, &id)?;
    Ok(snapshot(&app, &data))
}

/// Open an account the way its open_mode says (P1-7): embedded isolated
/// window, or system Edge/Chrome with its own profile. The two are
/// exclusive — an external open is refused while the embedded window runs.
/// Stage 7: last-opened is cosmetic — persist it on a background thread
/// instead of a synchronous JSON write on the window-open path.
fn mark_opened_deferred(app: &AppHandle, id: &str) {
    let app = app.clone();
    let id = id.to_string();
    std::thread::spawn(move || {
        if let Some(data) = app.try_state::<AppData>() {
            let _ = data.store.lock().unwrap().mark_opened(&id);
        }
    });
}

fn open_account_dispatch(app: &AppHandle, data: &AppData, id: &str) -> Result<(), String> {
    let account = data.store.lock().unwrap().find(id)?.clone();
    if account.open_mode != "external" {
        // Stage 10: single-window embedded pane is the default surface;
        // pop-out remains available via open_account_popout.
        return open_account_embedded(app, data, id);
    }
    if is_running(app, id) {
        return Err("该账号正在运行，请先关闭再用外部浏览器打开".into());
    }
    let preferred = {
        let store = data.store.lock().unwrap();
        external::BrowserKind::parse(&store.data.settings.external_browser)
    };
    let profile = store::external_profile_dir(&data.data_dir, id)?;
    // Default (no per-account proxy): no network arguments are passed and
    // the external browser inherits the Windows system proxy / TUN. Only
    // an explicit per-account proxy (P2-2) is passed, after validation.
    let proxy = proxy_guard::validate_proxy_url(&account.proxy_url)?;
    external::launch(preferred, &profile, "https://muse.ai", proxy.as_deref())?;
    // Best-effort: last-opened time is cosmetic and must not fail an
    // open that already succeeded.
    mark_opened_deferred(app, id);
    note_focus(data, id);
    emit_state(app, data);
    Ok(())
}

/// Record which embedded account windows are open (stage 8 session
/// restore). Skipped while quitting so the set survives for next launch.
/// Stage 12: session-restore bookkeeping is not on the critical path
/// of opening an account; persist it off-thread like mark_opened.
/// (Close-all keeps the synchronous version: it is explicit user
/// intent that must survive an immediate quit.)
fn sync_last_open_deferred(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        if let Some(data) = app.try_state::<AppData>() {
            sync_last_open(&app, &data);
        }
    });
}

fn sync_last_open(app: &AppHandle, data: &AppData) {
    if data.exiting.load(std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let ids: Vec<String> = data.store.lock().unwrap().data.accounts.iter()
        .filter(|a| is_running(app, &a.id))
        .map(|a| a.id.clone()).collect();
    let _ = data.store.lock().unwrap().set_last_open(ids);
}

fn clear_unread(data: &AppData, id: &str) {
    data.unread.lock().unwrap().remove(id);
    data.unread_tracker.lock().unwrap().reset_count(id);
}

/// v0.12.3: is the user actually looking at this account right now?
/// Pop-out window focused, or it is the current embedded account,
/// the shell shows the account view, and the main window is focused
/// and visible. Anything else counts as background for reminders.
fn is_viewing_account(app: &AppHandle, data: &AppData, id: &str) -> bool {
    if let Some(win) = app.get_webview_window(&window_label(id)) {
        if win.is_focused().unwrap_or(false) {
            return true;
        }
    }
    let is_current = data.current_account.lock().unwrap().as_deref() == Some(id);
    if !is_current || !data.embedded_visible.load(std::sync::atomic::Ordering::SeqCst) {
        return false;
    }
    app.get_webview_window("main")
        .map(|w| w.is_focused().unwrap_or(false) && w.is_visible().unwrap_or(false))
        .unwrap_or(false)
}



/// Record/update a download and push state to main + floating (stage 9).
fn note_download(app: &AppHandle, data: &AppData, record: downloads::DownloadRecord) {
    {
        let mut list = data.downloads.lock().unwrap();
        if let Some(existing) = list.iter_mut().find(|r| r.id == record.id) {
            *existing = record;
        } else {
            list.insert(0, record);
            list.truncate(20);
        }
    }
    emit_state(app, data);
}

/// Pick a free target in the download directory and reserve it
/// in memory until the download finishes (v0.12.2).
fn reserve_download_target(
    data: &AppData,
    dir: &std::path::Path,
    name: &str,
) -> PathBuf {
    let mut reserved = data.reserved_downloads.lock().unwrap();
    let target = downloads::unique_path(dir, name, &reserved);
    reserved.insert(target.clone());
    target
}

fn release_download_target(data: &AppData, path: &std::path::Path) {
    data.reserved_downloads.lock().unwrap().remove(path);
}

/// Stage 9 / v0.12.2: native download handler for account windows.
/// Requested: choose the destination (setting or system Downloads),
/// sanitize + de-duplicate the name, record "started", allow it.
/// Finished: mark finished/failed (with reason + size), notify,
/// release the name reservation, and remove a zero-byte leftover
/// on failure so it cannot be mistaken for the file. Returning
/// false on Requested cancels — only used when no writable
/// directory exists, and that failure is recorded + notified,
/// never silent. Blob/data chat attachments that never raise this
/// event are handled by the injected-script path (MMDL below).
fn handle_download(
    app: &AppHandle,
    account_id: &str,
    account_name: &str,
    event: tauri::webview::DownloadEvent<'_>,
) -> bool {
    use tauri::webview::DownloadEvent;
    let Some(data) = app.try_state::<AppData>() else { return true };
    match event {
        DownloadEvent::Requested { url, destination } => {
            eprintln!(
                "[MultipleMuse] download requested account={account_id} scheme={}",
                url.scheme()
            );
            let configured = data.store.lock().unwrap().data.settings.download_dir.clone();
            let system = app.path().download_dir().ok();
            match downloads::resolve_download_dir(&configured, system, current_exe_string().as_deref()) {
                Ok((dir, _note)) => {
                    let name = downloads::download_file_name(
                        Some(destination),
                        url.as_str(),
                    );
                    let target = reserve_download_target(&data, &dir, &name);
                    *destination = target.clone();
                    note_download(app, &data, downloads::DownloadRecord {
                        id: uuid::Uuid::new_v4().to_string(),
                        account_id: account_id.to_string(),
                        account_name: account_name.to_string(),
                        file_name: name,
                        path: target.to_string_lossy().to_string(),
                        status: "started".into(),
                        detail: format!("下载中 · {}", dir.display()),
                        updated_at: store::now_ms(),
                    });
                    true
                }
                Err(e) => {
                    note_download(app, &data, downloads::DownloadRecord {
                        id: uuid::Uuid::new_v4().to_string(),
                        account_id: account_id.to_string(),
                        account_name: account_name.to_string(),
                        file_name: downloads::download_file_name(
                            Some(destination),
                            url.as_str(),
                        ),
                        path: String::new(),
                        status: "failed".into(),
                        detail: e.clone(),
                        updated_at: store::now_ms(),
                    });
                    let _ = app.notification().builder()
                        .title("MultipleMuse 下载失败").body(e).show();
                    false
                }
            }
        }
        DownloadEvent::Finished { url, path, success } => {
            let path_str = path.as_ref().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            // Match this account's in-flight record by path; the old
            // fallback grabbed any account's started record, which
            // could mark the wrong download finished.
            let existing = {
                let list = data.downloads.lock().unwrap();
                list.iter()
                    .find(|r| {
                        r.account_id == account_id
                            && r.status == "started"
                            && !path_str.is_empty()
                            && r.path == path_str
                    })
                    .or_else(|| {
                        list.iter().find(|r| {
                            r.account_id == account_id && r.status == "started"
                        })
                    })
                    .cloned()
            };
            let (record_id, file_name, record_path) = match &existing {
                Some(r) => (r.id.clone(), r.file_name.clone(), r.path.clone()),
                None => (
                    uuid::Uuid::new_v4().to_string(),
                    downloads::download_file_name(path.as_deref(), url.as_str()),
                    path_str.clone(),
                ),
            };
            if !record_path.is_empty() {
                release_download_target(&data, std::path::Path::new(&record_path));
            }
            if !path_str.is_empty() {
                release_download_target(&data, std::path::Path::new(&path_str));
            }
            let size = std::fs::metadata(&record_path).map(|m| m.len()).unwrap_or(0);
            let detail = if success && size > 0 {
                format!("{} · {}", downloads::format_size(size), record_path)
            } else if success {
                // Engine said success but nothing landed: report it
                // as the failure it is instead of a green tick.
                "下载未落盘（文件为空或不存在），请重试或检查下载目录".to_string()
            } else {
                if size == 0 && !record_path.is_empty() {
                    let _ = std::fs::remove_file(&record_path);
                }
                "下载被取消或中断（网络/磁盘/权限），请重试".to_string()
            };
            let ok = success && size > 0;
            eprintln!(
                "[MultipleMuse] download finished account={account_id} ok={ok} size={size}"
            );
            note_download(app, &data, downloads::DownloadRecord {
                id: record_id,
                account_id: account_id.to_string(),
                account_name: account_name.to_string(),
                file_name: file_name.clone(),
                path: if ok { record_path } else { String::new() },
                status: if ok { "finished" } else { "failed" }.into(),
                detail: detail.clone(),
                updated_at: store::now_ms(),
            });
            let _ = app.notification().builder()
                .title(if ok { "MultipleMuse 下载完成" } else { "MultipleMuse 下载失败" })
                .body(format!("{account_name}：{file_name}\n{detail}"))
                .show();
            true
        }
        _ => true,
    }
}

/// v0.12.2: chat-attachment download handed over by the injected
/// script (blob:/data: click or showSaveFilePicker). The script
/// holds base64 chunks in the page; pull them one by one over the
/// same eval channel the signal poller uses, assemble, and write
/// into the download directory. Only bytes from a user click /
/// save-picker call in that account's own page are accepted, the
/// account stamp was already verified by the poller, the file
/// name is sanitized host-side, and total size is capped.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AttachmentDownload {
    id: String,
    name: String,
    #[serde(default)]
    size: u64,
    chunks: usize,
}

const MAX_ATTACHMENT_BYTES: u64 = 64 * 1024 * 1024;

fn save_attachment_download(
    app: &AppHandle,
    account_id: &str,
    meta: AttachmentDownload,
) {
    let app = app.clone();
    let account_id = account_id.to_string();
    std::thread::spawn(move || {
        let Some(data) = app.try_state::<AppData>() else { return };
        let account_name = data
            .store
            .lock()
            .unwrap()
            .find(&account_id)
            .map(|a| a.name.clone())
            .unwrap_or_else(|_| account_id.clone());
        let record_id = uuid::Uuid::new_v4().to_string();
        let fail = |app: &AppHandle, data: &AppData, file_name: String, detail: String| {
            note_download(app, data, downloads::DownloadRecord {
                id: record_id.clone(),
                account_id: account_id.clone(),
                account_name: account_name.clone(),
                file_name: file_name.clone(),
                path: String::new(),
                status: "failed".into(),
                detail: detail.clone(),
                updated_at: store::now_ms(),
            });
            let _ = app.notification().builder()
                .title("MultipleMuse 下载失败")
                .body(format!("{account_name}：{file_name}（{detail}）"))
                .show();
        };
        let name = downloads::sanitize_file_name(&meta.name);
        if meta.size > MAX_ATTACHMENT_BYTES {
            fail(&app, &data, name, format!(
                "附件超过 {} 上限，未保存",
                downloads::format_size(MAX_ATTACHMENT_BYTES)
            ));
            eval_account(&app, &account_id, &format!(
                "window.__mmDlClear && window.__mmDlClear({});",
                serde_json::to_string(&meta.id).unwrap_or_else(|_| "\"\"".into())
            )).ok();
            return;
        }
        let configured = data.store.lock().unwrap().data.settings.download_dir.clone();
        let dir = match downloads::resolve_download_dir(
            &configured,
            app.path().download_dir().ok(),
            current_exe_string().as_deref(),
        ) {
            Ok((dir, _note)) => dir,
            Err(e) => {
                fail(&app, &data, name, e);
                return;
            }
        };
        let target = reserve_download_target(&data, &dir, &name);
        note_download(&app, &data, downloads::DownloadRecord {
            id: record_id.clone(),
            account_id: account_id.clone(),
            account_name: account_name.clone(),
            file_name: name.clone(),
            path: target.to_string_lossy().to_string(),
            status: "started".into(),
            detail: format!("附件下载中 · {}", downloads::format_size(meta.size)),
            updated_at: store::now_ms(),
        });
        // Pull chunks from the page. eval_with_callback returns the
        // JSON-encoded string value.
        let pull = |expr: String| -> Result<String, String> {
            let (tx, rx) = std::sync::mpsc::channel::<String>();
            let sent = if let Some(win) = app.get_webview_window(&window_label(&account_id)) {
                win.eval_with_callback(&expr, move |result| {
                    let _ = tx.send(result);
                })
            } else if let Some(view) = app.get_webview(&embed_label(&account_id)) {
                view.eval_with_callback(&expr, move |result| {
                    let _ = tx.send(result);
                })
            } else {
                return Err("账号页面已关闭".into());
            };
            sent.map_err(|e| e.to_string())?;
            let json = rx
                .recv_timeout(std::time::Duration::from_secs(10))
                .map_err(|_| "读取附件数据超时".to_string())?;
            serde_json::from_str::<String>(&json)
                .map_err(|_| "附件数据格式不正确".to_string())
        };
        let id_json = serde_json::to_string(&meta.id).unwrap_or_else(|_| "\"\"".into());
        let mut bytes: Vec<u8> = Vec::with_capacity(meta.size as usize);
        let mut error: Option<String> = None;
        for index in 0..meta.chunks {
            match pull(format!(
                "window.__mmDlChunk ? window.__mmDlChunk({id_json},{index}) : ''"
            )) {
                Ok(chunk) if !chunk.is_empty() => {
                    match downloads::base64_decode(&chunk) {
                        Ok(decoded) => {
                            bytes.extend_from_slice(&decoded);
                            if bytes.len() as u64 > MAX_ATTACHMENT_BYTES {
                                error = Some("附件超过大小上限，未保存".into());
                                break;
                            }
                        }
                        Err(e) => {
                            error = Some(e);
                            break;
                        }
                    }
                }
                Ok(_) => {
                    error = Some("附件数据不完整（页面可能已刷新），请重新点击下载".into());
                    break;
                }
                Err(e) => {
                    error = Some(e);
                    break;
                }
            }
        }
        let _ = eval_account(&app, &account_id, &format!(
            "window.__mmDlClear && window.__mmDlClear({id_json});"
        ));
        if error.is_none() && meta.size > 0 && bytes.len() as u64 != meta.size {
            error = Some(format!(
                "附件数据不完整（收到 {}，应为 {}），请重新点击下载",
                downloads::format_size(bytes.len() as u64),
                downloads::format_size(meta.size)
            ));
        }
        if let Some(detail) = error {
            release_download_target(&data, &target);
            fail(&app, &data, name, detail);
            return;
        }
        // Write via a temp sibling then rename, so a crash mid-write
        // never leaves a truncated file under the real name.
        let tmp = target.with_extension(format!(
            "mm-part-{}",
            uuid::Uuid::new_v4().simple()
        ));
        let write_result = std::fs::write(&tmp, &bytes)
            .and_then(|()| std::fs::rename(&tmp, &target));
        release_download_target(&data, &target);
        match write_result {
            Ok(()) => {
                eprintln!(
                    "[MultipleMuse] attachment saved account={account_id} size={}",
                    bytes.len()
                );
                note_download(&app, &data, downloads::DownloadRecord {
                    id: record_id,
                    account_id: account_id.clone(),
                    account_name: account_name.clone(),
                    file_name: name.clone(),
                    path: target.to_string_lossy().to_string(),
                    status: "finished".into(),
                    detail: format!(
                        "{} · {}",
                        downloads::format_size(bytes.len() as u64),
                        target.display()
                    ),
                    updated_at: store::now_ms(),
                });
                let _ = app.notification().builder()
                    .title("MultipleMuse 下载完成")
                    .body(format!("{account_name}：{name}\n{}", target.display()))
                    .show();
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                fail(&app, &data, name, format!("写入下载目录失败：{e}"));
            }
        }
    });
}

/// Open the folder containing a finished download (stage 9), selecting
/// the file on Windows. Empty path opens the configured download dir.
#[tauri::command]
fn open_download_folder(app: AppHandle, data: State<AppData>, path: String) -> Result<(), String> {
    let target = if path.trim().is_empty() {
        let configured = data.store.lock().unwrap().data.settings.download_dir.clone();
        downloads::resolve_download_dir(&configured, app.path().download_dir().ok(), current_exe_string().as_deref())?.0
    } else {
        PathBuf::from(path.trim())
    };
    #[cfg(windows)]
    {
        let arg = if target.is_file() {
            format!("/select,{}", target.display())
        } else {
            target.display().to_string()
        };
        std::process::Command::new("explorer").arg(arg).spawn()
            .map_err(|e| format!("打开文件夹失败：{e}"))?;
    }
    #[cfg(target_os = "macos")]
    {
        let dir = if target.is_file() { target.parent().map(|p| p.to_path_buf()).unwrap_or(target.clone()) } else { target.clone() };
        std::process::Command::new("open").arg(&dir).spawn()
            .map_err(|e| format!("打开文件夹失败：{e}"))?;
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = if target.is_file() { target.parent().map(|p| p.to_path_buf()).unwrap_or(target.clone()) } else { target.clone() };
        std::process::Command::new("xdg-open").arg(&dir).spawn()
            .map_err(|e| format!("打开文件夹失败：{e}"))?;
    }
    Ok(())
}


/// v0.10.2 first-open reveal: show a surface that was created hidden
/// once its page is ready (or the timeout fires). Embedded panes only
/// show when they are still the current account; a pop-out window is
/// its own surface and always shows.
fn show_account_surface(app: &AppHandle, data: &AppData, id: &str) {
    if let Some(win) = app.get_webview_window(&window_label(id)) {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        return;
    }
    if let Some(view) = app.get_webview(&embed_label(id)) {
        let bounds = clamp_bounds_to_main(app, *data.embedded_bounds.lock().unwrap());
        apply_bounds_if_changed(data, &view, id, bounds);
        let _ = view.show();
        hide_other_embeds(app, data, id);
        let _ = view.set_focus();
    }
}

fn reveal_is_current(app: &AppHandle, data: &AppData, id: &str) -> bool {
    // Pop-out window: independent surface, always reveal.
    app.get_webview_window(&window_label(id)).is_some()
        || data.current_account.lock().unwrap().as_deref() == Some(id)
}

/// One ready signal arrived (on_page_load Finished, or injected
/// MMREADY content confirmation). v0.12.1: both are required —
/// either alone fired before the SPA painted real content and the
/// user saw a flash. Grace/timeout handling lives in the watcher.
fn reveal_account(app: &AppHandle, data: &AppData, id: &str, signal: reveal::RevealSignal) {
    let decision = data.reveal_gate.lock().unwrap().signal(
        id,
        signal,
        store::now_ms() as u64,
        reveal_is_current(app, data, id),
    );
    if decision == reveal::RevealDecision::Show {
        show_account_surface(app, data, id);
    }
}

/// Arm the gate before creating a first-open surface and spawn the
/// watcher: grace period after a lone signal, overall timeout as
/// the final fallback, so a lost signal can never leave the pane
/// hidden forever and an early signal can never reveal a blank page.
fn begin_first_reveal(app: &AppHandle, data: &AppData, id: &str) {
    let generation = data
        .reveal_gate
        .lock()
        .unwrap()
        .begin(id, store::now_ms() as u64);
    let app = app.clone();
    let id = id.to_string();
    std::thread::spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let Some(data) = app.try_state::<AppData>() else { return };
        let decision = data.reveal_gate.lock().unwrap().poll(
            &id,
            generation,
            store::now_ms() as u64,
            reveal_is_current(&app, &data, &id),
        );
        match decision {
            reveal::RevealDecision::Show => {
                show_account_surface(&app, &data, &id);
                return;
            }
            reveal::RevealDecision::Wait => continue,
            _ => return,
        }
    });
}

fn resolved_dark(data: &AppData, settings: &Settings) -> bool {
    *data.embedded_dark.lock().unwrap() || settings.theme == "dark"
}

/// v0.12.1: window.open / target=_blank handling for account pages.
/// Connector/OAuth flows (e.g. Zapier) open an authorization popup;
/// with no handler the request was denied and muse.ai toasted
/// "无法打开连接页面。请允许弹窗并重试。". The popup is a real
/// window sharing the account's profile: `window_features` carries
/// the opener's WebView2 environment (Windows) / related view
/// (Linux) / configuration (macOS), and data_directory points at
/// the same profile, so login state and the auth callback stay in
/// this account. Created synchronously in the callback — the API
/// contract (returning Create with the window) is what gives the
/// page a usable window handle; building later would read as a
/// blocked popup again. Initial URL is about:blank per the Tauri
/// pattern: the engine then navigates the popup to the requested
/// URL, preserving opener/postMessage for the OAuth round-trip.
/// Nested popups get the same handler. Downloads keep working.
fn make_popup_handler(
    app: AppHandle,
    account_id: String,
    account_name: String,
    profile: PathBuf,
) -> impl Fn(tauri::Url, NewWindowFeatures) -> NewWindowResponse<tauri::Wry> + Send + 'static {
    move |url, features| {
        if !popup::allowed_popup_url(url.as_str()) {
            // Visible prompt in the shell; never open dangerous
            // schemes, never hand off to the system browser (its
            // login state is a different account's).
            let scheme = url.scheme().to_string();
            eprintln!("MultipleMuse: blocked popup scheme {scheme}");
            let _ = app.emit_to("main", "popup-blocked", scheme);
            return NewWindowResponse::Deny;
        }
        static POPUP_SEQ: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let seq = POPUP_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let label = format!("popup-{account_id}-{seq}");
        // Clamp requested geometry into the main window's monitor.
        let monitor = app
            .get_webview_window("main")
            .and_then(|w| w.current_monitor().ok().flatten())
            .map(|m| {
                let pos = m.position();
                let size = m.size();
                let scale = m.scale_factor();
                (
                    pos.x as f64 / scale,
                    pos.y as f64 / scale,
                    size.width as f64 / scale,
                    size.height as f64 / scale,
                )
            })
            .unwrap_or((0.0, 0.0, 1280.0, 800.0));
        let ((x, y), (width, height)) = popup::clamp_popup_geometry(
            features.size().map(|s| (s.width, s.height)),
            features.position().map(|p| (p.x, p.y)),
            monitor,
        );
        let title_name = account_name.clone();
        let dl_app = app.clone();
        let dl_id = account_id.clone();
        let dl_name = account_name.clone();
        let builder = WebviewWindowBuilder::new(
            &app,
            &label,
            WebviewUrl::External("about:blank".parse().expect("about:blank")),
        )
        .title(format!("MultipleMuse · {account_name}"))
        .window_features(features)
        .position(x, y)
        .inner_size(width, height)
        .min_inner_size(popup::MIN_POPUP_SIZE.0, popup::MIN_POPUP_SIZE.1)
        .data_directory(profile.clone())
        .on_document_title_changed(move |window, title| {
            let title = title.trim();
            if !title.is_empty() {
                let _ = window.set_title(&format!("MultipleMuse · {title_name} — {title}"));
            }
        })
        .on_new_window(make_popup_handler(
            app.clone(),
            account_id.clone(),
            account_name.clone(),
            profile.clone(),
        ))
        .on_download(move |_webview, event| {
            handle_download(&dl_app, &dl_id, &dl_name, event)
        });
        match builder.build() {
            Ok(window) => {
                let _ = window.show();
                let _ = window.set_focus();
                NewWindowResponse::Create { window }
            }
            Err(e) => {
                eprintln!("MultipleMuse: popup window failed: {e}");
                let _ = app.emit_to("main", "popup-blocked", "create-failed");
                NewWindowResponse::Deny
            }
        }
    }
}

fn open_account_window(app: &AppHandle, data: &AppData, id: &str) -> Result<(), String> {
    let label = window_label(id);
    if let Some(win) = app.get_webview_window(&label) {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        note_focus(data, id);
        clear_unread(data, id);
        emit_state(app, data);
        return Ok(());
    }
    let (account, settings) = {
        let store = data.store.lock().unwrap();
        (store.find(id)?.clone(), store.data.settings.clone())
    };
    let profile = store::profile_dir(&data.data_dir, id)?;
    std::fs::create_dir_all(&profile).map_err(|e| e.to_string())?;

    let url: tauri::Url = "https://muse.ai".parse().map_err(|e| format!("{e}"))?;
    let dark = resolved_dark(data, &settings);
    let script = inject::account_window_script(&inject::InjectConfig {
        account_id: id,
        quota_auto_read: settings.quota_auto_read,
        shortcuts: &settings.shortcuts,
        dark,
    });
    let dl_app = app.clone();
    let dl_id = id.to_string();
    let dl_name = account.name.clone();
    // v0.10.2: create hidden with a theme-matched background; reveal
    // on page-load finished / first-frame signal (timeout fallback),
    // so first open never flashes WebView2's default white surface.
    begin_first_reveal(app, data, id);
    let load_app = app.clone();
    let load_id = id.to_string();
    let mut builder = WebviewWindowBuilder::new(app, &label, WebviewUrl::External(url))
        .title(format!("MultipleMuse · {}", account.name))
        .inner_size(1280.0, 860.0)
        .visible(false)
        .background_color(embedded_bg(dark))
        .on_new_window(make_popup_handler(
            app.clone(),
            id.to_string(),
            account.name.clone(),
            profile.clone(),
        ))
        .on_page_load(move |_win, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                if let Some(data) = load_app.try_state::<AppData>() {
                    reveal_account(&load_app, &data, &load_id, reveal::RevealSignal::LoadFinished);
                    // Belt-and-braces: initialization_script should run
                    // on every navigation, but a redirect chain can
                    // leave a document without it. Verify + re-inject
                    // off-thread (idempotent version guard).
                    let app2 = load_app.clone();
                    let id2 = load_id.clone();
                    std::thread::spawn(move || {
                        if let Some(data) = app2.try_state::<AppData>() {
                            ensure_injected(&app2, &data, &id2);
                        }
                    });
                }
            }
        })
        .initialization_script(&script)
        .data_directory(profile)
        // Stage 9: without this hook WebView2 downloads silently went
        // nowhere — the reported "can't download anything" bug.
        .on_download(move |_webview, event| {
            handle_download(&dl_app, &dl_id, &dl_name, event)
        });
    // Stage 8: restore saved geometry, clamped to a connected monitor.
    let mut restore_maximized = false;
    if let Some(saved) = account.window_bounds {
        let monitors: Vec<(f64, f64, f64, f64)> = app
            .get_webview_window("main")
            .and_then(|w| w.available_monitors().ok())
            .map(|ms| ms.iter().map(|m| {
                let pos = m.position(); let size = m.size(); let scale = m.scale_factor();
                (pos.x as f64 / scale, pos.y as f64 / scale,
                 size.width as f64 / scale, size.height as f64 / scale)
            }).collect())
            .unwrap_or_default();
        if let Some(b) = store::clamp_bounds(saved, &monitors) {
            builder = builder.position(b.x, b.y).inner_size(b.width, b.height);
            restore_maximized = b.maximized;
        }
    }
    // Default (no per-account proxy): no browser arguments, so WebView2
    // follows the Windows system proxy / TUN. Only an explicit
    // per-account proxy (P2-2) adds one validated argument; proxy_guard
    // tests keep the default at zero arguments.
    let proxy = proxy_guard::validate_proxy_url(&account.proxy_url)?;
    let args = proxy_guard::account_window_browser_args(proxy.as_deref());
    if !args.is_empty() {
        // additional_browser_args replaces wry's default browser
        // arguments, so re-apply them alongside the proxy argument.
        builder = builder.additional_browser_args(&format!(
            "{} --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
            args.join(" ")
        ));
    }
    let win = match builder.build() {
        Ok(win) => win,
        Err(e) => {
            data.reveal_gate.lock().unwrap().cancel(id);
            return Err(format!("打开账号窗口失败：{e}"));
        }
    };
    if restore_maximized {
        let _ = win.maximize();
    }
    clear_unread(data, id);

    // Best-effort: last-opened time is cosmetic and must not fail an
    // open that already succeeded (the poller/handler below must run).
    mark_opened_deferred(app, id);
    note_focus(data, id);
    spawn_signal_poller(app.clone(), id.to_string());
    let app2 = app.clone();
    win.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event {
            // The window may still be registered while Destroyed is
            // being delivered, so an immediate snapshot could still
            // list it as running; emit after a short delay instead.
            let app = app2.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(150));
                if let Some(data) = app.try_state::<AppData>() {
                    sync_last_open(&app, &data);
                    emit_state(&app, &data);
                }
            });
        }
    });
    sync_last_open_deferred(app);
    emit_state(app, data);
    Ok(())
}


/// Stage 10: open/switch to the account's embedded pane inside the main
/// window (Tauri 2 multi-webview, `unstable` feature). Each account gets
/// a child webview with its OWN data_directory — the exact profile the
/// pop-out window used — so login state carries over and accounts never
/// mix. Switching shows one pane and hides the rest; hidden panes keep
/// running (quota scan, unread markers) like background tabs.
fn open_account_embedded(app: &AppHandle, data: &AppData, id: &str) -> Result<(), String> {
    // Pop-out window for this account already open: just focus it.
    if let Some(win) = app.get_webview_window(&window_label(id)) {
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
        note_focus(data, id);
        clear_unread(data, id);
        emit_state(app, data);
        return Ok(());
    }
    let bounds = *data.embedded_bounds.lock().unwrap();
    if let Some(view) = app.get_webview(&embed_label(id)) {
        // v0.10.2: a pane still in its first load stays hidden behind
        // the skeleton until ready/timeout; switching back to it must
        // not expose the unpainted surface.
        let still_loading = data.reveal_gate.lock().unwrap().is_pending(id);
        // Stage 11 anti-flicker: show the target pane first, then hide
        // the others, and only re-apply bounds when they changed.
        apply_bounds_if_changed(data, &view, id, bounds);
        if !still_loading {
            let _ = view.show();
        }
        hide_other_embeds(app, data, id);
        // Stage 12: opens can come from tray/shortcuts/floating window
        // while the shell shows dashboard/settings; tell the frontend
        // to switch to the account page so the pane never covers a
        // shell view it does not belong to.
        let _ = app.emit_to("main", "show-account-page", id.to_string());
        if !still_loading {
            let _ = view.set_focus();
        }
        // Stage 12: hidden panes' timers are throttled by WebView2;
        // Rescan on becoming foreground (in-page throttle prevents spam).
        {
            let app2 = app.clone();
            let id2 = id.to_string();
            std::thread::spawn(move || {
                if let Some(data) = app2.try_state::<AppData>() {
                    scan_with_self_heal(
                        &app2,
                        &data,
                        &id2,
                        "window.__mmScanQuota && window.__mmScanQuota(false, false);",
                    );
                }
            });
        }
        show_main(app);
        mark_opened_deferred(app, id);
        note_focus(data, id);
        clear_unread(data, id);
        sync_last_open_deferred(app);
        emit_state(app, data);
        return Ok(());
    }
    let (account, settings) = {
        let store = data.store.lock().unwrap();
        (store.find(id)?.clone(), store.data.settings.clone())
    };
    let profile = store::profile_dir(&data.data_dir, id)?;
    std::fs::create_dir_all(&profile).map_err(|e| e.to_string())?;
    let url: tauri::Url = "https://muse.ai".parse().map_err(|e| format!("{e}"))?;
    // Background matches the resolved app theme so first paint is not
    // a white flash. Stage 12: the frontend reports the resolved
    // dark flag (theme may be "system"); settings alone cannot tell.
    let dark = resolved_dark(data, &settings);
    let script = inject::account_window_script(&inject::InjectConfig {
        account_id: id,
        quota_auto_read: settings.quota_auto_read,
        shortcuts: &settings.shortcuts,
        dark,
    });
    let dl_app = app.clone();
    let dl_id = id.to_string();
    let dl_name = account.name.clone();
    let bg = embedded_bg(dark);
    // v0.10.2: hidden until first frame (see reveal.rs). The shell
    // skeleton stays visible meanwhile instead of being covered by
    // an unpainted white child webview.
    begin_first_reveal(app, data, id);
    let load_app = app.clone();
    let load_id = id.to_string();
    let mut builder = WebviewBuilder::new(&embed_label(id), WebviewUrl::External(url))
        .background_color(bg)
        .on_new_window(make_popup_handler(
            app.clone(),
            id.to_string(),
            account.name.clone(),
            profile.clone(),
        ))
        .on_page_load(move |_view, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished) {
                if let Some(data) = load_app.try_state::<AppData>() {
                    reveal_account(&load_app, &data, &load_id, reveal::RevealSignal::LoadFinished);
                    // Belt-and-braces: initialization_script should run
                    // on every navigation, but a redirect chain can
                    // leave a document without it. Verify + re-inject
                    // off-thread (idempotent version guard).
                    let app2 = load_app.clone();
                    let id2 = load_id.clone();
                    std::thread::spawn(move || {
                        if let Some(data) = app2.try_state::<AppData>() {
                            ensure_injected(&app2, &data, &id2);
                        }
                    });
                }
            }
        })
        .initialization_script(&script)
        .data_directory(profile)
        .on_download(move |_webview, event| {
            handle_download(&dl_app, &dl_id, &dl_name, event)
        });
    // Same proxy rule as pop-out windows: no arguments by default, so
    // the pane inherits the Windows system proxy / TUN.
    let proxy = proxy_guard::validate_proxy_url(&account.proxy_url)?;
    let args = proxy_guard::account_window_browser_args(proxy.as_deref());
    if !args.is_empty() {
        builder = builder.additional_browser_args(&format!(
            "{} --disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
            args.join(" ")
        ));
    }
    let main = match app.get_window("main") {
        Some(main) => main,
        None => {
            data.reveal_gate.lock().unwrap().cancel(id);
            return Err("主窗口不存在".into());
        }
    };
    // v0.12.1: WebviewBuilder has no visible(false) for child
    // webviews — add_child shows the surface immediately and the
    // hide() below left a one-frame white flash on first open.
    // Create far offscreen instead; reveal (or the next layout
    // report) applies the real bounds before showing.
    let view = match main.add_child(
        builder,
        LogicalPosition::new(-10000.0, -10000.0),
        LogicalSize::new(bounds.2, bounds.3),
    ) {
        Ok(view) => view,
        Err(e) => {
            data.reveal_gate.lock().unwrap().cancel(id);
            return Err(format!("打开内嵌账号页失败：{e}"));
        }
    };
    // Deliberately do not record `bounds` as applied: the surface
    // is offscreen, so reveal must apply the real bounds first.
    data.embedded_applied.lock().unwrap().remove(id);
    // Stay hidden until reveal (ready signals / timeout). Focus is
    // given by show_account_surface at reveal time.
    let _ = view.hide();
    hide_other_embeds(app, data, id);
    note_focus(data, id);
    let _ = app.emit_to("main", "show-account-page", id.to_string());
    show_main(app);
    clear_unread(data, id);
    mark_opened_deferred(app, id);
    note_focus(data, id);
    spawn_signal_poller(app.clone(), id.to_string());
    sync_last_open_deferred(app);
    emit_state(app, data);
    Ok(())
}

fn embedded_bg(dark: bool) -> tauri::webview::Color {
    if dark {
        tauri::webview::Color(18, 20, 28, 255)
    } else {
        tauri::webview::Color(246, 247, 251, 255)
    }
}

/// Stage 12: frontend reports the resolved theme; apply it to every
/// live embedded pane / pop-out so switching after a theme change
/// (including OS dark-mode flips under "system") never flashes the
/// old background. Stored for panes created later.
#[tauri::command]
fn set_embedded_background(app: AppHandle, data: State<AppData>, dark: bool) {
    let changed = {
        let mut flag = data.embedded_dark.lock().unwrap();
        let changed = *flag != dark;
        *flag = dark;
        changed
    };
    if !changed {
        return;
    }
    let ids: Vec<String> = data.store.lock().unwrap().data.accounts.iter().map(|a| a.id.clone()).collect();
    let css = if dark { "#12141c" } else { "#f6f7fb" };
    for id in ids {
        if let Some(view) = app.get_webview(&embed_label(&id)) {
            let _ = view.set_background_color(Some(embedded_bg(dark)));
            let _ = view.eval(format!(
                "window.__mmSetBg && window.__mmSetBg('{css}');"
            ));
        }
        if let Some(win) = app.get_webview_window(&window_label(&id)) {
            let _ = win.set_background_color(Some(embedded_bg(dark)));
            let _ = win.eval(format!(
                "window.__mmSetBg && window.__mmSetBg('{css}');"
            ));
        }
    }
}

fn apply_bounds_if_changed(
    data: &AppData,
    view: &tauri::Webview,
    id: &str,
    bounds: (f64, f64, f64, f64),
) {
    let mut applied = data.embedded_applied.lock().unwrap();
    if layout::bounds_changed(applied.get(id).copied(), bounds) {
        let _ = view.set_position(LogicalPosition::new(bounds.0, bounds.1));
        let _ = view.set_size(LogicalSize::new(bounds.2, bounds.3));
        applied.insert(id.to_string(), bounds);
    }
}

fn hide_other_embeds(app: &AppHandle, data: &AppData, keep_id: &str) {
    let ids: Vec<String> = data.store.lock().unwrap().data.accounts.iter().map(|a| a.id.clone()).collect();
    for other in ids {
        if other != keep_id {
            if let Some(view) = app.get_webview(&embed_label(&other)) {
                let _ = view.hide();
            }
        }
    }
}

#[tauri::command]
fn close_account(app: AppHandle, data: State<AppData>, id: String) -> Result<AppState, String> {
    clear_page_error(&data, &id);
    data.reveal_gate.lock().unwrap().cancel(&id);
    if let Some(win) = app.get_webview_window(&window_label(&id)) {
        win.close().map_err(|e| e.to_string())?;
    }
    if let Some(view) = app.get_webview(&embed_label(&id)) {
        view.close().map_err(|e| e.to_string())?;
    }
    sync_last_open(&app, &data);
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

/// Stage 10: pop the account out into its own window (optional surface).
/// The embedded pane is closed first — both share one profile directory
/// and must never run at the same time.
#[tauri::command]
async fn open_account_popout(app: AppHandle, data: State<'_, AppData>, id: String) -> Result<AppState, String> {
    data.reveal_gate.lock().unwrap().cancel(&id);
    if let Some(view) = app.get_webview(&embed_label(&id)) {
        let _ = view.close();
        std::thread::sleep(std::time::Duration::from_millis(300));
    }
    open_account_window(&app, &data, &id)?;
    Ok(snapshot(&app, &data))
}

/// Stage 10: frontend reports the account pane rect (and whether the
/// account view is active); position/size the current embedded webview
/// to match, hide all embedded panes on dashboard/settings views.
#[tauri::command]
fn set_embedded_layout(
    app: AppHandle, data: State<AppData>,
    x: f64, y: f64, width: f64, height: f64, visible: bool,
) -> Result<(), String> {
    // Clamp inside the main window so a stale/oversized rect (double
    // click, resize race, DPI change) can never overflow or overlap
    // the shell UI on the right/bottom. Pure rules live in layout.rs.
    let window = app.get_window("main").and_then(|main| {
        match (main.inner_size(), main.scale_factor()) {
            (Ok(inner), Ok(scale)) if scale > 0.0 => {
                Some((inner.width as f64 / scale, inner.height as f64 / scale))
            }
            _ => None,
        }
    });
    let bounds = layout::clamp_embedded_bounds((x, y, width, height), window);
    // Stage 12: only a visible report updates the stored rect. The
    // old code stored the dashboard placeholder rect (280,0,900,760),
    // so the next open could place the pane at a stale size/position
    // until the layout effect caught up — visible as overlap.
    if visible {
        *data.embedded_bounds.lock().unwrap() = bounds;
    }
    data.embedded_visible
        .store(visible, std::sync::atomic::Ordering::SeqCst);
    let current = data.current_account.lock().unwrap().clone();
    let ids: Vec<String> = data.store.lock().unwrap().data.accounts.iter().map(|a| a.id.clone()).collect();
    // v0.10.2: a first-load pane stays hidden behind the skeleton
    // until reveal; layout reports (page switch, overlay close) must
    // not unhide it early.
    let current_pending = current.as_deref()
        .map(|cur| data.reveal_gate.lock().unwrap().is_pending(cur))
        .unwrap_or(false);
    // Show the current pane before hiding the rest (anti-flicker).
    if visible && !current_pending {
        if let Some(cur) = current.as_deref() {
            if let Some(view) = app.get_webview(&embed_label(cur)) {
                apply_bounds_if_changed(&data, &view, cur, bounds);
                let _ = view.show();
            }
        }
    }
    for id in ids {
        if visible && !current_pending && current.as_deref() == Some(id.as_str()) {
            continue;
        }
        if let Some(view) = app.get_webview(&embed_label(&id)) {
            let _ = view.hide();
        }
    }
    Ok(())
}

/// Stage 8: open every account one by one (staggered so WebView2 windows
/// don't all spin up in the same instant). Already-open windows are just
/// focused. Runs on a background thread; state updates as each opens.
fn open_all_accounts(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let ids: Vec<String> = match app.try_state::<AppData>() {
            Some(data) => data.store.lock().unwrap().data.accounts.iter().map(|a| a.id.clone()).collect(),
            None => return,
        };
        for id in ids {
            if let Some(data) = app.try_state::<AppData>() {
                let _ = open_account_dispatch(&app, &data, &id);
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
        }
    });
}

fn close_all_accounts(app: &AppHandle, data: &AppData) {
    let ids: Vec<String> = data.store.lock().unwrap().data.accounts.iter().map(|a| a.id.clone()).collect();
    for id in &ids {
        clear_page_error(data, id);
        data.reveal_gate.lock().unwrap().cancel(id);
        if let Some(win) = app.get_webview_window(&window_label(id)) {
            let _ = win.close();
        }
        if let Some(view) = app.get_webview(&embed_label(id)) {
            let _ = view.close();
        }
    }
    // Explicit close-all is user intent: don't restore these next launch.
    let _ = data.store.lock().unwrap().set_last_open(Vec::new());
    emit_state(app, data);
}

#[tauri::command]
// Async: creates account windows (see open_account, wry#583).
async fn open_all(app: AppHandle, data: State<'_, AppData>) -> Result<AppState, String> {
    open_all_accounts(&app);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn close_all(app: AppHandle, data: State<AppData>) -> Result<AppState, String> {
    close_all_accounts(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn reset_profile(app: AppHandle, data: State<AppData>, id: String) -> Result<AppState, String> {
    if is_running(&app, &id) {
        return Err("该账号正在运行，请先关闭再重置".into());
    }
    data.store.lock().unwrap().find(&id)?;
    remove_profile_dir(&store::profile_dir(&data.data_dir, &id)?)
        .map_err(|e| e.replace("删除登录环境失败", "重置登录环境失败"))?;
    remove_profile_dir(&store::external_profile_dir(&data.data_dir, &id)?)
        .map_err(|e| e.replace("删除登录环境失败", "重置登录环境失败"))?;
    Ok(snapshot(&app, &data))
}

#[tauri::command]
// Async: may create the floating window (see open_account, wry#583).
async fn update_settings(app: AppHandle, data: State<'_, AppData>, mut settings: Settings) -> Result<AppState, String> {
    settings.low_quota_threshold = settings.low_quota_threshold.clamp(0.0, 100.0);
    settings.floating_opacity = if settings.floating_opacity.is_finite() {
        settings.floating_opacity.clamp(0.4, 1.0)
    } else { 1.0 };
    settings.quota_refresh_minutes = settings.quota_refresh_minutes.clamp(5, 1440);
    if !matches!(settings.theme.as_str(), "light" | "dark" | "system") {
        settings.theme = "light".into();
    }
    // Stage 8: customizable shortcuts, validated incl. internal conflicts.
    settings.shortcuts = shortcuts::validate_shortcuts(&settings.shortcuts)?;
    // P2-4: an update repo, when set, must be a plain owner/repo slug.
    settings.update_repo = settings.update_repo.trim().to_string();
    if !settings.update_repo.is_empty() {
        settings.update_repo = update::validate_repo(&settings.update_repo)?;
    }
    // v0.10.2: only run the side effects whose inputs changed.
    // Slider drags previously re-registered all global shortcuts,
    // re-applied the floating window and rewrote the file on every
    // tick — concurrent invokes raced and surfaced errors.
    let (effects, push_config) = {
        let mut store = data.store.lock().unwrap();
        // Autostart has its own command (registry is the source of truth);
        // never let a settings payload silently flip the stored preference.
        settings.autostart = store.data.settings.autostart;
        let effects = store::settings_effects(&store.data.settings, &settings);
        // v0.12: inject-relevant changes are pushed into already-open
        // account windows below, not just applied to future windows.
        let push_config = store.data.settings.quota_auto_read != settings.quota_auto_read
            || store.data.settings.shortcuts != settings.shortcuts;
        if effects.save {
            store.data.settings = settings;
            store.save()?;
        }
        (effects, push_config)
    };
    if effects.apply_floating {
        apply_floating_window(&app, data.store.lock().unwrap().data.settings.floating_window, false)?;
    }
    if effects.register_shortcuts {
        register_global_shortcuts(&app);
    }
    if effects.evaluate_low_quota {
        evaluate_low_quota(&app, &data);
    }
    if push_config {
        push_inject_config(&app, &data);
    }
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

/// v0.12: push live inject settings (auto-read, shortcuts) into
/// every open account window via `__mmApplyConfig`. Pages injected
/// before this existed simply lack the function and ignore the eval.
fn push_inject_config(app: &AppHandle, data: &AppData) {
    let (settings, ids) = {
        let store = data.store.lock().unwrap();
        (
            store.data.settings.clone(),
            store.data.accounts.iter().map(|a| a.id.clone()).collect::<Vec<_>>(),
        )
    };
    let cfg = serde_json::json!({
        "autoRead": settings.quota_auto_read,
        "shortcuts": {
            "switchModifier": settings.shortcuts.switch_modifier,
            "previous": settings.shortcuts.previous,
            "palette": settings.shortcuts.palette,
        },
    });
    for id in ids {
        if is_running(app, &id) {
            let app2 = app.clone();
            let cfg2 = cfg.clone();
            std::thread::spawn(move || {
                if let Some(data) = app2.try_state::<AppData>() {
                    if ensure_injected(&app2, &data, &id) {
                        let _ = eval_account(
                            &app2,
                            &id,
                            &format!(
                                "window.__mmApplyConfig && window.__mmApplyConfig({cfg2});"
                            ),
                        );
                    }
                }
            });
        }
    }
}

/// Create/show or close the floating quota mini window (P2-1): frameless,
/// always on top, ~260x320, same frontend entry (label decides the view).
/// Idempotent; `focus` only for explicit user toggles.
fn apply_floating_window(app: &AppHandle, enabled: bool, focus: bool) -> Result<(), String> {
    if !enabled {
        if let Some(win) = app.get_webview_window(FLOATING_LABEL) {
            win.close().map_err(|e| e.to_string())?;
        }
        return Ok(());
    }
    if let Some(win) = app.get_webview_window(FLOATING_LABEL) {
        let _ = win.show();
        let _ = win.unminimize();
        if focus {
            let _ = win.set_focus();
        }
        return Ok(());
    }
    let (collapsed, saved_pos) = app
        .try_state::<AppData>()
        .map(|d| {
            let st = &d.store.lock().unwrap().data.settings;
            (st.floating_collapsed, (st.floating_x, st.floating_y))
        })
        .unwrap_or((false, (None, None)));
    let mut builder = WebviewWindowBuilder::new(
        app,
        FLOATING_LABEL,
        WebviewUrl::App("index.html".into()),
    )
    .title("MultipleMuse · 切换账号")
    .inner_size(if collapsed { 200.0 } else { 260.0 }, if collapsed { 44.0 } else { 320.0 })
    .min_inner_size(160.0, 40.0)
    .decorations(false)
    .transparent(true)
    .visible(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(true);
    // Restore the persisted position (stage 7); otherwise start near the
    // bottom-right of the primary monitor when we can tell.
    if let (Some(x), Some(y)) = saved_pos {
        builder = builder.position(x, y);
    } else if let Some(main) = app.get_webview_window("main") {
        if let Ok(Some(monitor)) = main.primary_monitor() {
            let size = monitor.size();
            let scale = monitor.scale_factor();
            let x = size.width as f64 / scale - 260.0 - 24.0;
            let y = size.height as f64 / scale - 320.0 - 64.0;
            if x > 0.0 && y > 0.0 {
                builder = builder.position(x, y);
            }
        }
    }
    builder.build().map_err(|e| format!("打开悬浮配额小窗失败：{e}"))?;
    // v0.12.1: created hidden; frontend shows after first paint.
    // Timeout fallback so it can never stay invisible.
    let handle = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if let Some(win) = handle.get_webview_window(FLOATING_LABEL) {
            if !win.is_visible().unwrap_or(false) {
                let _ = win.show();
            }
        }
    });
    Ok(())
}

/// Persist + apply the floating-window toggle (settings page, the mini
/// window's own close button, and the tray menu all funnel here).
fn set_floating_enabled(app: &AppHandle, data: &AppData, enabled: bool) -> Result<(), String> {
    apply_floating_window(app, enabled, true)?;
    {
        let mut store = data.store.lock().unwrap();
        store.data.settings.floating_window = enabled;
        store.save()?;
    }
    emit_state(app, data);
    Ok(())
}

#[tauri::command]
// Async: may create the floating window (see open_account, wry#583).
async fn set_floating_window(app: AppHandle, data: State<'_, AppData>, enabled: bool) -> Result<AppState, String> {
    set_floating_enabled(&app, &data, enabled)?;
    Ok(snapshot(&app, &data))
}

/// Stage 7: collapse the floating switcher to a mini bar / expand it back.
/// Size changes here; the frontend renders the bar from the same setting.
#[tauri::command]
fn set_floating_collapsed(app: AppHandle, data: State<AppData>, collapsed: bool) -> Result<AppState, String> {
    {
        let mut store = data.store.lock().unwrap();
        store.data.settings.floating_collapsed = collapsed;
        store.save()?;
    }
    if let Some(win) = app.get_webview_window(FLOATING_LABEL) {
        let (w, h) = if collapsed { (200.0, 44.0) } else { (260.0, 320.0) };
        let _ = win.set_size(tauri::LogicalSize::new(w, h));
    }
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

/// P2-4: check the configured GitHub repo's latest release. Unconfigured
/// (empty repo, the default) returns an explicit "未配置更新渠道" status
/// without any network request; never auto-downloads or installs.
#[tauri::command]
async fn check_update(data: State<'_, AppData>) -> Result<update::UpdateStatus, String> {
    let repo = {
        data.store.lock().unwrap().data.settings.update_repo.clone()
    };
    update::check_update(&repo, env!("CARGO_PKG_VERSION")).await
}

/// P1-2: fire a system notification when an account's quota drops below
/// the user threshold — once per account per quota cycle. The dashboard
/// banner is rendered by the frontend from the same data.
fn evaluate_low_quota(app: &AppHandle, data: &AppData) {
    let (threshold, enabled, entries) = {
        let store = data.store.lock().unwrap();
        let latest = store.latest_quotas();
        let entries: Vec<(String, String, quota::QuotaRecord)> = store
            .data
            .accounts
            .iter()
            .filter_map(|a| latest.get(&a.id).map(|q| (a.id.clone(), a.name.clone(), q.clone())))
            .collect();
        (
            store.data.settings.low_quota_threshold,
            store.data.settings.low_quota_notify,
            entries,
        )
    };
    let mut notified = data.notified_cycles.lock().unwrap();
    for (id, name, record) in entries {
        if quota::should_notify(notified.get(&id).map(|s| s.as_str()), &record, threshold, enabled) {
            let percent = record.remaining_percent.unwrap_or(0.0);
            let _ = app
                .notification()
                .builder()
                .title("MultipleMuse 配额低量提醒")
                .body(format!(
                    "账号 {name} 周额度仅剩 {percent:.0}%（阈值 {threshold:.0}%）"
                ))
                .show();
            notified.insert(id, quota::cycle_key(&record));
        } else if matches!(record.remaining_percent, Some(p) if p >= threshold) {
            // Recovered: a later drop may notify again.
            notified.remove(&id);
        }
    }
}

fn note_focus(data: &AppData, id: &str) {
    let mut current = data.current_account.lock().unwrap();
    if current.as_deref() != Some(id) {
        *data.previous_account.lock().unwrap() = current.take();
        *current = Some(id.to_string());
    }
}

/// One entry of the injected script's sequence-numbered signal
/// queue (`window.__mmSignals`).
#[derive(Debug, Clone, serde::Deserialize)]
struct PageSignal {
    seq: u64,
    msg: String,
    /// Owning account stamped by the injected script (v0.12.1).
    /// Absent only from a pre-v0.12.1 page still in flight.
    #[serde(default)]
    acct: Option<String>,
}

/// Anti-cross-account check: a signal is only trusted for the
/// account whose surface the poller read it from. A stamped signal
/// naming a different account is dropped; quota signals without a
/// stamp (old page) are dropped too — reinjection self-heals them.
fn signal_trusted(account_id: &str, signal: &PageSignal) -> bool {
    match &signal.acct {
        Some(acct) => acct == account_id,
        None => !signal.msg.starts_with("MMQUOTA") && signal.msg != "MMERROR",
    }
}

/// Register a new poller generation for an account, superseding any
/// previous poller for the same account.
fn next_poller_generation(
    map: &mut std::collections::HashMap<String, u64>,
    account_id: &str,
) -> u64 {
    let generation = map.entry(account_id.to_string()).or_insert(0);
    *generation += 1;
    *generation
}

/// De-duplicate a polled signal batch by sequence number. A full
/// page reload restarts seq from 1 in a fresh document: a batch
/// whose max seq went backwards (or repeats the last seq with a
/// different message) is a new document, not duplicates.
fn filter_new_signals(
    last_seq: u64,
    last_msg: &str,
    mut batch: Vec<PageSignal>,
) -> (Vec<PageSignal>, u64, String) {
    batch.sort_by_key(|s| s.seq);
    let max_seq = batch.iter().map(|s| s.seq).max().unwrap_or(0);
    let document_reset = !batch.is_empty()
        && (max_seq < last_seq
            || (max_seq == last_seq
                && batch.iter().any(|s| s.seq == last_seq && s.msg != last_msg)));
    let floor = if document_reset { 0 } else { last_seq };
    let mut fresh: Vec<PageSignal> = Vec::new();
    for signal in batch {
        if signal.seq > floor && !fresh.iter().any(|s: &PageSignal| s.seq == signal.seq) {
            fresh.push(signal);
        }
    }
    match fresh.last() {
        Some(last) => {
            let (seq, msg) = (last.seq, last.msg.clone());
            (fresh, seq, msg)
        }
        None => (fresh, last_seq, last_msg.to_string()),
    }
}


/// Poll an account surface's signal queue for MMKEY/MMQUOTA/etc.
/// signals from the injected script (remote windows have no Tauri
/// IPC). v0.12: the whole sequence-numbered queue is drained and
/// de-duplicated per poller generation; quota text no longer
/// travels through document.title, and a superseded poller (new
/// surface for the same account) exits without consuming.
fn spawn_signal_poller(app: AppHandle, account_id: String) {
    let generation = app
        .try_state::<AppData>()
        .map(|data| {
            next_poller_generation(
                &mut data.poller_generations.lock().unwrap(),
                &account_id,
            )
        })
        .unwrap_or(0);
    std::thread::spawn(move || {
        let is_current = |app: &AppHandle| -> bool {
            generation == 0
                || app
                    .try_state::<AppData>()
                    .map(|data| {
                        data.poller_generations.lock().unwrap().get(&account_id)
                            == Some(&generation)
                    })
                    .unwrap_or(false)
        };
        let mut polls: u64 = 0;
        let mut last_seq: u64 = 0;
        let mut last_msg = String::new();
        loop {
            polls += 1;
            // 300ms while startup signals are likely, 800ms for the
            // first minutes, then 3s — queue polling is IPC per
            // account window, forever. Global shortcuts remain the
            // primary switch path, so the slower tail costs nothing
            // user-visible except injected-shortcut latency.
            let wait = if polls <= 40 { 300 } else if polls <= 400 { 800 } else { 3000 };
            std::thread::sleep(std::time::Duration::from_millis(wait));
            if !is_current(&app) {
                break;
            }
            // Surface: pop-out window or embedded pane. Neither = closed.
            let win = app.get_webview_window(&window_label(&account_id));
            let embed = app.get_webview(&embed_label(&account_id));
            if win.is_none() && embed.is_none() {
                break;
            }
            let read_expr = "(window.__mmSignals||[])";
            let batch = {
                let (tx, rx) = std::sync::mpsc::channel::<String>();
                let sent = if let Some(w) = &win {
                    w.eval_with_callback(read_expr, move |result| {
                        let _ = tx.send(result);
                    })
                } else {
                    embed.as_ref().unwrap().eval_with_callback(read_expr, move |result| {
                        let _ = tx.send(result);
                    })
                };
                if sent.is_err() {
                    continue;
                }
                match rx.recv_timeout(std::time::Duration::from_millis(600)) {
                    Ok(json) => serde_json::from_str::<Vec<PageSignal>>(&json)
                        .unwrap_or_default(),
                    Err(_) => continue,
                }
            };
            if batch.is_empty() {
                continue;
            }
            // Superseded while reading: the new surface's poller
            // owns consumption now; do not process or prune.
            if !is_current(&app) {
                break;
            }
            let max_seq = batch.iter().map(|s| s.seq).max().unwrap_or(0);
            let (fresh, new_last_seq, new_last_msg) =
                filter_new_signals(last_seq, &last_msg, batch);
            last_seq = new_last_seq;
            last_msg = new_last_msg;
            // Eval on the surface that reported, so a quota ack or
            // queue prune can never land on a replacement surface.
            let eval_surface = |js: &str| {
                if let Some(w) = &win {
                    let _ = w.eval(js);
                } else if let Some(v) = &embed {
                    let _ = v.eval(js);
                }
            };
            for signal in fresh {
                if signal_trusted(&account_id, &signal) {
                    handle_page_signal(&app, &account_id, &signal.msg, &eval_surface);
                } else {
                    eprintln!(
                        "[MultipleMuse] dropped signal for account {account_id}: stamped {:?}",
                        signal.acct
                    );
                }
            }
            eval_surface(&format!(
                "window.__mmAckSignals && window.__mmAckSignals({max_seq});"
            ));
        }
    });
}

/// Handle one signal from an account page. `eval_surface` evaluates
/// JS on the reporting surface (quota ack).
/// Parse "#rrggbb" from the MMREADY signal into a webview colour.
fn parse_hex_color(s: &str) -> Option<tauri::webview::Color> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some(tauri::webview::Color(
        (v >> 16) as u8,
        (v >> 8) as u8,
        v as u8,
        255,
    ))
}

fn handle_page_signal(
    app: &AppHandle,
    account_id: &str,
    msg: &str,
    eval_surface: &dyn Fn(&str),
) {
    if msg == "MMREADY" || msg.starts_with("MMREADY:") {
        // Injected content-ready signal (real page content painted,
        // see inject.rs). The page's own background colour rides
        // along so the surface background matches the page, not
        // just the app theme, at the moment of reveal.
        if let Some(data) = app.try_state::<AppData>() {
            if let Some(color) = msg.strip_prefix("MMREADY:").and_then(parse_hex_color) {
                if let Some(view) = app.get_webview(&embed_label(account_id)) {
                    let _ = view.set_background_color(Some(color));
                }
                if let Some(win) = app.get_webview_window(&window_label(account_id)) {
                    let _ = win.set_background_color(Some(color));
                }
            }
            reveal_account(app, &data, account_id, reveal::RevealSignal::ContentReady);
        }
    } else if msg == "MMERROR" {
        if let Some(data) = app.try_state::<AppData>() {
            on_page_error(app, &data, account_id);
        }
    } else if msg == "MMPAGEOK" {
        if let Some(data) = app.try_state::<AppData>() {
            // Normal page rendered: episode over, retries reset.
            if data.page_errors.lock().unwrap().remove(account_id).is_some() {
                data.page_reload_pending.lock().unwrap().remove(account_id);
                emit_state(app, &data);
            }
        }
    } else if let Some(key) = msg.strip_prefix("MMKEY:") {
        if let Some(data) = app.try_state::<AppData>() {
            if key == "reload" {
                let _ = reload_account_page(app, &data, account_id);
            } else if key == "palette" {
                show_main(app);
                let _ = app.emit_to("main", "open-command-palette", ());
            } else if key == "prev" || key == "next" {
                let target = {
                    let store = data.store.lock().unwrap();
                    let ids: Vec<String> =
                        store.data.accounts.iter().map(|a| a.id.clone()).collect();
                    let cur = data.current_account.lock().unwrap().clone();
                    let pos = cur.as_ref().and_then(|c| ids.iter().position(|i| i == c));
                    match (key, pos, ids.is_empty()) {
                        (_, _, true) => None,
                        ("prev", Some(i), _) => {
                            Some(ids[(i + ids.len() - 1) % ids.len()].clone())
                        }
                        ("next", Some(i), _) => Some(ids[(i + 1) % ids.len()].clone()),
                        _ => data.previous_account.lock().unwrap().clone(),
                    }
                };
                if let Some(target_id) = target {
                    let _ = open_account_dispatch(app, &data, &target_id);
                }
            } else if let Ok(n) = key.parse::<usize>() {
                let target = data
                    .store
                    .lock()
                    .unwrap()
                    .data
                    .accounts
                    .get(n.saturating_sub(1))
                    .map(|a| a.id.clone());
                if let Some(target_id) = target {
                    let _ = open_account_dispatch(app, &data, &target_id);
                }
            }
        }
    } else if let Some(flag) = msg.strip_prefix("MMUNREAD:") {
        // v0.12.3: flag is the unread count (title "(n)"; badge-only
        // signal = 1; 0 = none). Legacy pages sent 1/0, same parse.
        if let Some(data) = app.try_state::<AppData>() {
            let count: u32 = flag.trim().parse().unwrap_or(0);
            let viewing = is_viewing_account(app, &data, account_id);
            let (enabled, account_name) = {
                let store = data.store.lock().unwrap();
                (
                    store.data.settings.new_message_notify,
                    store.find(account_id).map(|a| a.name.clone())
                        .unwrap_or_else(|_| account_id.to_string()),
                )
            };
            let remind = data.unread_tracker.lock().unwrap().observe(
                account_id, count, store::now_ms(), enabled, viewing,
            );
            let changed = {
                let mut unread = data.unread.lock().unwrap();
                if count > 0 && !viewing {
                    unread.insert(account_id.to_string())
                } else if count == 0 {
                    unread.remove(account_id)
                } else {
                    false
                }
            };
            if remind {
                // System notification (name + count only). The id is
                // stable per account; the click handler registered in
                // setup maps it back and opens the account.
                let nid = unread_notify::notification_id(account_id);
                data.notification_targets.lock().unwrap()
                    .insert(nid, account_id.to_string());
                let _ = app.notification().builder()
                    .id(nid)
                    .title("MultipleMuse")
                    .body(unread_notify::notification_body(&account_name, count))
                    .extra("accountId", account_id.to_string())
                    .show();
                // In-app banner (+ optional sound) in main/floating.
                let alert = NewMessageAlert {
                    account_id: account_id.to_string(),
                    account_name,
                    count,
                };
                let _ = app.emit_to("main", "new-message", alert.clone());
                let _ = app.emit_to(FLOATING_LABEL, "new-message", alert);
            }
            if changed || remind {
                emit_state(app, &data);
            }
        }
    } else if let Some(encoded) = msg.strip_prefix("MMDL:") {
        // Chat-attachment download from the injected script
        // (blob:/data: click or showSaveFilePicker). Metadata only;
        // bytes are pulled chunk by chunk by the saver thread.
        if let Some(meta) = percent_decode(encoded)
            .and_then(|json| serde_json::from_str::<AttachmentDownload>(&json).ok())
        {
            save_attachment_download(app, account_id, meta);
        } else {
            eprintln!("[MultipleMuse] bad MMDL signal account={account_id}");
        }
    } else if let Some(encoded) = msg.strip_prefix("MMDLERR:") {
        // Attachment download failed in the page (fetch error, too
        // large, ...): record + notify instead of silence.
        if let Some(data) = app.try_state::<AppData>() {
            let detail = percent_decode(encoded)
                .unwrap_or_else(|| "附件下载失败，请重试".to_string());
            let account_name = data
                .store
                .lock()
                .unwrap()
                .find(account_id)
                .map(|a| a.name.clone())
                .unwrap_or_else(|_| account_id.to_string());
            note_download(app, &data, downloads::DownloadRecord {
                id: uuid::Uuid::new_v4().to_string(),
                account_id: account_id.to_string(),
                account_name: account_name.clone(),
                file_name: "附件".into(),
                path: String::new(),
                status: "failed".into(),
                detail: detail.clone(),
                updated_at: store::now_ms(),
            });
            let _ = app.notification().builder()
                .title("MultipleMuse 下载失败")
                .body(format!("{account_name}：{detail}"))
                .show();
        }
    } else if let Some(reason) = msg.strip_prefix("MMQUOTAERR:") {
        if let Some(data) = app.try_state::<AppData>() {
            // Always stamp the attempt time and emit, even when the
            // reason is unchanged — otherwise a manual refresh click
            // looks like it did nothing. (Legacy pages may still
            // report api-no-hit; new scans never produce it.)
            data.quota_status.lock().unwrap().insert(
                account_id.to_string(),
                format!("{reason}@{}", store::now_ms()),
            );
            emit_state(app, &data);
        }
    } else if let Some(encoded) = msg.strip_prefix("MMQUOTA:") {
        // Signal form: MMQUOTA:page:<urlencoded text>
        // ("api" kept only so a pre-v0.12 page still in flight
        // resolves instead of hanging until the watchdog.)
        let (source, encoded) = match encoded.split_once(':') {
            Some(("api", rest)) => ("auto-api", rest),
            Some(("page", rest)) => ("auto-page", rest),
            _ => ("auto", encoded),
        };
        let Some(data) = app.try_state::<AppData>() else { return };
        let (own_name, other_names) = {
            let store = data.store.lock().unwrap();
            let own = store
                .data
                .accounts
                .iter()
                .find(|a| a.id == account_id)
                .map(|a| a.name.clone())
                .unwrap_or_default();
            let others = store
                .data
                .accounts
                .iter()
                .filter(|a| a.id != account_id)
                .map(|a| a.name.clone())
                .collect::<Vec<_>>();
            (own, others)
        };
        let parsed = percent_decode(encoded).and_then(|text| {
            // v0.12.1 anti-cross-account: text naming another account
            // (relay messages in this page) must never be recorded
            // under this account.
            let (filtered, _dropped) =
                quota::filter_foreign_quota_lines(&text, &own_name, &other_names);
            quota::parse_quota_text(&filtered, source, store::now_ms())
        });
        let Some(record) = parsed else {
            // Quota-ish lines but no complete statement: resolve the
            // refresh feedback, and ack false so quotaDone stays
            // unset and focus/visibility may rescan.
            data.quota_status.lock().unwrap().insert(
                account_id.to_string(),
                format!("no-complete-statement@{}", store::now_ms()),
            );
            eval_surface("window.__mmQuotaAck && window.__mmQuotaAck(false);");
            emit_state(app, &data);
            return;
        };
        // Plausibility guard: a sudden huge drop / unexplained rise
        // is held for one confirming reading. The suspect carries
        // value + reset + time; ack false lets a rescan confirm it.
        let new_pct = record.remaining_percent.unwrap_or(f64::NAN);
        let decision = {
            let store = data.store.lock().unwrap();
            let prev = store.latest_quotas().get(account_id).cloned();
            let pending = data
                .quota_suspects
                .lock()
                .unwrap()
                .get(account_id)
                .cloned();
            quota::decide_auto_reading(
                prev.as_ref(),
                pending.as_ref(),
                new_pct,
                record.reset_text.as_deref(),
                record.updated_at,
            )
        };
        if decision == quota::AutoDecision::HoldForConfirmation {
            data.quota_suspects.lock().unwrap().insert(
                account_id.to_string(),
                quota::Suspect {
                    remaining_percent: new_pct,
                    reset_text: record.reset_text.clone(),
                    held_at_ms: store::now_ms(),
                },
            );
            data.quota_status.lock().unwrap().insert(
                account_id.to_string(),
                format!("suspect@{}", store::now_ms()),
            );
            eval_surface("window.__mmQuotaAck && window.__mmQuotaAck(false);");
            emit_state(app, &data);
        } else {
            data.quota_suspects.lock().unwrap().remove(account_id);
            data.quota_status.lock().unwrap().insert(
                account_id.to_string(),
                format!("ok@{}", store::now_ms()),
            );
            {
                let mut store = data.store.lock().unwrap();
                let _ = store.record_quota(account_id, record);
            }
            eval_surface("window.__mmQuotaAck && window.__mmQuotaAck(true);");
            evaluate_low_quota(app, &data);
            emit_state(app, &data);
        }
    }
}


/// Drop any error-retry state for an account (close/delete/clear).
fn clear_page_error(data: &AppData, id: &str) {
    data.page_errors.lock().unwrap().remove(id);
    data.page_reload_pending.lock().unwrap().remove(id);
}

/// Reload one account page in place (same profile, login kept).
/// Manual refresh also resets the auto-retry episode, so a page
/// that errors again gets a fresh set of retries.
fn reload_account_page(app: &AppHandle, data: &AppData, id: &str) -> Result<(), String> {
    if !is_running(app, id) {
        return Err("请先打开该账号，再刷新页面".into());
    }
    clear_page_error(data, id);
    eval_account(app, id, "location.reload();")?;
    emit_state(app, data);
    Ok(())
}

/// v0.12.3: account page refresh button / Ctrl+R / F5.
#[tauri::command]
fn reload_account(app: AppHandle, data: State<AppData>, id: String) -> Result<AppState, String> {
    reload_account_page(&app, &data, &id)?;
    Ok(snapshot(&app, &data))
}

/// MMERROR from the injected script: schedule a backoff reload
/// (3s/8s/20s, max 3), then give up visibly. The scheduled thread
/// re-checks state before firing, so a manual refresh, account
/// close, or recovery in the meantime cancels it implicitly.
fn on_page_error(app: &AppHandle, data: &AppData, account_id: &str) {
    let pending = data.page_reload_pending.lock().unwrap().contains(account_id);
    let (next, action) = {
        let mut errors = data.page_errors.lock().unwrap();
        let (next, action) = page_error::on_error(
            errors.get(account_id), pending, store::now_ms());
        errors.insert(account_id.to_string(), next.clone());
        (next, action)
    };
    eprintln!(
        "[MultipleMuse] page error account={account_id} attempt={} status={}",
        next.attempts, next.status
    );
    emit_state(app, data);
    if let page_error::ErrorAction::Retry { attempt, delay_secs } = action {
        data.page_reload_pending.lock().unwrap().insert(account_id.to_string());
        let app = app.clone();
        let id = account_id.to_string();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(delay_secs));
            let Some(data) = app.try_state::<AppData>() else { return };
            data.page_reload_pending.lock().unwrap().remove(&id);
            // Fire only if this exact retry is still the live state
            // (not cleared by recovery/manual refresh/close) and the
            // account surface still exists.
            let live = data.page_errors.lock().unwrap().get(&id)
                .map(|st| st.status == "retrying" && st.attempts == attempt)
                .unwrap_or(false);
            if live && is_running(&app, &id) {
                let _ = eval_account(&app, &id, "location.reload();");
            }
        });
    }
}

/// v0.12.3: clear ALL local data (settings danger zone). Closes
/// every account surface, deletes every profile (embedded +
/// external), and resets the store to defaults (theme/language
/// kept so the shell does not flip under the user). Irreversible;
/// the frontend double-confirms. Any profile that cannot be
/// deleted aborts before the store is touched, so records never
/// point at half-deleted state silently — the error names it.
#[tauri::command]
async fn clear_all_data(app: AppHandle, data: State<'_, AppData>) -> Result<AppState, String> {
    let ids: Vec<String> = data.store.lock().unwrap().data.accounts
        .iter().map(|a| a.id.clone()).collect();
    for id in &ids {
        clear_page_error(&data, id);
        data.reveal_gate.lock().unwrap().cancel(id);
        if let Some(win) = app.get_webview_window(&window_label(id)) {
            let _ = win.close();
        }
        if let Some(view) = app.get_webview(&embed_label(id)) {
            let _ = view.close();
        }
    }
    for _ in 0..50 {
        if ids.iter().all(|id| !is_running(&app, id)) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    if ids.iter().any(|id| is_running(&app, id)) {
        return Err("仍有账号窗口未关闭，未清除数据。请手动关闭后重试".into());
    }
    for id in &ids {
        remove_profile_dir(&store::profile_dir(&data.data_dir, id)?)?;
        remove_profile_dir(&store::external_profile_dir(&data.data_dir, id)?)?;
    }
    {
        let mut store = data.store.lock().unwrap();
        let theme = store.data.settings.theme.clone();
        let language = store.data.settings.language.clone();
        store.data = store::StoreData::default();
        store.data.settings.theme = theme;
        store.data.settings.language = language;
        store.save()?;
    }
    data.unread.lock().unwrap().clear();
    data.unread_tracker.lock().unwrap().clear_all();
    data.notification_targets.lock().unwrap().clear();
    data.quota_status.lock().unwrap().clear();
    data.quota_suspects.lock().unwrap().clear();
    data.page_errors.lock().unwrap().clear();
    data.page_reload_pending.lock().unwrap().clear();
    *data.current_account.lock().unwrap() = None;
    *data.previous_account.lock().unwrap() = None;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

#[tauri::command]
// Async: may create an account window (see open_account, wry#583).
async fn focus_account_index(app: AppHandle, data: State<'_, AppData>, index: usize) -> Result<AppState, String> {
    let target = data
        .store
        .lock()
        .unwrap()
        .data
        .accounts
        .get(index)
        .map(|a| a.id.clone())
        .ok_or_else(|| "该位置没有账号".to_string())?;
    open_account_dispatch(&app, &data, &target)?;
    Ok(snapshot(&app, &data))
}

#[tauri::command]
// Async: may create an account window (see open_account, wry#583).
async fn focus_previous_account(app: AppHandle, data: State<'_, AppData>) -> Result<AppState, String> {
    let prev = data.previous_account.lock().unwrap().clone();
    if let Some(prev_id) = prev {
        open_account_dispatch(&app, &data, &prev_id)?;
    }
    Ok(snapshot(&app, &data))
}


/// Evaluate JS on an account surface and return its string result.
/// None = surface missing, eval failed, or no answer in time (a
/// hidden pane's timers can be throttled, hence generous timeouts).
fn eval_status(app: &AppHandle, id: &str, expr: &str, timeout_ms: u64) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let sent = if let Some(win) = app.get_webview_window(&window_label(id)) {
        win.eval_with_callback(expr, move |r| {
            let _ = tx.send(r);
        })
    } else if let Some(view) = app.get_webview(&embed_label(id)) {
        view.eval_with_callback(expr, move |r| {
            let _ = tx.send(r);
        })
    } else {
        return None;
    };
    if sent.is_err() {
        return None;
    }
    rx.recv_timeout(std::time::Duration::from_millis(timeout_ms))
        .ok()
        .and_then(|r| serde_json::from_str::<String>(&r).ok())
}

/// Classify a forced-scan status answer.
#[derive(Debug, PartialEq)]
enum ScanAttempt {
    Started,
    Missing,
    Failed,
}

fn classify_scan_status(status: &str) -> ScanAttempt {
    match status {
        "reported" | "busy" | "no-percent-on-page" | "hidden" | "not-logged-in"
        | "scan-error" | "true" => ScanAttempt::Started,
        "missing" | "" => ScanAttempt::Missing,
        _ => ScanAttempt::Failed,
    }
}

/// Self-heal (v0.12.1): if the injected script is missing or stale
/// on an account surface (lost across a redirect, old page from
/// before an update, eval raced page load), re-inject the full
/// script — idempotent via its version guard + cleanup — and verify
/// with the single-source probe. Returns true when the current
/// script is confirmed running.
fn ensure_injected(app: &AppHandle, data: &AppData, id: &str) -> bool {
    if eval_status(app, id, &inject::probe_expr(), 2500).as_deref()
        == Some(inject::INJECT_VERSION)
    {
        return true;
    }
    let settings = data.store.lock().unwrap().data.settings.clone();
    let dark = resolved_dark(data, &settings);
    let script = inject::account_window_script(&inject::InjectConfig {
        account_id: id,
        quota_auto_read: settings.quota_auto_read,
        shortcuts: &settings.shortcuts,
        dark,
    });
    if eval_account(app, id, &script).is_err() {
        return false;
    }
    for _ in 0..3 {
        std::thread::sleep(std::time::Duration::from_millis(400));
        if eval_status(app, id, &inject::probe_expr(), 2500).as_deref()
            == Some(inject::INJECT_VERSION)
        {
            return true;
        }
    }
    false
}

/// Ensure injection, then run a scan expression. Used by hourly
/// refresh and foreground rescan so auto paths self-heal instead
/// of silently no-oping on a missing script.
fn scan_with_self_heal(app: &AppHandle, data: &AppData, id: &str, expr: &str) {
    if ensure_injected(app, data, id) {
        let _ = eval_account(app, id, expr);
    }
}

/// v0.10.2: host-initiated forced scan with visible feedback.
/// Sets quota_status to refreshing@<attempt ms> and emits BEFORE
/// eval, verifies the injected scanner actually exists (a silent
/// `window.__mmScanQuota && ...` no-op was part of "点刷新没反应"),
/// and arms a watchdog so a lost signal resolves to scan-error
/// instead of leaving the button spinning forever. The scan itself
/// runs in the (possibly hidden) pane via eval — dashboard view
/// does not block it; results arrive through the signal poller.
fn trigger_quota_refresh(app: &AppHandle, data: &AppData, id: &str) -> Result<(), String> {
    let attempt = store::now_ms();
    data.quota_status.lock().unwrap()
        .insert(id.to_string(), format!("refreshing@{attempt}"));
    emit_state(app, data);
    // Eval with callback: the scanner returns a status string
    // ('reported' / 'busy' / failure reason / 'missing'). Manual
    // refresh passes manual=true, bypassing auto-read-off and the
    // force-scan minimum interval but never an in-flight scan.
    if !is_running(app, id) {
        data.quota_status.lock().unwrap()
            .insert(id.to_string(), format!("scan-error@{}", store::now_ms()));
        emit_state(app, data);
        return Err("请先打开该账号，再刷新配额".into());
    }
    // Scan; if the injected script is missing/stale, re-inject it
    // (idempotent) and retry once — self-heal instead of erroring.
    // The scan always targets this account's own surface, never the
    // currently visible page.
    let mut status = eval_status(app, id, inject::scan_expr(), 1500).unwrap_or_default();
    if classify_scan_status(&status) == ScanAttempt::Missing
        && ensure_injected(app, data, id)
    {
        status = eval_status(app, id, inject::scan_expr(), 1500).unwrap_or_default();
    }
    if classify_scan_status(&status) != ScanAttempt::Started {
        data.quota_status.lock().unwrap()
            .insert(id.to_string(), format!("scan-error@{}", store::now_ms()));
        emit_state(app, data);
        return Err("已自动重新注入仍未就绪：请切到该账号页等它加载完成后再刷新；若仍不行，关闭该账号后重新打开".into());
    }
    // Watchdog: no result signal within 20s -> scan-error, button frees.
    let app = app.clone();
    let id = id.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(10));
        if let Some(data) = app.try_state::<AppData>() {
            let mut status = data.quota_status.lock().unwrap();
            if status.get(&id).map(|v| v.as_str())
                == Some(format!("refreshing@{attempt}").as_str())
            {
                status.insert(id.clone(), format!("scan-error@{}", store::now_ms()));
                drop(status);
                emit_state(&app, &data);
            }
        }
    });
    Ok(())
}

/// v0.12.2: async + background thread. The sync version blocked
/// the main thread in eval_status (up to 2x1.5s, more with
/// re-injection) — clicking refresh froze the whole shell.
/// Result/failure arrives via quota_status + state-changed.
#[tauri::command]
async fn refresh_quota(app: AppHandle, data: State<'_, AppData>, id: String) -> Result<AppState, String> {
    if !is_running(&app, &id) {
        return Err("请先打开该账号，再刷新配额".into());
    }
    let handle = app.clone();
    std::thread::spawn(move || {
        if let Some(data) = handle.try_state::<AppData>() {
            let _ = trigger_quota_refresh(&handle, &data, &id);
        }
    });
    Ok(snapshot(&app, &data))
}

/// Stage 8: manual refresh of every open window's quota, immediate scan.
#[tauri::command]
async fn refresh_quota_all(app: AppHandle, data: State<'_, AppData>) -> Result<AppState, String> {
    let ids: Vec<String> = data.store.lock().unwrap().data.accounts.iter().map(|a| a.id.clone()).collect();
    let running: Vec<String> = ids.into_iter().filter(|id| is_running(&app, id)).collect();
    if running.is_empty() {
        return Err("没有已打开的账号窗口，请先打开账号再刷新配额".into());
    }
    // Sequential in one background thread: accounts never scan in
    // parallel, and the shell stays interactive throughout.
    let handle = app.clone();
    std::thread::spawn(move || {
        for id in &running {
            if let Some(data) = handle.try_state::<AppData>() {
                let _ = trigger_quota_refresh(&handle, &data, id);
            }
        }
    });
    Ok(snapshot(&app, &data))
}

/// Clear auto-read quotas (manual kept) so cross-recorded stock
/// values can be re-read cleanly per account.
#[tauri::command]
fn clear_auto_quotas(app: AppHandle, data: State<AppData>) -> Result<AppState, String> {
    {
        let mut store = data.store.lock().unwrap();
        store.clear_auto_quotas();
        store.save()?;
    }
    data.quota_suspects.lock().unwrap().clear();
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn set_quota_manual(
    app: AppHandle,
    data: State<AppData>,
    id: String,
    remaining_percent: Option<f64>,
    reset_text: Option<String>,
    extra_text: Option<String>,
) -> Result<AppState, String> {
    let record = quota::QuotaRecord::manual(
        remaining_percent,
        reset_text,
        extra_text,
        store::now_ms(),
    )?;
    data.store.lock().unwrap().record_quota(&id, record)?;
    after_manual_quota(&app, &data, &id);
    Ok(snapshot(&app, &data))
}

/// Manual quota entry side effects (v0.12): a held suspect is
/// cleared (the user's value is trusted) and the status resolves
/// to ok so a stale suspect/failure banner does not linger.
fn after_manual_quota(app: &AppHandle, data: &AppData, id: &str) {
    data.quota_suspects.lock().unwrap().remove(id);
    data.quota_status
        .lock()
        .unwrap()
        .insert(id.to_string(), format!("ok@{}", store::now_ms()));
    evaluate_low_quota(app, data);
    emit_state(app, data);
}

#[tauri::command]
fn import_quota_text(
    app: AppHandle,
    data: State<AppData>,
    id: String,
    text: String,
) -> Result<AppState, String> {
    let record = quota::parse_quota_text(&text, "manual", store::now_ms())
        .ok_or_else(|| "没能从这段文本里识别出配额百分比，请检查后重试".to_string())?;
    data.store.lock().unwrap().record_quota(&id, record)?;
    after_manual_quota(&app, &data, &id);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn fill_skill(app: AppHandle, id: String, text: String) -> Result<(), String> {
    if let Some(win) = app.get_webview_window(&window_label(&id)) {
        let _ = win.set_focus();
    } else if let Some(view) = app.get_webview(&embed_label(&id)) {
        let _ = view.set_focus();
    }
    eval_account(&app, &id, &inject::fill_skill_script(&text))
}


#[tauri::command]
fn save_imported_skill(app: AppHandle, data: State<AppData>, skill: store::ImportedSkill) -> Result<AppState, String> {
    data.store.lock().unwrap().upsert_imported_skill(skill)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn delete_imported_skill(app: AppHandle, data: State<AppData>, id: String) -> Result<AppState, String> {
    data.store.lock().unwrap().delete_imported_skill(&id)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn set_skill_binding(app: AppHandle, data: State<AppData>, skill_id: String, account_id: String, bound: bool) -> Result<AppState, String> {
    data.store.lock().unwrap().set_skill_binding(&skill_id, &account_id, bound)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn mark_skill_save(app: AppHandle, data: State<AppData>, skill_id: String, account_id: String, confirmed_by_user: bool) -> Result<AppState, String> {
    data.store.lock().unwrap().mark_skill_save(&skill_id, &account_id, confirmed_by_user)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}


#[tauri::command]
fn save_mcp_config(app: AppHandle, data: State<AppData>, config: store::McpConfig) -> Result<AppState, String> {
    data.store.lock().unwrap().upsert_mcp_config(config)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn delete_mcp_config(app: AppHandle, data: State<AppData>, id: String) -> Result<AppState, String> {
    data.store.lock().unwrap().delete_mcp_config(&id)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn set_mcp_binding(app: AppHandle, data: State<AppData>, config_id: String, account_id: String, bound: bool) -> Result<AppState, String> {
    data.store.lock().unwrap().set_mcp_binding(&config_id, &account_id, bound)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn mark_mcp_save(app: AppHandle, data: State<AppData>, config_id: String, account_id: String, confirmed_by_user: bool) -> Result<AppState, String> {
    data.store.lock().unwrap().mark_mcp_save(&config_id, &account_id, confirmed_by_user)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn add_group(app: AppHandle, data: State<AppData>, name: String) -> Result<AppState, String> {
    data.store.lock().unwrap().add_group(&name)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn rename_group(app: AppHandle, data: State<AppData>, old_name: String, new_name: String) -> Result<AppState, String> {
    data.store.lock().unwrap().rename_group(&old_name, &new_name)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
fn delete_group(app: AppHandle, data: State<AppData>, name: String) -> Result<AppState, String> {
    data.store.lock().unwrap().delete_group(&name)?;
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BackupExport {
    path: String,
    json: String,
}

/// Export account metadata (never credentials/profiles) to a JSON file in
/// the app data backups folder, and return its contents for copying.
#[tauri::command]
fn export_backup(data: State<AppData>) -> Result<BackupExport, String> {
    let backup = data.store.lock().unwrap().export_backup();
    let json = serde_json::to_string_pretty(&backup).map_err(|e| e.to_string())?;
    let dir = data.data_dir.join("backups");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("multiple-muse-backup-{}.json", store::now_ms()));
    std::fs::write(&path, &json).map_err(|e| format!("写入备份文件失败：{e}"))?;
    Ok(BackupExport { path: path.to_string_lossy().to_string(), json })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportResult {
    state: AppState,
    added: usize,
    skipped: Vec<String>,
    renamed: Vec<String>,
    skills_added: usize,
    mcp_added: usize,
}

#[tauri::command]
fn import_backup(
    app: AppHandle,
    data: State<AppData>,
    json: String,
    duplicate_mode: String,
) -> Result<ImportResult, String> {
    let backup = backup::parse_backup(&json)?;
    let report = data.store.lock().unwrap().import_backup(backup, &duplicate_mode)?;
    emit_state(&app, &data);
    Ok(ImportResult {
        state: snapshot(&app, &data),
        added: report.added,
        skipped: report.skipped,
        renamed: report.renamed,
        skills_added: report.skills_added,
        mcp_added: report.mcp_added,
    })
}

/// P1-8: toggle launch-at-sign-in via the registry Run key; the returned
/// state carries the value read back from the registry.
#[tauri::command]
fn set_autostart(app: AppHandle, data: State<AppData>, enabled: bool) -> Result<AppState, String> {
    let actual = autostart::set(enabled)?;
    *data.autostart_actual.lock().unwrap() = actual;
    {
        let mut store = data.store.lock().unwrap();
        store.data.settings.autostart = actual;
        store.save()?;
    }
    emit_state(&app, &data);
    Ok(snapshot(&app, &data))
}

#[tauri::command]
async fn check_network() -> Result<network::NetworkReport, String> {
    network::check_network().await
}

fn rebuild_tray_menu(app: &AppHandle, data: &AppData) {
    let Some(tray) = app.tray_by_id("main-tray") else { return };
    let (accounts, floating_on) = {
        let store = data.store.lock().unwrap();
        (store.data.accounts.clone(), store.data.settings.floating_window)
    };
    let unread = data.unread.lock().unwrap().clone();
    // Stage 12: skip the native menu rebuild when nothing the menu
    // shows has changed (emit_state fires on quota scans etc.).
    let signature = format!(
        "{}|{}|{}",
        floating_on,
        accounts.iter().map(|a| format!("{}:{}", a.id, a.name)).collect::<Vec<_>>().join(","),
        accounts.iter().filter(|a| unread.contains(&a.id)).map(|a| a.id.as_str()).collect::<Vec<_>>().join(","),
    );
    {
        let mut last = data.tray_signature.lock().unwrap();
        if *last == signature {
            return;
        }
        *last = signature;
    }
    // Build items dynamically: show main, floating toggle, accounts, quit.
    // Never panic here: this runs on every state change, including from
    // window-destroyed handlers while the app may be shutting down.
    let Ok(show) = MenuItem::with_id(app, "show-main", "打开主窗口", true, None::<&str>) else {
        return;
    };
    let Ok(floating) = MenuItem::with_id(
        app,
        "toggle-floating",
        if floating_on { "悬浮配额小窗：开（点击关闭）" } else { "悬浮配额小窗：关（点击打开）" },
        true,
        None::<&str>,
    ) else {
        return;
    };
    let Ok(quit) = MenuItem::with_id(app, "quit", "退出", true, None::<&str>) else {
        return;
    };
    let open_all_item = MenuItem::with_id(app, "open-all", "全部打开", true, None::<&str>).ok();
    let close_all_item = MenuItem::with_id(app, "close-all", "全部关闭", true, None::<&str>).ok();
    let mut items: Vec<&dyn tauri::menu::IsMenuItem<tauri::Wry>> = vec![&show, &floating];
    if let Some(item) = &open_all_item { items.push(item); }
    if let Some(item) = &close_all_item { items.push(item); }
    let account_items: Vec<MenuItem<tauri::Wry>> = accounts
        .iter()
        .filter_map(|a| {
            let mark = if unread.contains(&a.id) { "● " } else { "" };
            MenuItem::with_id(app, format!("open:{}", a.id), format!("{mark}打开 {}", a.name), true, None::<&str>)
                .ok()
        })
        .collect();
    for item in &account_items {
        items.push(item);
    }
    items.push(&quit);
    let _ = tray.set_tooltip(Some(if unread.is_empty() {
        "MultipleMuse".to_string()
    } else {
        format!("MultipleMuse · {} 个账号有未读", unread.len())
    }));
    if let Ok(menu) = Menu::with_items(app, &items) {
        let _ = tray.set_menu(Some(menu));
    }
}

/// Clamp embedded bounds inside the main window's current inner
/// size (the stored rect may predate a resize / be the startup
/// placeholder, which must never push the pane past the bottom).
fn clamp_bounds_to_main(app: &AppHandle, bounds: layout::Bounds) -> layout::Bounds {
    let window = app.get_window("main").and_then(|main| {
        match (main.inner_size(), main.scale_factor()) {
            (Ok(inner), Ok(scale)) if scale > 0.0 => {
                Some((inner.width as f64 / scale, inner.height as f64 / scale))
            }
            _ => None,
        }
    });
    layout::clamp_embedded_bounds(bounds, window)
}

/// v0.12.1: windows start hidden; the frontend calls this after
/// first paint (state loaded, theme applied, double rAF) so the
/// user never sees the default white surface or a skeleton colour
/// flip. Setup arms a timeout fallback for the main window, and
/// apply_floating_window for the mini window, in case the frontend
/// never gets here.
#[tauri::command]
fn show_current_window(window: tauri::WebviewWindow, data: State<AppData>) {
    if window.label() == "main" {
        data.main_revealed
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
    let _ = window.show();
    let _ = window.unminimize();
    let _ = window.set_focus();
}

fn current_exe_string() -> Option<String> {
    std::env::current_exe()
        .ok()
        .map(|p| p.to_string_lossy().to_string())
}

fn show_main(app: &AppHandle) {
    if let Some(data) = app.try_state::<AppData>() {
        data.main_revealed
            .store(true, std::sync::atomic::Ordering::SeqCst);
    }
    if let Some(win) = app.get_webview_window("main") {
        // v0.12.2: a window shown fully off-screen (monitor
        // unplugged, DPI change, stale OS placement) is
        // indistinguishable from "app hung, no window". Pull it
        // back to the centre of a visible monitor first.
        let monitors: Vec<(f64, f64, f64, f64)> = win
            .available_monitors()
            .map(|ms| {
                ms.iter()
                    .map(|m| {
                        let pos = m.position();
                        let size = m.size();
                        let scale = m.scale_factor();
                        (
                            pos.x as f64 / scale,
                            pos.y as f64 / scale,
                            size.width as f64 / scale,
                            size.height as f64 / scale,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let (Ok(pos), Ok(size), Ok(scale)) =
            (win.outer_position(), win.outer_size(), win.scale_factor())
        {
            let pos = (pos.x as f64 / scale, pos.y as f64 / scale);
            let size = (size.width as f64 / scale, size.height as f64 / scale);
            if !layout::window_on_screen(pos, size, &monitors) {
                if let Some(&monitor) = monitors.first() {
                    let (x, y) = layout::centered_position(size, monitor);
                    eprintln!(
                        "[MultipleMuse] main window off-screen at {pos:?}; centring to ({x:.0},{y:.0})"
                    );
                    let _ = win.set_position(tauri::LogicalPosition::new(x, y));
                }
            }
        }
        let _ = win.show();
        let _ = win.unminimize();
        let _ = win.set_focus();
    } else {
        eprintln!("[MultipleMuse] show_main: main window missing");
    }
}

/// v0.12.2 startup watchdog: armed before anything else in setup,
/// so no setup failure (store, tray, shortcuts) can leave a hidden
/// main window. Polls the reveal decision; force-shows on timeout.
fn arm_main_reveal_watchdog(app: AppHandle) {
    std::thread::spawn(move || {
        let started = std::time::Instant::now();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let signaled = app
                .try_state::<AppData>()
                .map(|d| d.main_revealed.load(std::sync::atomic::Ordering::SeqCst))
                .unwrap_or(false);
            let visible = app
                .get_webview_window("main")
                .and_then(|w| w.is_visible().ok())
                .unwrap_or(false);
            match reveal::main_reveal_decision(
                signaled,
                visible,
                started.elapsed().as_millis() as u64,
                false,
            ) {
                reveal::MainRevealDecision::Show => {
                    eprintln!(
                        "[MultipleMuse] main window force-shown by watchdog (signaled={signaled})"
                    );
                    show_main(&app);
                    return;
                }
                reveal::MainRevealDecision::Wait => {
                    if visible || started.elapsed().as_secs() > 30 {
                        return;
                    }
                }
            }
        }
    });
}

/// Stage 7/8: system-wide shortcuts (double insurance with the in-window
/// keydown / injected-script paths). Specs come from settings (stage 8
/// customizable); registration failures (taken by another app) are
/// recorded and shown in the UI, never fatal.
fn register_global_shortcuts(app: &AppHandle) {
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let Some(data) = app.try_state::<AppData>() else { return };
    let settings = data.store.lock().unwrap().data.settings.shortcuts.clone();
    let specs = match shortcuts::build_specs(&settings) {
        Ok(specs) => specs,
        Err(_) => return,
    };
    let _ = app.global_shortcut().unregister_all();
    let mut errors = Vec::new();
    let mut map = Vec::new();
    for (shortcut, name, action) in specs {
        if app.global_shortcut().register(shortcut).is_err() {
            errors.push(name);
        } else {
            map.push((shortcut, action));
        }
    }
    *data.shortcut_map.lock().unwrap() = map;
    *data.shortcut_errors.lock().unwrap() = errors;
}

fn handle_global_shortcut(app: &AppHandle, action: ShortcutAction) {
    // Window creation must not run inside the shortcut callback thread
    // (same wry#583 class of deadlock); dispatch on a fresh thread.
    let app = app.clone();
    std::thread::spawn(move || {
        let Some(data) = app.try_state::<AppData>() else { return };
        match action {
            ShortcutAction::Account(index) => {
                let target = data.store.lock().unwrap().data.accounts
                    .get(index).map(|a| a.id.clone());
                if let Some(id) = target {
                    let _ = open_account_dispatch(&app, &data, &id);
                }
            }
            ShortcutAction::Previous | ShortcutAction::Next => {
                let prev = data.previous_account.lock().unwrap().clone();
                if let Some(id) = prev {
                    let _ = open_account_dispatch(&app, &data, &id);
                }
            }
            ShortcutAction::Palette => {
                show_main(&app);
                let _ = app.emit_to("main", "open-command-palette", ());
            }
            ShortcutAction::ToggleFloating => {
                let enabled = app.get_webview_window(FLOATING_LABEL).is_none();
                let _ = set_floating_enabled(&app, &data, enabled);
            }
        }
    });
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() == tauri_plugin_global_shortcut::ShortcutState::Pressed {
                        let action = app.try_state::<AppData>().and_then(|data| {
                            data.shortcut_map.lock().unwrap().iter()
                                .find(|(s, _)| s == shortcut).map(|(_, a)| *a)
                        });
                        if let Some(action) = action {
                            handle_global_shortcut(app, action);
                        }
                    }
                })
                .build(),
        )
        .setup(|app| {
            eprintln!("[MultipleMuse] setup start");
            // v0.12.2: watchdog first — before store/tray/shortcuts —
            // so no setup failure can leave the main window hidden.
            arm_main_reveal_watchdog(app.handle().clone());
            let data_dir = app.path().app_data_dir().expect("app data dir");
            // A corrupt accounts.json must not brick startup: move it
            // aside (preserved for manual recovery) and start empty.
            let store = match Store::load(&data_dir) {
                Ok(store) => store,
                Err(e) => {
                    eprintln!(
                        "MultipleMuse: account store failed to load ({e}); \
                         moving accounts.json aside and starting empty"
                    );
                    let aside = data_dir
                        .join(format!("accounts.json.corrupt-{}", store::now_ms()));
                    let _ = std::fs::rename(data_dir.join("accounts.json"), &aside);
                    Store::load(&data_dir).expect("load account store")
                }
            };
            // P1-8: if the user enabled autostart but the Run entry is
            // missing/stale (app moved), rewrite it for this executable.
            // Stage 7: registry reconcile/query spawn reg.exe on Windows;
            // run them after setup on a background thread and publish the
            // result via state-changed instead of blocking first paint.
            let autostart_pref = store.data.settings.autostart;
            let autostart_actual = autostart_pref;
            // Stage 4 startup state, captured before the store moves.
            let floating_on = store.data.settings.floating_window;
            let startup_theme = store.data.settings.theme.clone();
            let restore_ids: Vec<String> = if store.data.settings.restore_session {
                store.data.last_open_accounts.clone()
            } else { Vec::new() };
            let startup_update = (
                store.data.settings.update_check,
                store.data.settings.update_repo.clone(),
            );
            app.manage(AppData {
                store: Mutex::new(store),
                data_dir,
                previous_account: Mutex::new(None),
                current_account: Mutex::new(None),
                notified_cycles: Mutex::new(std::collections::HashMap::new()),
                autostart_actual: Mutex::new(autostart_actual),
                exiting: std::sync::atomic::AtomicBool::new(false),
                shortcut_errors: Mutex::new(Vec::new()),
                floating_pos_saved_ms: Mutex::new(0),
                unread: Mutex::new(std::collections::HashSet::new()),
                shortcut_map: Mutex::new(Vec::new()),
                bounds_saved_ms: Mutex::new(std::collections::HashMap::new()),
                quota_status: Mutex::new(std::collections::HashMap::new()),
                downloads: Mutex::new(Vec::new()),
                reserved_downloads: Mutex::new(std::collections::HashSet::new()),
                embedded_bounds: Mutex::new((388.0, 76.0, 760.0, 640.0)),
                        embedded_applied: Mutex::new(std::collections::HashMap::new()),
                embedded_dark: Mutex::new(false),
                tray_signature: Mutex::new(String::new()),
                quota_suspects: Mutex::new(std::collections::HashMap::new()),
                poller_generations: Mutex::new(std::collections::HashMap::new()),
                reveal_gate: Mutex::new(reveal::RevealGate::default()),
                main_revealed: std::sync::atomic::AtomicBool::new(false),
                page_errors: Mutex::new(std::collections::HashMap::new()),
                page_reload_pending: Mutex::new(std::collections::HashSet::new()),
                unread_tracker: Mutex::new(unread_notify::UnreadTracker::default()),
                embedded_visible: std::sync::atomic::AtomicBool::new(false),
                notification_targets: Mutex::new(std::collections::HashMap::new()),
            });

            // v0.12.3: clicking a new-message system notification
            // focuses the main window and opens that account. Other
            // notifications (downloads, quota) have no target entry
            // and are ignored here.
            {
                let handle = app.handle().clone();
                let _ = app.notification().on_action(move |action| {
                    if action.action_id() != "tap" {
                        return;
                    }
                    let Some(nid) = action.notification().map(|n| n.id()) else { return };
                    let target = handle.try_state::<AppData>().and_then(|data| {
                        data.notification_targets.lock().unwrap().get(&nid).cloned()
                    });
                    if let Some(account_id) = target {
                        show_main(&handle);
                        if let Some(data) = handle.try_state::<AppData>() {
                            let _ = open_account_dispatch(&handle, &data, &account_id);
                        }
                    }
                });
            }

            // Tray is a recovery path, never a startup blocker: any
            // failure here is logged and setup continues to a visible
            // main window.
            let tray_menu = (|| -> tauri::Result<Menu<tauri::Wry>> {
                let show = MenuItem::with_id(app, "show-main", "打开主窗口", true, None::<&str>)?;
                let floating = MenuItem::with_id(app, "toggle-floating", "悬浮配额小窗：关（点击打开）", true, None::<&str>)?;
                let quit = MenuItem::with_id(app, "quit", "退出", true, None::<&str>)?;
                Menu::with_items(app, &[&show, &floating, &quit])
            })();
            let menu = match tray_menu {
                Ok(menu) => Some(menu),
                Err(e) => {
                    eprintln!("[MultipleMuse] tray menu failed (continuing): {e}");
                    None
                }
            };
            let mut tray_builder = TrayIconBuilder::with_id("main-tray");
            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            if let Some(menu) = &menu {
                tray_builder = tray_builder.menu(menu);
            }
            tray_builder
                .tooltip("MultipleMuse")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    let id = event.id().as_ref();
                    if id == "show-main" {
                        show_main(app);
                    } else if id == "toggle-floating" {
                        // Separate thread: creating a window inside an
                        // event handler deadlocks on Windows (wry#583).
                        let app = app.clone();
                        std::thread::spawn(move || {
                            if let Some(data) = app.try_state::<AppData>() {
                                let enabled =
                                    app.get_webview_window(FLOATING_LABEL).is_none();
                                let _ = set_floating_enabled(&app, &data, enabled);
                            }
                        });
                    } else if id == "open-all" {
                        open_all_accounts(app);
                    } else if id == "close-all" {
                        if let Some(data) = app.try_state::<AppData>() {
                            close_all_accounts(app, &data);
                        }
                    } else if id == "quit" {
                        if let Some(data) = app.try_state::<AppData>() {
                            data.exiting.store(true, std::sync::atomic::Ordering::SeqCst);
                        }
                        app.exit(0);
                    } else if let Some(account_id) = id.strip_prefix("open:") {
                        // Separate thread: see toggle-floating above.
                        let app = app.clone();
                        let account_id = account_id.to_string();
                        std::thread::spawn(move || {
                            if let Some(data) = app.try_state::<AppData>() {
                                let _ = open_account_dispatch(&app, &data, &account_id);
                            }
                        });
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let tauri::tray::TrayIconEvent::DoubleClick { .. } = event {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)
                .map_err(|e| {
                    eprintln!("[MultipleMuse] tray build failed (continuing): {e}");
                    e
                })
                .ok();

            // v0.12.2: main window is visible from creation
            // (tauri.conf visible:true + theme backgroundColor +
            // boot skeleton cover the flash). The v0.12.1
            // hidden-until-first-paint scheme could leave no window
            // at all on Windows; anti-flash must never cost the
            // window. Show explicitly here too, and the watchdog
            // armed at setup start force-shows on timeout.
            if let Some(main) = app.get_webview_window("main") {
                let _ = main.set_background_color(Some(embedded_bg(startup_theme == "dark")));
            }
            show_main(app.handle());
            eprintln!("[MultipleMuse] setup main window shown");
            if let Some(data) = app.try_state::<AppData>() {
                rebuild_tray_menu(app.handle(), &data);
            }
            {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    autostart::reconcile(autostart_pref);
                    let actual = autostart::query();
                    if let Some(data) = handle.try_state::<AppData>() {
                        *data.autostart_actual.lock().unwrap() = actual;
                        emit_state(&handle, &data);
                    }
                });
            }
            // P2-1: restore the floating window if it was left on.
            if floating_on {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    let _ = apply_floating_window(&handle, true, false);
                });
            }
            // P2-4: optional startup update check (default off; only when
            // a repo is configured). Notifies, never auto-installs.
            if startup_update.0 && !startup_update.1.trim().is_empty() {
                let handle = app.handle().clone();
                let repo = startup_update.1.clone();
                tauri::async_runtime::spawn(async move {
                    if let Ok(status) =
                        update::check_update(&repo, env!("CARGO_PKG_VERSION")).await
                    {
                        if status.update_available {
                            let _ = handle
                                .notification()
                                .builder()
                                .title("MultipleMuse 有新版本")
                                .body(status.message.clone())
                                .show();
                        }
                    }
                });
            }
            register_global_shortcuts(app.handle());
            // Stage 8: restore last session's account windows, staggered.
            if !restore_ids.is_empty() {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(900));
                    for id in restore_ids {
                        if let Some(data) = handle.try_state::<AppData>() {
                            let _ = open_account_dispatch(&handle, &data, &id);
                        }
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                });
            }
            // Stage 8: hourly (configurable) quota refresh of OPEN account
            // windows only — never launches a window just to read quota.
            // A failed scan simply leaves the last value + timestamp.
            {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    let mut last_run = std::time::Instant::now();
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(60));
                        let Some(data) = handle.try_state::<AppData>() else { continue };
                        let (enabled, minutes, auto_read) = {
                            let st = &data.store.lock().unwrap().data.settings;
                            (
                                st.quota_refresh_enabled,
                                st.quota_refresh_minutes.clamp(5, 1440),
                                st.quota_auto_read,
                            )
                        };
                        if !enabled || last_run.elapsed() < std::time::Duration::from_secs(minutes * 60) {
                            continue;
                        }
                        last_run = std::time::Instant::now();
                        // Auto-read off means no automatic scans at
                        // all (manual refresh still works). Turning
                        // it back on pushes config + scans via
                        // __mmApplyConfig, so skipping here is safe.
                        if !auto_read {
                            continue;
                        }
                        let ids: Vec<String> = data.store.lock().unwrap().data.accounts
                            .iter().map(|a| a.id.clone()).collect();
                        for id in ids {
                            if is_running(&handle, &id) {
                                // Explicit force (bypasses quotaDone),
                                // non-manual (respects auto-read and
                                // the 20s minimum scan interval).
                                scan_with_self_heal(
                                    &handle,
                                    &data,
                                    &id,
                                    "window.__mmScanQuota && window.__mmScanQuota(true, false);",
                                );
                            }
                        }
                    }
                });
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let Some(account_id) = window.label().strip_prefix("account-") {
                let account_id = account_id.to_string();
                match event {
                    WindowEvent::Moved(_) | WindowEvent::Resized(_) => {
                        // Persist geometry (stage 8), throttled per account.
                        let app = window.app_handle();
                        if let Some(data) = app.try_state::<AppData>() {
                            let now = store::now_ms();
                            let mut last_map = data.bounds_saved_ms.lock().unwrap();
                            let last = last_map.get(&account_id).copied().unwrap_or(0);
                            if now.saturating_sub(last) >= 600 {
                                last_map.insert(account_id.clone(), now);
                                drop(last_map);
                                if let (Ok(pos), Ok(size), Ok(scale)) = (
                                    window.outer_position(), window.inner_size(), window.scale_factor(),
                                ) {
                                    let bounds = WindowBounds {
                                        x: pos.x as f64 / scale,
                                        y: pos.y as f64 / scale,
                                        width: size.width as f64 / scale,
                                        height: size.height as f64 / scale,
                                        maximized: window.is_maximized().unwrap_or(false),
                                    };
                                    let _ = data.store.lock().unwrap()
                                        .set_window_bounds(&account_id, bounds);
                                }
                            }
                        }
                    }
                    WindowEvent::Focused(true) => {
                        let app = window.app_handle();
                        if let Some(data) = app.try_state::<AppData>() {
                            let had = data.unread.lock().unwrap().remove(&account_id);
                            note_focus(&data, &account_id);
                            if had {
                                emit_state(app, &data);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if window.label() == FLOATING_LABEL {
                if let WindowEvent::Moved(pos) = event {
                    // Persist position (stage 7), throttled: move events
                    // fire continuously while dragging.
                    let app = window.app_handle();
                    if let Some(data) = app.try_state::<AppData>() {
                        let now = store::now_ms();
                        let mut last = data.floating_pos_saved_ms.lock().unwrap();
                        if now.saturating_sub(*last) >= 500 {
                            *last = now;
                            drop(last);
                            let scale = window.scale_factor().unwrap_or(1.0);
                            let mut store = data.store.lock().unwrap();
                            store.data.settings.floating_x = Some(pos.x as f64 / scale);
                            store.data.settings.floating_y = Some(pos.y as f64 / scale);
                            let _ = store.save();
                        }
                    }
                }
                // Closed outside our toggle (e.g. Alt+F4): sync the
                // persisted setting. Skipped while quitting so the
                // preference survives for the next launch.
                if let WindowEvent::Destroyed = event {
                    let app = window.app_handle();
                    if let Some(data) = app.try_state::<AppData>() {
                        if !data.exiting.load(std::sync::atomic::Ordering::SeqCst) {
                            {
                                let mut store = data.store.lock().unwrap();
                                if store.data.settings.floating_window {
                                    store.data.settings.floating_window = false;
                                    let _ = store.save();
                                }
                            }
                            emit_state(app, &data);
                        }
                    }
                }
            }
            if window.label() == "main" {
                if let WindowEvent::CloseRequested { api, .. } = event {
                    let close_to_tray = window
                        .app_handle()
                        .try_state::<AppData>()
                        .map(|d| d.store.lock().unwrap().data.settings.close_to_tray)
                        .unwrap_or(true);
                    if close_to_tray {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            get_skill_content,
            add_account,
            rename_account,
            delete_account,
            close_and_delete_account,
            reorder_accounts,
            open_account,
            close_account,
            open_all,
            close_all,
            reset_profile,
            update_settings,
            check_network,
            focus_account_index,
            focus_previous_account,
            refresh_quota,
            refresh_quota_all,
            clear_auto_quotas,
            reload_account,
            clear_all_data,
            set_quota_manual,
            import_quota_text,
            fill_skill,
            save_imported_skill,
            delete_imported_skill,
            set_skill_binding,
            mark_skill_save,
            save_mcp_config,
            delete_mcp_config,
            set_mcp_binding,
            mark_mcp_save,
            add_group,
            rename_group,
            delete_group,
            export_backup,
            import_backup,
            set_autostart,
            set_floating_window,
            set_floating_collapsed,
            check_update,
            open_download_folder,
            open_account_popout,
            set_embedded_layout,
            set_embedded_background,
            show_current_window
        ])
        .run(tauri::generate_context!())
        .expect("error while running MultipleMuse");
}

#[cfg(test)]
mod signal_tests {
    use super::*;

    fn sig(seq: u64, msg: &str) -> PageSignal {
        PageSignal { seq, msg: msg.to_string(), acct: None }
    }

    #[test]
    fn signal_queue_dedupe_by_seq() {
        let (fresh, last, _) =
            filter_new_signals(0, "", vec![sig(2, "b"), sig(1, "a"), sig(2, "b")]);
        assert_eq!(fresh.iter().map(|s| s.seq).collect::<Vec<_>>(), vec![1, 2]);
        assert_eq!(last, 2);
        // Re-polled batch (prune lost) yields nothing new.
        let (fresh, last, _) = filter_new_signals(last, "b", vec![sig(1, "a"), sig(2, "b")]);
        assert!(fresh.is_empty());
        assert_eq!(last, 2);
        // Only the genuinely new signal passes.
        let (fresh, last, msg) =
            filter_new_signals(last, "b", vec![sig(2, "b"), sig(3, "c")]);
        assert_eq!(fresh.len(), 1);
        assert_eq!((last, msg.as_str()), (3, "c"));
    }


    fn sig_acct(seq: u64, msg: &str, acct: &str) -> PageSignal {
        PageSignal { seq, msg: msg.to_string(), acct: Some(acct.to_string()) }
    }

    #[test]
    fn interleaved_account_signals_never_cross() {
        // Simulate two pollers draining interleaved batches; each
        // account's quota signal must land only under its own id,
        // even if a batch somehow contains the other account's
        // stamped signal (refresh A while B is visible, etc.).
        let batches: Vec<(&str, Vec<PageSignal>)> = vec![
            ("pengu", vec![sig_acct(1, "MMQUOTA:page:pengu-33", "pengu")]),
            ("momo", vec![
                sig_acct(1, "MMQUOTA:page:pengu-33", "pengu"), // foreign stamp
                sig_acct(2, "MMQUOTA:page:momo-80", "momo"),
            ]),
            ("pengu", vec![sig_acct(2, "MMQUOTA:page:momo-80", "momo")]),
            ("momo", vec![sig(3, "MMQUOTA:page:unstamped")]), // old page
        ];
        let mut recorded: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for (account_id, batch) in batches {
            for signal in batch {
                if signal_trusted(account_id, &signal) {
                    recorded
                        .entry(account_id.to_string())
                        .or_default()
                        .push(signal.msg.clone());
                }
            }
        }
        assert_eq!(recorded["pengu"], vec!["MMQUOTA:page:pengu-33"]);
        assert_eq!(recorded["momo"], vec!["MMQUOTA:page:momo-80"]);
        // Non-quota unstamped signals from an old page still work.
        assert!(signal_trusted("momo", &sig(1, "MMREADY")));
        assert!(!signal_trusted("momo", &sig_acct(1, "MMREADY", "pengu")));
    }

    #[test]
    fn scan_status_classification_drives_self_heal() {
        assert_eq!(classify_scan_status("reported"), ScanAttempt::Started);
        assert_eq!(classify_scan_status("busy"), ScanAttempt::Started);
        assert_eq!(classify_scan_status("no-percent-on-page"), ScanAttempt::Started);
        assert_eq!(classify_scan_status("missing"), ScanAttempt::Missing);
        assert_eq!(classify_scan_status(""), ScanAttempt::Missing);
        assert_eq!(classify_scan_status("weird"), ScanAttempt::Failed);
    }

    #[test]
    fn signal_queue_document_reset() {
        // Full reload: seq restarts from 1 with new messages.
        let (fresh, last, _) =
            filter_new_signals(5, "old", vec![sig(1, "MMREADY"), sig(2, "MMKEY:1")]);
        assert_eq!(fresh.len(), 2);
        assert_eq!(last, 2);
        // Same max seq but a different message is also a new document.
        let (fresh, _, _) = filter_new_signals(1, "MMREADY", vec![sig(1, "MMKEY:2")]);
        assert_eq!(fresh.len(), 1);
    }

    #[test]
    fn poller_generation_supersedes() {
        let mut map = std::collections::HashMap::new();
        let first = next_poller_generation(&mut map, "a");
        let second = next_poller_generation(&mut map, "a");
        assert!(second > first);
        assert_eq!(map.get("a"), Some(&second), "旧轮询器代次不再是当前代次");
        // Other accounts have independent generations.
        assert_eq!(next_poller_generation(&mut map, "b"), 1);
        assert_eq!(map.get("a"), Some(&second));
    }
}
