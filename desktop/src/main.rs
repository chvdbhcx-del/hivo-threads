// Hivo Threads: several Threads (www.threads.com) accounts in one window.
//
// www.threads.com forbids being framed (X-Frame-Options: DENY, frame-ancestors 'none'), so unlike
// Hivogram (one iframe per account) every account here is a native child webview of the main
// window. Each account has its own browsing-data profile (cookies, localStorage, IndexedDB,
// Cache Storage, Service Workers): on Windows a WebView2 named profile inside the app's data
// directory (`profile_identifier`), elsewhere a separate data directory. Profiles live on disk
// and survive restarts, so the session stays signed in after a reboot.
//
// Only our two local pages get IPC: the rail (left strip) and the settings panel. The Threads pages
// are remote and have no capability. The app itself never reads the user's files, and the Threads
// pages get as little of the device as a messenger can work with (see guard.rs).
//
// Network (net.rs, wg.rs): the whole app and, if needed, each account separately goes online
// straight, through a proxy (SOCKS5 / HTTP, with a login) or through WireGuard (a tunnel inside the
// app: no driver, no admin rights). A proxied browser only knows a local SOCKS5 port of ours. A proxy
// is set for a whole WebView2 browser, so an account with a setting of its own gets a browser of its
// own; its profile moves there with the sign-in. In a proxied browser WebRTC may only use the proxy and
// WebTransport is off, so nothing of a page goes around it.
//
// Sleep mode (as in Hivogram, docs/ARCHITECTURE.md «Спящий режим»): only the active account, the
// last few used ones and accounts marked «Не усыплять» stay loaded; the rest are unloaded
// (about:blank) and woken in the background in turns to refresh their unread counters.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod groups;
mod guard;
mod lock;
mod net;
mod night;
mod pool;
mod update;
mod wg;

use groups::Groups;
use guard::FilesMode;
use net::Net;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};
use tauri::{
    menu::{CheckMenuItemBuilder, MenuBuilder, MenuItemBuilder, SubmenuBuilder},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    webview::{
        DownloadEvent, NewWindowResponse, PermissionKind, PermissionResponse, WebviewBuilder,
    },
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Runtime, Url, Webview, WebviewUrl,
    WindowEvent,
};
use tauri_plugin_notification::NotificationExt;

/// Locks a shared value even after a panic in another thread while it held the lock: the data is
/// still usable (every writer leaves it whole between statements), and one failed thread must not
/// take every later command, tick and page callback down with it (a poisoned `lock().unwrap()`
/// panics again everywhere).
pub(crate) trait LockExt<T> {
    fn lock_ok(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn lock_ok(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// hivothreads.log in the app data folder (set once at start): panics, a store that could not be read,
/// pages reloaded by the watchdog. Kept small: past `LOG_MAX` it starts over (one old copy stays).
static LOG_PATH: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
const LOG_MAX: u64 = 512 * 1024;

pub(crate) fn log_line(text: &str) {
    eprintln!("hivothreads: {text}");
    let Some(path) = LOG_PATH.get() else {
        return;
    };
    if std::fs::metadata(path).is_ok_and(|m| m.len() > LOG_MAX) {
        let _ = std::fs::rename(path, path.with_extension("log.old"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        use std::io::Write;
        let _ = writeln!(f, "{} {text}", now_secs());
    }
}

/// Every panic goes to hivothreads.log with its place and thread; the thread that panicked ends, the
/// app goes on (panic = unwind, and locks are taken with `lock_ok`).
fn install_panic_log(dir: PathBuf) {
    let _ = std::fs::create_dir_all(&dir);
    let _ = LOG_PATH.set(dir.join("hivothreads.log"));
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let what = info
            .payload()
            .downcast_ref::<&str>()
            .map(|s| s.to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_default();
        let place = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        log_line(&format!(
            "panic in thread {}: {what} at {place}",
            thread.name().unwrap_or("?")
        ));
        previous(info);
    }));
}

const APP_NAME: &str = "Hivo Threads";
const HOME_URL: &str = "https://www.threads.com/";
const BLANK: &str = "about:blank";
const RAIL_LABEL: &str = "rail";
const PANEL_LABEL: &str = "panel";
const RAIL_WIDTH: f64 = 72.0;
const ACCOUNT_PREFIX: &str = "acc-";
const MAX_ACCOUNTS: usize = 30;
/// How long a sleeping account stays loaded for a background check.
const CHECK_SECS: u64 = 75;
/// Sleeping accounts checked per cycle.
const CHECK_BATCH: usize = 2;

/// Threads itself.
const THREADS_HOSTS: &[&str] = &["threads.com", "threads.net"];
/// Hosts a Threads page may also navigate to inside its own webview: the sign-in goes through
/// Instagram (or Facebook), photos and videos come from their CDN. Anything else opens in the system
/// browser.
const ALLOWED_HOSTS: &[&str] = &[
    "threads.com",
    "threads.net",
    "instagram.com",
    "cdninstagram.com",
    "facebook.com",
    "fbcdn.net",
    "fbsbx.com",
];
/// Meta's «you are leaving» pages: the real address is in `u`.
const LINK_HOSTS: &[&str] = &[
    "l.threads.com",
    "l.threads.net",
    "l.instagram.com",
    "l.facebook.com",
];

#[derive(Clone, Serialize, Deserialize)]
struct Account {
    /// 32 hex chars = the 16-byte profile identifier.
    id: String,
    name: String,
    color: String,
    /// Never put to sleep.
    #[serde(default)]
    keep_awake: bool,
    /// Its own network (proxy, WireGuard, or straight while the app uses a proxy); `None` = as the
    /// app. Never sent to our pages as it is (passwords, keys), only `net::View`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    net: Option<Net>,
    /// Its data is in a WebView2 browser of its own (`own_root`); else in the shared one. Differs
    /// from `wants_own` until the profile has moved (place_profile).
    #[serde(default)]
    own_home: bool,
    /// Takes an exit from «Пул VPN и прокси» (pool.rs), which changes every few days; wins over
    /// `net` while on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pool: bool,
}

/// Settings shared by all accounts.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
struct Settings {
    files: FilesMode,
    sleep: bool,
    /// Last used accounts kept loaded besides the active one.
    keep_recent: u32,
    /// An account not used for this long falls asleep.
    sleep_after_min: u32,
    /// Sleeping accounts are checked this often.
    check_every_min: u32,
    /// Page zoom for every Threads page, percent.
    zoom: u32,
    notifications: bool,
    /// «Тихие часы»: no notifications of new messages from `quiet_from` till `quiet_to` by the computer's clock.
    quiet: bool,
    quiet_from: String,
    quiet_to: String,
    autostart: bool,
    /// «Сворачивать в трей»: the close button hides the window, the accounts go on in the background.
    close_to_tray: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            files: FilesMode::Picker,
            sleep: true,
            keep_recent: 3,
            sleep_after_min: 10,
            check_every_min: 10,
            zoom: 100,
            notifications: true,
            quiet: false,
            quiet_from: "22:00".into(),
            quiet_to: "08:00".into(),
            autostart: false,
            close_to_tray: false,
        }
    }
}

impl Settings {
    fn clamp(mut self) -> Self {
        self.keep_recent = self.keep_recent.min(20);
        self.sleep_after_min = self.sleep_after_min.clamp(1, 24 * 60);
        self.check_every_min = self.check_every_min.clamp(2, 24 * 60);
        self.zoom = self.zoom.clamp(50, 200);
        (self.quiet_from, self.quiet_to) = night::clean_hours(&self.quiet_from, &self.quiet_to);
        self
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Store {
    accounts: Vec<Account>,
    active: Option<String>,
    #[serde(default)]
    settings: Settings,
    /// The network of the whole app (`None` = straight). Accounts without a setting of their own
    /// follow it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    net: Option<Net>,
    /// «Пул VPN и прокси»: the exits and which account has which.
    #[serde(default)]
    pool: pool::Pool,
    /// «Группы аккаунтов» (groups.rs).
    #[serde(default)]
    groups: Groups,
    /// accounts.json was there but could not be read at start (load_json): nothing is saved over it.
    #[serde(skip)]
    load_failed: bool,
}

// ---------- Резервная копия ----------

/// The backup file: accounts (without their sign-in: Threads asks for it again), their proxies
/// with passwords, the groups and the settings.
#[derive(Serialize, Deserialize)]
struct Backup {
    app: String,
    version: u32,
    saved_at: u64,
    accounts: Vec<BackupAccount>,
    #[serde(default)]
    settings: Option<Settings>,
    #[serde(default)]
    groups: Groups,
}

#[derive(Serialize, Deserialize)]
struct BackupAccount {
    id: String,
    name: String,
    color: String,
    #[serde(default)]
    keep_awake: bool,
    #[serde(default)]
    net: Option<Net>,
}

const BACKUP_APP: &str = "Hivo Threads";

fn backup_of(store: &Store) -> Backup {
    Backup {
        app: BACKUP_APP.into(),
        version: 1,
        saved_at: now_secs(),
        accounts: store
            .accounts
            .iter()
            .map(|a| BackupAccount {
                id: a.id.clone(),
                name: a.name.clone(),
                color: a.color.clone(),
                keep_awake: a.keep_awake,
                net: a.net.clone(),
            })
            .collect(),
        settings: Some(store.settings.clone()),
        groups: store.groups.clone(),
    }
}

/// What a restore changes. An account of the file that is here (same id) gets its name, colour and
/// options (its network stays: changing it moves the profile, do it in its settings); one that is
/// not here is added and asks to sign in. Accounts here that are not in the file stay.
/// Returns (added, updated).
fn restore_into(store: &mut Store, b: Backup) -> Result<(usize, usize), String> {
    if b.app != BACKUP_APP || b.version != 1 {
        return Err("Это не файл резервной копии Hivo Threads.".into());
    }
    let (mut added, mut updated) = (0, 0);
    // An account whose id is not ours gets a new one, and its group follows it.
    let mut ids: HashMap<String, String> = HashMap::new();
    for a in b.accounts {
        let name: String = a.name.trim().chars().take(40).collect();
        // same rule as account_update: «#» and 6 hex digits (the colour goes into the pages' styles)
        let color = if COLORS.contains(&a.color.as_str())
            || (a.color.len() == 7
                && a.color.starts_with('#')
                && a.color[1..].chars().all(|c| c.is_ascii_hexdigit()))
        {
            a.color
        } else {
            COLORS[0].to_string()
        };
        if let Some(mine) = store.accounts.iter_mut().find(|x| x.id == a.id) {
            if !name.is_empty() {
                mine.name = name;
            }
            mine.color = color;
            mine.keep_awake = a.keep_awake;
            updated += 1;
        } else {
            if store.accounts.len() >= MAX_ACCOUNTS {
                continue; // no room for a new one; the ones that are here still get their data
            }
            let id = if id_bytes(&a.id).is_some() {
                a.id.clone()
            } else {
                new_id()
            };
            ids.insert(a.id, id.clone());
            let net = a.net.map(Net::normalized).transpose().unwrap_or(None);
            store.accounts.push(Account {
                id,
                name: if name.is_empty() {
                    format!("Аккаунт {}", store.accounts.len() + 1)
                } else {
                    name
                },
                color,
                keep_awake: a.keep_awake,
                net,
                own_home: false,
                pool: false,
            });
            added += 1;
        }
    }
    if let Some(s) = b.settings {
        store.settings = s.clamp();
    }
    if !b.groups.list.is_empty() {
        store.groups = b.groups.renamed(&ids);
        store.clean_groups();
    }
    Ok((added, updated))
}

/// «Сохранить в файл»: writes the backup into Downloads\Hivo Threads and says where.
#[tauri::command(async)]
fn backup_export<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Result<String, String> {
    from_ui(&webview)?;
    let json = {
        let state = app.state::<State>();
        let store = state.store.lock_ok();
        serde_json::to_string_pretty(&backup_of(&store)).map_err(|e| e.to_string())?
    };
    let dir = downloads_dir(&app).ok_or("Не нашлась папка «Загрузки»")?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (y, m, d) = civil_date(now_secs());
    let mut path = dir.join(format!("HivoThreads-копия-{y:04}-{m:02}-{d:02}.json"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("HivoThreads-копия-{y:04}-{m:02}-{d:02} ({n}).json"));
        n += 1;
    }
    std::fs::write(&path, json).map_err(|e| e.to_string())?;
    Ok(path.to_string_lossy().into_owned())
}

/// «Восстановить из файла»: the page reads the file the user picked and hands its text here.
#[tauri::command(async)]
fn backup_restore<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    json: String,
) -> Result<String, String> {
    from_ui(&webview)?;
    if json.len() > 20 * 1024 * 1024 {
        return Err("Файл слишком большой для резервной копии.".into());
    }
    let b: Backup = serde_json::from_str(&json)
        .map_err(|_| "Это не файл резервной копии Hivo Threads.".to_string())?;
    let (added, updated) = {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        let (added, updated) = restore_into(&mut store, b)?;
        save_store(&app, &store);
        (added, updated)
    };
    rebuild_webviews(&app);
    notify_changed(&app);
    Ok(format!(
        "Восстановлено. Новых аккаунтов: {added}, обновлено: {updated}. В новые аккаунты нужно войти заново."
    ))
}

/// Year, month, day (UTC) of a Unix time.
fn civil_date(secs: u64) -> (i64, u32, u32) {
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m, d)
}

/// What only lives while the app runs.
struct Live {
    /// When the user last had it open (or it was loaded at start); `None` = not in this run.
    last_used: Option<Instant>,
    asleep: bool,
    /// Loaded for a background check until then.
    wake_until: Option<Instant>,
    last_check: Option<Instant>,
    /// Wall-clock time of the last fresh unread counter (shown as «проверено в …»).
    checked_at: Option<u64>,
    /// Put to sleep because memory ran short (memory_guard): stays asleep until it is opened, even with
    /// the sleep mode off, so it is not loaded again at the next reconcile.
    held: bool,
}

#[derive(Default)]
struct State {
    store: Mutex<Store>,
    unread: Mutex<HashMap<String, u32>>,
    live: Mutex<HashMap<String, Live>>,
    update: Mutex<Option<update::Update>>,
    panel_open: Mutex<bool>,
    /// The unread counter each account was last told about (to_tell).
    told: Mutex<HashMap<String, u32>>,
    /// The page shown in the content area last time (an account's label or the panel), so that a
    /// newly shown one plays its entry animation once.
    shown: Mutex<Option<String>>,
    last_cycle: Mutex<Option<Instant>>,
    /// One webview is built at a time, so two clicks never build the same label twice.
    building: Mutex<()>,
    /// «Блокировка» (lock.rs).
    lock: lock::Engine,
    /// The network changed, but WebView2 still holds the account's profile: it moves at the next
    /// start of the app.
    net_restart: Mutex<std::collections::HashSet<String>>,
    /// Fixed for the run: the shared browser goes through `net::APP_LANE` (the app had a proxy or
    /// WireGuard when it started).
    root: Mutex<Root>,
    /// Pool accounts whose change is due but waits (account → why), and those the pool has no exit
    /// for. Only for the settings page.
    pool_wait: Mutex<HashMap<String, String>>,
    pool_short: Mutex<HashMap<String, pool::Short>>,
    /// One check of exits' IPs at a time.
    pool_probe: Mutex<()>,
    /// The blank / stuck page watchdog (watch_tick): account → what it knows of its page.
    watch: Mutex<HashMap<String, Watch>>,
    /// «Проверить сейчас»: sleeping accounts still to check, woken `FORCE_AT_ONCE` at a time.
    check_queue: Mutex<Vec<String>>,
}

/// What the watchdog knows about an awake account's page.
#[derive(Default)]
struct Watch {
    /// When the page was (re)loaded; `None` = not loaded (asleep), nothing to watch.
    loaded_at: Option<Instant>,
    /// When it was last asked for a sign of life (`BEAT_JS`).
    last_ask: Option<Instant>,
    /// Its last answer, and what it said.
    last_beat: Option<Instant>,
    ui_ok: bool,
    online: bool,
    /// Reloads by the watchdog (the last `WATCH_WINDOW`).
    reloads: Vec<Instant>,
}

#[derive(Default, Clone, Copy)]
struct Root {
    /// the local port of the shared browser's proxy, if it has one
    port: Option<u16>,
}

#[derive(Clone, Serialize)]
struct AccountView {
    id: String,
    name: String,
    color: String,
    unread: u32,
    keep_awake: bool,
    asleep: bool,
    checking: bool,
    checked_at: Option<u64>,
    /// Its own network setting (`None` = as the app), without passwords or keys.
    net: Option<net::View>,
    /// What it uses now.
    net_now: net::View,
    /// The profile still has to move for a network change: the account stays closed till then.
    net_waiting: bool,
    /// ...and it can only move after a restart of Hivo Threads.
    net_restart: bool,
    /// It takes part in «Пул VPN и прокси»: its exit and when it changes (`None` = not in the pool).
    pool: Option<pool::Badge>,
}

#[derive(Clone, Serialize)]
struct Snapshot {
    accounts: Vec<AccountView>,
    active: Option<String>,
    groups: Groups,
    update: Option<update::Update>,
    settings: Settings,
    panel_open: bool,
    /// «Блокировка»: a password is set, and after how many minutes the app locks itself.
    lock: lock::View,
    /// The network of the whole app.
    app_net: net::View,
    /// «Пул VPN и прокси», without passwords or keys.
    pool: pool::View,
    version: String,
    build: u64,
    /// The app's files are not being saved: why (empty = all is well).
    save_problem: String,
}

const COLORS: &[&str] = &[
    "#f7891f", "#e5574d", "#7b61ff", "#2a9df4", "#22b07d", "#d1499b", "#00a7b5", "#8a6a4f",
];

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

// ---------- storage ----------

fn store_path<R: Runtime>(app: &AppHandle<R>) -> PathBuf {
    app.path()
        .app_data_dir()
        .expect("no app data dir")
        .join("accounts.json")
}

/// Shared WebView2 data directory; named profiles live inside it (Windows).
fn webview_root<R: Runtime>(app: &AppHandle<R>) -> PathBuf {
    app.path()
        .app_local_data_dir()
        .expect("no app local data dir")
        .join("webview")
}

/// Per-account data directory on systems without WebView2 profiles.
#[cfg(not(windows))]
fn profile_dir<R: Runtime>(app: &AppHandle<R>, id: &str) -> PathBuf {
    app.path()
        .app_local_data_dir()
        .expect("no app local data dir")
        .join("profiles")
        .join(id)
}

/// Accounts with a network of their own (Windows): a WebView2 browser of their own, since a proxy
/// is set for a whole browser. The account's named profile lives inside it,
/// `EBWebView/WV2Profile_<id>`.
#[cfg_attr(not(windows), allow(dead_code))]
fn own_root<R: Runtime>(app: &AppHandle<R>, id: &str) -> PathBuf {
    let base = app
        .path()
        .app_local_data_dir()
        .expect("no app local data dir");
    base.join("net").join(id)
}

/// The account's own network: its exit from the pool when it takes part and has one, else what
/// was set for it by hand.
fn own_net<'a>(store: &'a Store, a: &'a Account) -> Option<&'a Net> {
    if a.pool {
        if let Some(n) = store.pool.net_of(&a.id) {
            return Some(n);
        }
    }
    a.net.as_ref()
}

/// What the account uses now: its own setting, else the app's.
fn effective(store: &Store, a: &Account) -> Net {
    own_net(store, a)
        .cloned()
        .or_else(|| store.net.clone())
        .unwrap_or(Net::Direct)
}

/// Whether the account needs a browser of its own. The shared browser goes through the app's lane
/// when the app started with a proxy, else straight: an account that differs from that has its own.
fn wants_own(store: &Store, a: &Account, root: Root) -> bool {
    if root.port.is_some() {
        own_net(store, a).is_some()
    } else {
        !effective(store, a).is_direct()
    }
}

fn root<R: Runtime>(app: &AppHandle<R>) -> Root {
    *app.state::<State>().root.lock_ok()
}

/// WebView2's arguments for a browser: wry's own, and for a proxied one its local port and WebRTC only
/// through the proxy (it would show the computer's own IP otherwise).
#[cfg_attr(not(windows), allow(dead_code))]
fn browser_args(port: Option<u16>) -> String {
    // the HTTP cache of each browser at most 64 MB: with dozens of accounts the default (a share of
    // the free disk each) fills gigabytes
    let mut a = String::from(
        "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disk-cache-size=67108864",
    );
    if let Some(port) = port {
        a.push_str(&format!(" --proxy-server=socks5://127.0.0.1:{port}"));
        a.push_str(" --force-webrtc-ip-handling-policy=disable_non_proxied_udp");
    }
    a
}

/// In a proxied page: WebTransport is QUIC over UDP, which no proxy carries, so it would go around it.
const NO_WEBTRANSPORT: &str = "try{Object.defineProperty(window,'WebTransport',{value:undefined,writable:false,configurable:false})}catch(e){}";

/// Moves a named profile from one WebView2 data directory to another (same disk: a rename). With
/// `with_key` the target also gets the source's «Local State», which holds the key the saved
/// sign-in (cookies) is encrypted with, so the account stays signed in. Fails while a browser still
/// has the profile open.
#[cfg_attr(not(windows), allow(dead_code))]
fn move_profile(
    from: &std::path::Path,
    to: &std::path::Path,
    id: &str,
    with_key: bool,
) -> std::io::Result<()> {
    let from_eb = from.join("EBWebView");
    let to_eb = to.join("EBWebView");
    let src = from_eb.join(format!("WV2Profile_{id}"));
    std::fs::create_dir_all(&to_eb)?;
    if with_key {
        let key = from_eb.join("Local State");
        if key.exists() {
            std::fs::copy(&key, to_eb.join("Local State"))?;
        }
    }
    if !src.exists() {
        return Ok(()); // a new account: nothing to move yet
    }
    let dst = to_eb.join(format!("WV2Profile_{id}"));
    if dst.exists() {
        std::fs::remove_dir_all(&dst)?;
    }
    std::fs::rename(&src, &dst)
}

/// Brings the account's data to where its network setting wants it: the shared browser, or a
/// browser of its own. Only while the account has no webview. True when the data is in place.
#[cfg(windows)]
fn place_profile<R: Runtime>(app: &AppHandle<R>, id: &str) -> bool {
    let root = root(app);
    let (want, home) = {
        let state = app.state::<State>();
        let store = state.store.lock_ok();
        match store.accounts.iter().find(|a| a.id == id) {
            Some(a) => (wants_own(&store, a, root), a.own_home),
            None => return false,
        }
    };
    if want == home {
        return true;
    }
    let own = own_root(app, id);
    let moved = if want {
        move_profile(&webview_root(app), &own, id, true)
    } else {
        move_profile(&own, &webview_root(app), id, false).map(|_| {
            let _ = std::fs::remove_dir_all(&own);
        })
    };
    if let Err(e) = &moved {
        eprintln!("network: profile of {id} not moved yet: {e}");
        return false;
    }
    let state = app.state::<State>();
    let mut store = state.store.lock_ok();
    if let Some(a) = store.accounts.iter_mut().find(|a| a.id == id) {
        a.own_home = want;
    }
    save_store(app, &store);
    true
}

/// Elsewhere every account already has a data directory of its own.
#[cfg(not(windows))]
fn place_profile<R: Runtime>(_app: &AppHandle<R>, _id: &str) -> bool {
    true
}

/// Why the app's files are not being saved now (a full or write-protected disk, a file that could not
/// be read at start); empty = all is well. The settings page and the rail tell the user.
static SAVE_PROBLEM: Mutex<String> = Mutex::new(String::new());

fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub(crate) fn save_problem(text: String) {
    *SAVE_PROBLEM.lock().unwrap_or_else(|e| e.into_inner()) = text;
}

/// A module's file could not be read at start and is left as it is in this run.
pub(crate) fn note_unreadable(path: &std::path::Path) {
    save_problem(format!(
        "Файл {} повреждён. Hivo Threads его не перезаписывает, поэтому изменения после перезапуска пропадут.",
        file_name(path)
    ));
}

/// Reads a JSON file of the app (accounts.json, autoreply.json, repeat.json, broadcast.json) or its
/// `.json.bak` (the copy before the last save). `Ok(None)`: neither exists, a fresh start.
/// `Err(())`: there is a file but neither it nor the copy can be read (a broken disk, a file from a
/// newer version, held by another program): the file is kept as `.json.bad`, and the caller must
/// not save over it in this run, or the user's accounts and settings would be lost for good.
pub(crate) fn load_json<T: serde::de::DeserializeOwned>(
    path: &std::path::Path,
) -> Result<Option<T>, ()> {
    fn read<T: serde::de::DeserializeOwned>(p: &std::path::Path) -> Result<Option<T>, String> {
        let mut tries = 0;
        let bytes = loop {
            match std::fs::read(p) {
                Ok(b) => break b,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) if tries >= 3 => return Err(e.to_string()),
                Err(_) => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(100));
                }
            }
        };
        serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| e.to_string())
    }
    let bak = path.with_extension("json.bak");
    match read::<T>(path) {
        Ok(Some(v)) => Ok(Some(v)),
        Ok(None) => match read::<T>(&bak) {
            Ok(v) => Ok(v),
            Err(e) => {
                log_line(&format!("{} cannot be read ({e})", bak.display()));
                note_unreadable(path);
                let _ = std::fs::copy(&bak, path.with_extension("json.bad"));
                Err(())
            }
        },
        Err(e) => {
            let _ = std::fs::copy(path, path.with_extension("json.bad"));
            match read::<T>(&bak) {
                Ok(Some(v)) => {
                    log_line(&format!(
                        "{} cannot be read ({e}): the previous save is used",
                        path.display()
                    ));
                    Ok(Some(v))
                }
                _ => {
                    note_unreadable(path);
                    log_line(&format!(
                        "{} cannot be read ({e}) and has no usable copy: kept as .json.bad, \
                         nothing is saved over it in this run",
                        path.display()
                    ));
                    Err(())
                }
            }
        }
    }
}

/// Writes a JSON file of the app: to a temp file first, the previous one stays as `.json.bak`.
pub(crate) fn save_json(path: &std::path::Path, data: &[u8]) {
    if let Err(e) = write_json(path, data) {
        log_line(&format!("{} is not saved: {e}", path.display()));
        save_problem(format!(
            "Не удалось сохранить {}: {e}. Проверьте место на диске.",
            file_name(path)
        ));
        return;
    }
    let mut p = SAVE_PROBLEM.lock().unwrap_or_else(|e| e.into_inner());
    if p.starts_with("Не удалось сохранить") {
        p.clear();
    }
}

fn write_json(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, data)?;
    if path.exists() {
        let _ = std::fs::copy(path, path.with_extension("json.bak"));
    }
    std::fs::rename(&tmp, path)
}

fn load_store<R: Runtime>(app: &AppHandle<R>) -> Store {
    let path = store_path(app);
    let mut store = match load_json::<Store>(&path) {
        Ok(s) => s.unwrap_or_default(),
        Err(()) => Store {
            load_failed: true,
            ..Store::default()
        },
    };
    store.settings = store.settings.clone().clamp();
    store
}

fn save_store<R: Runtime>(app: &AppHandle<R>, store: &Store) {
    if store.load_failed {
        log_line("accounts.json could not be read at start: not saved over");
        return;
    }
    let Ok(data) = serde_json::to_vec_pretty(store) else {
        return;
    };
    save_json(&store_path(app), &data);
}

fn new_id() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::getrandom(&mut bytes).is_err() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        bytes = (nanos ^ ((std::process::id() as u128) << 64)).to_le_bytes();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg_attr(not(windows), allow(dead_code))]
fn id_bytes(id: &str) -> Option<[u8; 16]> {
    if id.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(id.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

fn settings<R: Runtime>(app: &AppHandle<R>) -> Settings {
    app.state::<State>().store.lock_ok().settings.clone()
}

// ---------- webviews ----------

/// Demo mode for screenshots (`HIVOTHREADS_DEMO=1`): accounts show a local demo page with made-up
/// chats instead of www.threads.com, nothing goes to the network.
fn demo() -> bool {
    std::env::var("HIVOTHREADS_DEMO").is_ok_and(|v| v == "1")
}

/// The page an awake account shows.
fn account_url<R: Runtime>(app: &AppHandle<R>, id: &str) -> Url {
    if demo() {
        if let Some(Ok(mut u)) = app.get_webview(RAIL_LABEL).map(|w| w.url()) {
            u.set_path("/demo.html");
            u.set_fragment(Some(id));
            return u;
        }
    }
    HOME_URL.parse().expect("valid url")
}

fn label_of(id: &str) -> String {
    format!("{ACCOUNT_PREFIX}{id}")
}

/// Schemes a page may navigate to inside the webview.
fn page_scheme(url: &Url) -> bool {
    matches!(
        url.scheme(),
        "http" | "https" | "about" | "blob" | "data" | "tauri"
    )
}

fn host_allowed(url: &Url) -> bool {
    match url.scheme() {
        "http" | "https" => {}
        // about:blank, blob:, data: and the like stay inside the page.
        _ => return true,
    }
    url.host_str()
        .is_none_or(|host| host_in(host, ALLOWED_HOSTS))
}

/// `host` is one of `list` or a subdomain of one.
fn host_in(host: &str, list: &[&str]) -> bool {
    list.iter().any(|h| {
        host.strip_suffix(h)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    })
}

/// Threads itself: a page for the app, not a link that belongs in the browser.
fn is_threads(url: &Url) -> bool {
    url.scheme() == "https" && url.host_str().is_some_and(|h| host_in(h, THREADS_HOSTS))
}

/// A link in a post goes through l.threads.com/?u=<address>: that address.
fn link_out(url: &Url) -> Option<Url> {
    if !url.host_str().is_some_and(|h| LINK_HOSTS.contains(&h)) {
        return None;
    }
    let (_, to) = url.query_pairs().find(|(k, _)| k == "u")?;
    Url::parse(&to)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
}

/// Instagram's and Facebook's own sign-in windows (sign-in, a check, a permission): inside the app, with the
/// account's profile and network.
fn is_sign_in(url: &Url) -> bool {
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|h| host_in(h, &["instagram.com", "facebook.com"]))
        && [
            "login",
            "oauth",
            "accounts",
            "challenge",
            "checkpoint",
            "sso",
            "consent",
        ]
        .iter()
        .any(|w| url.path().to_ascii_lowercase().contains(w))
}

/// A request from an account's page to open Threads in a new window: switches to that account
/// in the main window and, for a deep link (a post, a profile), opens it there.
fn open_in_app<R: Runtime>(app: &AppHandle<R>, id: &str, url: Url) {
    let app = app.clone();
    let id = id.to_string();
    // Called from a WebView2 event: never touch webviews from inside it.
    std::thread::spawn(move || {
        if let Some(w) = app.get_window("main") {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
        let known = app
            .state::<State>()
            .store
            .lock_ok()
            .accounts
            .iter()
            .any(|a| a.id == id);
        if !known {
            return;
        }
        select(&app, &id);
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            if let Some(webview) = app.get_webview(&label_of(&id)) {
                if webview.url().ok().as_ref() != Some(&url) {
                    let _ = webview.navigate(url);
                }
            }
        }
    });
}

/// Opens a link in the default browser. Only http(s), so a page cannot launch programs.
fn open_external(url: &Url) {
    if !matches!(url.scheme(), "http" | "https") {
        return;
    }
    let s = url.as_str().to_string();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", &s])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(&s).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(&s).spawn();
    }
}

/// "(3) Threads" → 3. Only a number in front counts: a profile's title has the user's name in brackets
/// («Имя (@user22) • Threads»).
fn parse_unread(title: &str) -> u32 {
    title
        .trim_start()
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        .and_then(|(n, _)| n.trim_end_matches('+').parse().ok())
        .unwrap_or(0)
}

fn window_size<R: Runtime>(app: &AppHandle<R>) -> Option<LogicalSize<f64>> {
    let window = app.get_window("main")?;
    let scale = window.scale_factor().unwrap_or(1.0);
    let size = window.inner_size().ok()?.to_logical::<f64>(scale);
    (size.width >= 1.0 && size.height >= 1.0).then_some(size)
}

fn content_bounds<R: Runtime>(app: &AppHandle<R>) -> (LogicalPosition<f64>, LogicalSize<f64>) {
    let size = window_size(app).unwrap_or(LogicalSize::new(1280.0, 820.0));
    (
        LogicalPosition::new(RAIL_WIDTH, 0.0),
        LogicalSize::new((size.width - RAIL_WIDTH).max(100.0), size.height.max(100.0)),
    )
}

fn layout<R: Runtime>(app: &AppHandle<R>) {
    let Some(size) = window_size(app) else {
        return; // minimized
    };
    if let Some(rail) = app.get_webview(RAIL_LABEL) {
        let _ = rail.set_position(LogicalPosition::new(0.0, 0.0));
        let _ = rail.set_size(LogicalSize::new(RAIL_WIDTH, size.height));
    }
    if let Some(w) = app.get_webview(lock::LABEL) {
        let _ = w.set_position(LogicalPosition::new(0.0, 0.0));
        let _ = w.set_size(size);
    }
    let (pos, sz) = content_bounds(app);
    for (label, webview) in app.webviews() {
        if label.starts_with(ACCOUNT_PREFIX) || label == PANEL_LABEL {
            let _ = webview.set_position(pos);
            let _ = webview.set_size(sz);
        }
    }
}

fn local_page<R: Runtime>(app: &AppHandle<R>, label: &str, page: &str) -> WebviewBuilder<R> {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut b = WebviewBuilder::new(label, WebviewUrl::App(page.into()))
        .disable_drag_drop_handler()
        // our own pages need no devices
        .on_permission_request(|_, kind| match kind {
            PermissionKind::Microphone | PermissionKind::Camera => PermissionResponse::Deny,
            _ => PermissionResponse::Default,
        });
    // Same WebView2 environment (and so the same arguments) as the accounts that follow the app's
    // network; accounts with a network of their own have browsers of their own.
    #[cfg(windows)]
    {
        let root = root(app);
        b = b
            .data_directory(webview_root(app))
            .additional_browser_args(&browser_args(root.port));
    }
    #[cfg(not(windows))]
    let _ = app;
    b
}

impl Store {
    fn clean_groups(&mut self) {
        let known = self.accounts.iter().map(|a| a.id.clone()).collect();
        self.groups = std::mem::take(&mut self.groups).cleaned(&known);
    }
}

/// «Тихие часы» of one account, in minutes of the day: its group's, else the common ones.
fn silence<R: Runtime>(app: &AppHandle<R>, id: &str) -> Option<(u32, u32)> {
    let state = app.state::<State>();
    let store = state.store.lock_ok();
    let s = &store.settings;
    let common = night::hours(&s.quiet_from, &s.quiet_to).filter(|_| s.quiet);
    groups::silence(store.groups.of(id), common)
}

/// It is «Тихие часы» now: a sleeping account's new messages raise no notification either.
fn quiet_now<R: Runtime>(app: &AppHandle<R>, id: &str) -> bool {
    silence(app, id)
        .is_some_and(|(from, to)| night::window_key(from, to, night::clock_min()).is_some())
}

/// Registers an account in the live table. A sleeping account gets no webview until it wakes.
fn ensure_live<R: Runtime>(app: &AppHandle<R>, id: &str, asleep: bool) {
    app.state::<State>()
        .live
        .lock_ok()
        .entry(id.to_string())
        .or_insert(Live {
            last_used: (!asleep).then(Instant::now),
            asleep,
            wake_until: None,
            last_check: None,
            checked_at: None,
            held: false,
        });
}

/// Builds the account's webview on first load. Sleeping accounts are only registered.
fn create_account_webview<R: Runtime>(app: &AppHandle<R>, id: &str, visible: bool, asleep: bool) {
    ensure_live(app, id, asleep);
    if asleep {
        return;
    }
    let label = label_of(id);
    let state = app.state::<State>();
    let _building = state.building.lock_ok();
    if app.get_webview(&label).is_some() {
        return;
    }
    let Some(window) = app.get_window("main") else {
        return;
    };
    // A proxy or WireGuard: the account goes online only through it. If it cannot start or the
    // profile cannot move yet, the account stays closed rather than going online without it.
    let root = root(app);
    let (eff, own) = {
        let state = app.state::<State>();
        let store = state.store.lock_ok();
        match store.accounts.iter().find(|a| a.id == id) {
            Some(a) => (effective(&store, a), wants_own(&store, a, root)),
            None => return,
        }
    };
    if !place_profile(app, id) {
        return;
    }
    let rt = tauri::async_runtime::handle();
    // its own lane (Windows: when it has a browser of its own; elsewhere every account has one)
    let own_lane = if cfg!(windows) { own } else { !eff.is_direct() };
    let lane_port = if own_lane && !demo() {
        match net::set_lane(rt.inner(), id, Some(&eff)) {
            Ok(port) => Some(port),
            Err(e) => {
                eprintln!("network: {id}: {e}");
                return;
            }
        }
    } else {
        None
    };
    let proxied = lane_port.is_some() || (cfg!(windows) && !own && root.port.is_some());
    let url = account_url(app, id);
    let settings = settings(app);
    let mut builder = WebviewBuilder::new(&label, WebviewUrl::External(url))
        .initialization_script_for_all_frames(guard::init_script(settings.files))
        .initialization_script(PAGE_SCRIPT)
        .initialization_script_for_all_frames(if proxied { NO_WEBTRANSPORT } else { "" })
        .on_permission_request(|_, kind| guard::permission(kind))
        .on_download(|webview, event| match event {
            DownloadEvent::Requested { destination, .. } => {
                match download_target(webview.app_handle(), destination) {
                    Some(path) => {
                        *destination = path;
                        true
                    }
                    None => false,
                }
            }
            _ => true,
        })
        // HTML5 drag-and-drop of photos and videos into a post, like in a browser.
        .disable_drag_drop_handler()
        .on_navigation(|url| {
            if !page_scheme(url) {
                // barcelona://, ms-…: and other app links would start another program
                false
            } else if let Some(to) = link_out(url) {
                open_external(&to);
                false
            } else if demo() || host_allowed(url) {
                true
            } else {
                open_external(url);
                false
            }
        })
        .on_new_window({
            let app = app.clone();
            let id = id.to_string();
            move |url, _features| {
                if let Some(to) = link_out(&url) {
                    open_external(&to);
                    NewWindowResponse::Deny
                } else if is_threads(&url) {
                    // «Open in new tab»: this account in the app instead of a second Threads in a
                    // browser, which is not signed in there.
                    open_in_app(&app, &id, url);
                    NewWindowResponse::Deny
                } else if is_sign_in(&url) {
                    NewWindowResponse::Allow
                } else {
                    open_external(&url);
                    NewWindowResponse::Deny
                }
            }
        })
        .on_document_title_changed({
            let id = id.to_string();
            move |webview: Webview<R>, title: String| {
                let app = webview.app_handle();
                if !beat_title(app, &id, &title) && !hotkey_title(app, &title) {
                    on_title(app, &id, &title)
                }
            }
        });

    #[cfg(windows)]
    {
        builder = if own {
            // a browser of its own, whose only way out is the account's lane
            builder
                .data_directory(own_root(app, id))
                .additional_browser_args(&browser_args(lane_port))
        } else {
            builder
                .data_directory(webview_root(app))
                .additional_browser_args(&browser_args(root.port))
        };
        if let Some(bytes) = id_bytes(id) {
            builder = builder.profile_identifier(bytes);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (webview_root(app), own);
        builder = builder.data_directory(profile_dir(app, id));
        if let Some(port) = lane_port {
            if let Ok(url) = format!("socks5://127.0.0.1:{port}").parse() {
                builder = builder.proxy_url(url);
            }
        }
    }

    let (pos, size) = content_bounds(app);
    match window.add_child(builder, pos, size) {
        Ok(webview) => {
            if !visible {
                let _ = webview.hide();
            }
            if settings.zoom != 100 {
                let _ = webview.set_zoom(settings.zoom as f64 / 100.0);
            }
            #[cfg(windows)]
            watch_process_failures(app, &webview, id);
            watch_loaded(app, id);
        }
        Err(e) => eprintln!("cannot create webview for {id}: {e}"),
    }
}

/// In every account page: the slide-in when the account is opened, and Ctrl+K (the account finder), which
/// reaches the app through the page's title.
const PAGE_SCRIPT: &str = include_str!("page.js");

/// Ctrl+K in an account page (PAGE_SCRIPT reports it through the title): the account finder.
fn hotkey_title<R: Runtime>(app: &AppHandle<R>, title: &str) -> bool {
    if !title.starts_with("\u{2063}HVK:") {
        return false;
    }
    let app = app.clone();
    std::thread::spawn(move || open_panel_for(&app, None, Some("switch".into())));
    true
}

/// What to do when a page process of an account fails (WebView2 ProcessFailed), as in Hovi Space.
#[derive(Debug, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
enum Recovery {
    /// the page process crashed, was killed (out of memory) or hangs: load the page again
    Reload,
    /// the account's browser process is gone: build the account's page again
    Restart,
    /// failed again and again within a few minutes: the account sleeps until it is opened
    Sleep,
    /// GPU, utility and other helper processes: WebView2 starts them again by itself
    Nothing,
}

/// Failures within this time count together; more than `MAX_FAILURES` put the account to sleep.
#[cfg_attr(not(windows), allow(dead_code))]
const FAILURE_WINDOW: Duration = Duration::from_secs(180);
const MAX_FAILURES: usize = 3;

#[cfg_attr(not(windows), allow(dead_code))]
fn recovery_for(kind: i32, recent_failures: usize) -> Recovery {
    // COREWEBVIEW2_PROCESS_FAILED_KIND: 0 browser exited, 1 render exited, 2 render unresponsive,
    // 3 frame render exited, 4 utility, 5 sandbox helper, 6 gpu, 7 ppapi plugin, 8 ppapi broker
    let base = match kind {
        0 => Recovery::Restart,
        1 | 2 => Recovery::Reload,
        _ => return Recovery::Nothing,
    };
    if recent_failures > MAX_FAILURES {
        Recovery::Sleep
    } else {
        base
    }
}

/// Without this a crashed or hung account page stays white or frozen until the app is restarted;
/// with many accounts Windows kills page processes when memory runs short. Other accounts never
/// notice: each has its own page process.
#[cfg(windows)]
fn watch_process_failures<R: Runtime>(app: &AppHandle<R>, webview: &Webview<R>, id: &str) {
    let app = app.clone();
    let id = id.to_string();
    let _ = webview.with_webview(move |pw| {
        use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_PROCESS_FAILED_KIND;
        use webview2_com::ProcessFailedEventHandler;
        let Ok(core) = (unsafe { pw.controller().CoreWebView2() }) else {
            return;
        };
        let failures: std::sync::Arc<Mutex<Vec<Instant>>> = Default::default();
        let handler = ProcessFailedEventHandler::create(Box::new(move |sender, args| {
            let Some(args) = args else { return Ok(()) };
            let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
            unsafe { args.ProcessFailedKind(&mut kind)? };
            let recent = {
                let mut list = failures.lock_ok();
                let now = Instant::now();
                list.retain(|t| now.duration_since(*t) < FAILURE_WINDOW);
                if matches!(kind.0, 0..=2) {
                    list.push(now);
                }
                list.len()
            };
            match recovery_for(kind.0, recent) {
                Recovery::Nothing => {}
                Recovery::Reload => {
                    if let Some(core) = sender {
                        unsafe {
                            let _ = core.Reload();
                        }
                    }
                    watch_loaded(&app, &id);
                }
                Recovery::Restart => {
                    let (app, id) = (app.clone(), id.clone());
                    std::thread::spawn(move || rebuild_account(&app, &id));
                }
                Recovery::Sleep => {
                    let (app, id) = (app.clone(), id.clone());
                    std::thread::spawn(move || {
                        set_asleep(&app, &id, true);
                        notify_changed(&app);
                    });
                }
            }
            Ok(())
        }));
        let mut token = 0i64;
        unsafe {
            let _ = core.add_ProcessFailed(&handler, &mut token);
        }
    });
}

fn on_title<R: Runtime>(app: &AppHandle<R>, id: &str, title: &str) {
    let state = app.state::<State>();
    {
        let live = state.live.lock_ok();
        // An unloaded page says nothing about the account: keep its last known counter.
        if live.get(id).is_none_or(|l| l.asleep) || title.is_empty() || title == BLANK {
            return;
        }
    }
    let n = parse_unread(title);
    let previous = state.unread.lock_ok().insert(id.to_string(), n);
    let tell = {
        let young = state
            .watch
            .lock_ok()
            .get(id)
            .and_then(|w| w.loaded_at)
            .is_some_and(|t| t.elapsed() < FIRST_COUNT);
        let seen = in_view(app, id);
        let mut told = state.told.lock_ok();
        let (now, tell) = to_tell(told.get(id).copied(), n, seen, young);
        match now {
            Some(v) => told.insert(id.to_string(), v),
            None => told.remove(id),
        };
        tell
    };
    let checking = {
        let mut live = state.live.lock_ok();
        let l = live.get_mut(id);
        let checking = l
            .as_ref()
            .is_some_and(|l| l.wake_until.is_some_and(|t| t > Instant::now()));
        if let Some(l) = l {
            l.checked_at = Some(now_secs());
        }
        checking
    };
    if tell && settings(app).notifications && !quiet_now(app, id) {
        let name = state
            .store
            .lock_ok()
            .accounts
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.name.clone())
            .unwrap_or_default();
        let _ = app
            .notification()
            .builder()
            .title(format!("{APP_NAME} · {name}"))
            .body(format!("Новое в Threads. Непрочитанных: {n}"))
            .show();
    }
    if previous != Some(n) || checking {
        notify_changed(app);
    }
}

/// The first counter this soon after a page loads is old news, not a new event.
const FIRST_COUNT: Duration = Duration::from_secs(40);

/// Whether a counter of `n` is worth a notification, and the number to remember as told. `told`: the number
/// told last (`None` = nothing known in this run); `seen`: the user looks at this account now;
/// `young`: its page has just loaded. A zero does not reset `told` by itself: every page starts
/// with a title without a number.
fn to_tell(told: Option<u32>, n: u32, seen: bool, young: bool) -> (Option<u32>, bool) {
    if seen {
        return (Some(n), false);
    }
    if n == 0 {
        return (told, false);
    }
    match told {
        None if young => (Some(n), false),
        None => (Some(n), true),
        Some(t) => (Some(n), n > t),
    }
}

/// The user looks at this account now: its page is shown and the window is in front.
fn in_view<R: Runtime>(app: &AppHandle<R>, id: &str) -> bool {
    let focused = app
        .get_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false);
    focused && is_shown(app, id)
}

/// Shows the active account (or the settings panel), hides everything else.
fn show_current<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<State>();
    let panel_open = *state.panel_open.lock_ok();
    let want = state.store.lock_ok().active.as_deref().map(label_of);
    let locked = lock::is_locked(app);
    let target = if locked {
        None
    } else if panel_open {
        Some(PANEL_LABEL.to_string())
    } else {
        want.clone()
    };
    let changed = {
        let mut shown = state.shown.lock_ok();
        let changed = *shown != target;
        shown.clone_from(&target);
        changed
    };
    for (label, webview) in app.webviews() {
        if label == RAIL_LABEL {
            let _ = if locked {
                webview.hide()
            } else {
                webview.show()
            };
        } else if label == PANEL_LABEL {
            if panel_open && !locked {
                let _ = webview.show();
                let _ = webview.set_focus();
            } else {
                let _ = webview.hide();
            }
        } else if label.starts_with(ACCOUNT_PREFIX) {
            if !panel_open && !locked && Some(&label) == want.as_ref() {
                let _ = webview.show();
                let _ = webview.set_focus();
                // another account or back from the settings: the page slides in (page.js)
                if changed {
                    let _ = webview.eval("window.__hvEnter && window.__hvEnter()");
                }
            } else {
                let _ = webview.hide();
            }
        }
    }
}

fn set_asleep<R: Runtime>(app: &AppHandle<R>, id: &str, asleep: bool) {
    {
        let state = app.state::<State>();
        let mut live = state.live.lock_ok();
        let Some(l) = live.get_mut(id) else {
            return;
        };
        if l.asleep == asleep {
            return;
        }
        l.asleep = asleep;
    }
    let Some(webview) = app.get_webview(&label_of(id)) else {
        if !asleep {
            // Not loaded since start: build it now, hidden (show_current decides what is shown).
            create_account_webview(app, id, false, false);
            show_current(app);
        }
        return;
    };
    let url = if asleep {
        watch_unloaded(app, id);
        BLANK.parse().expect("valid url")
    } else {
        watch_loaded(app, id);
        account_url(app, id)
    };
    let _ = webview.navigate(url);
}

/// Which accounts stay loaded right now.
fn awake_set(store: &Store, live: &HashMap<String, Live>, now: Instant) -> Vec<String> {
    let s = &store.settings;
    // put to sleep for memory: only opening it or a check loads it again
    let held = |id: &String| {
        Some(id) != store.active.as_ref()
            && live
                .get(id)
                .is_some_and(|l| l.held && !l.wake_until.is_some_and(|t| t > now))
    };
    if !s.sleep {
        return store
            .accounts
            .iter()
            .filter(|a| !held(&a.id))
            .map(|a| a.id.clone())
            .collect();
    }
    let mut recent: Vec<(&String, Instant)> = live
        .iter()
        .filter(|(id, _)| Some(*id) != store.active.as_ref())
        .filter_map(|(id, l)| Some((id, l.last_used?)))
        .collect();
    recent.sort_by_key(|r| std::cmp::Reverse(r.1));
    let recent: Vec<&String> = recent
        .into_iter()
        .take(s.keep_recent as usize)
        .map(|(id, _)| id)
        .collect();
    let idle = Duration::from_secs(s.sleep_after_min as u64 * 60);
    store
        .accounts
        .iter()
        .filter(|a| !held(&a.id))
        .filter(|a| {
            let l = live.get(&a.id);
            Some(&a.id) == store.active.as_ref()
                || a.keep_awake
                || recent.contains(&&a.id)
                || l.is_some_and(|l| l.wake_until.is_some_and(|t| t > now))
                || l.is_some_and(|l| {
                    !l.asleep && l.last_used.is_some_and(|t| now.duration_since(t) < idle)
                })
        })
        .map(|a| a.id.clone())
        .collect()
}

/// Puts accounts to sleep / wakes them so the loaded set matches `awake_set`.
fn reconcile<R: Runtime>(app: &AppHandle<R>) {
    let now = Instant::now();
    let (awake, ids) = {
        let state = app.state::<State>();
        let store = state.store.lock_ok();
        let live = state.live.lock_ok();
        (
            awake_set(&store, &live, now),
            store
                .accounts
                .iter()
                .map(|a| a.id.clone())
                .collect::<Vec<_>>(),
        )
    };
    let mut changed = false;
    for id in ids {
        let should_sleep = !awake.contains(&id);
        let was = app
            .state::<State>()
            .live
            .lock_ok()
            .get(&id)
            .map(|l| l.asleep);
        if was.is_some_and(|w| w != should_sleep) {
            set_asleep(app, &id, should_sleep);
            changed = true;
        }
    }
    if changed {
        notify_changed(app);
    }
}

/// Every check interval: loads the sleeping accounts checked longest ago, for `CHECK_SECS`.
/// «Проверить сейчас» (`force`) queues every sleeping account and wakes `FORCE_AT_ONCE` at a time,
/// so 30 accounts never load in the same second. No checks start while the computer is offline (a
/// page loaded then shows only an error) or memory is short (memory_guard).
fn sleep_tick<R: Runtime>(app: &AppHandle<R>, force: bool) {
    let s = settings(app);
    let state = app.state::<State>();
    let now = Instant::now();
    let memory = memory_load();
    memory_guard(app, memory, now);
    let offline = is_offline(app, now);
    let due = {
        let mut last = state.last_cycle.lock_ok();
        let interval = Duration::from_secs(s.check_every_min as u64 * 60);
        // offline: the check waits for the network instead of being spent on error pages
        let due = !offline && (force || last.is_none_or(|t| now.duration_since(t) >= interval));
        if due {
            *last = Some(now);
        }
        due
    };
    if s.sleep && !offline {
        let mut live = state.live.lock_ok();
        let mut queue = state.check_queue.lock_ok();
        if force {
            let mut sleeping: Vec<(&String, &Live)> =
                live.iter().filter(|(_, l)| l.asleep).collect();
            sleeping.sort_by_key(|(_, l)| l.last_check);
            *queue = sleeping.into_iter().map(|(id, _)| id.clone()).collect();
        }
        let checking = live
            .values()
            .filter(|l| l.asleep && l.wake_until.is_some_and(|t| t > now))
            .count();
        let mut wake: Vec<String> = Vec::new();
        if !queue.is_empty() {
            // the queue of «Проверить сейчас»: up to FORCE_AT_ONCE pages at a time
            let room = check_slots(FORCE_AT_ONCE, memory).saturating_sub(checking);
            while wake.len() < room && !queue.is_empty() {
                let id = queue.remove(0);
                if live.get(&id).is_some_and(|l| l.asleep) {
                    wake.push(id);
                }
            }
        } else if due {
            let mut sleeping: Vec<(&String, &Live)> =
                live.iter().filter(|(_, l)| l.asleep).collect();
            sleeping.sort_by_key(|(_, l)| l.last_check);
            wake = sleeping
                .into_iter()
                .take(check_slots(CHECK_BATCH, memory))
                .map(|(id, _)| id.clone())
                .collect();
        }
        for id in wake {
            if let Some(l) = live.get_mut(&id) {
                l.wake_until = Some(now + Duration::from_secs(CHECK_SECS));
                l.last_check = Some(now);
            }
        }
    }
    reconcile(app);
}

/// «Проверить сейчас» wakes at most this many sleeping accounts at the same time.
const FORCE_AT_ONCE: usize = 3;

/// How many sleeping accounts a check may wake at once with `memory` percent of the computer's
/// memory in use (as Hovi Space's patrol_plan): one less from `MEMORY_BUSY`, none from
/// `MEMORY_NO_CHECKS` (the check waits until memory frees up).
fn check_slots(slots: usize, memory: Option<u32>) -> usize {
    match memory {
        Some(m) if m >= MEMORY_NO_CHECKS => 0,
        Some(m) if m >= MEMORY_BUSY => slots.saturating_sub(1).max(1),
        _ => slots,
    }
}

const MEMORY_BUSY: u32 = 65;
const MEMORY_NO_CHECKS: u32 = 75;
/// From this much memory in use the awake account not opened for longest goes to sleep, one every
/// tick (10 s), even with the sleep mode off.
const MEMORY_HIGH: u32 = 88;

/// Share of the computer's memory in use, in percent (Windows), or None where it is not known.
fn memory_load() -> Option<u32> {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[allow(dead_code)]
        struct MemoryStatusEx {
            length: u32,
            memory_load: u32,
            total_phys: u64,
            avail_phys: u64,
            total_page_file: u64,
            avail_page_file: u64,
            total_virtual: u64,
            avail_virtual: u64,
            avail_extended_virtual: u64,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GlobalMemoryStatusEx(buffer: *mut MemoryStatusEx) -> i32;
        }
        // SAFETY: a plain C struct, all zero is valid; the size is set as the call requires.
        let mut m: MemoryStatusEx = unsafe { std::mem::zeroed() };
        m.length = std::mem::size_of::<MemoryStatusEx>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
            return Some(m.memory_load);
        }
    }
    None
}

/// Guards the computer against running out of memory with many awake accounts (as in Hovi
/// Space): while memory use is `MEMORY_HIGH` or more, background checks end first, then at each
/// tick the awake account not opened for longest that may sleep goes to sleep. It loads again
/// when it is opened.
fn memory_guard<R: Runtime>(app: &AppHandle<R>, memory: Option<u32>, now: Instant) {
    let Some(load) = memory.filter(|m| *m >= MEMORY_HIGH) else {
        return;
    };
    let state = app.state::<State>();
    let victim = {
        let store = state.store.lock_ok();
        let mut live = state.live.lock_ok();
        state.check_queue.lock_ok().clear();
        let mut ended = false;
        for l in live.values_mut() {
            if l.asleep && l.wake_until.is_some_and(|t| t > now) {
                l.wake_until = None;
                ended = true;
            }
        }
        if ended {
            None
        } else {
            let mut candidates: Vec<(&String, &Live)> = live
                .iter()
                .filter(|(id, l)| {
                    !l.asleep
                        && Some(*id) != store.active.as_ref()
                        && store.accounts.iter().any(|a| &a.id == *id && !a.keep_awake)
                })
                .collect();
            candidates.sort_by_key(|(_, l)| l.last_used);
            let victim = candidates.first().map(|(id, _)| (*id).clone());
            if let Some(l) = victim.as_ref().and_then(|id| live.get_mut(id)) {
                // not «recent» any more, and held asleep, so reconcile does not wake it again
                l.last_used = None;
                l.wake_until = None;
                l.held = true;
            }
            victim
        }
    };
    if let Some(id) = victim {
        log_line(&format!("memory {load}% in use: {id} put to sleep"));
        set_asleep(app, &id, true);
        notify_changed(app);
    }
}

// ---------- blank / stuck page watchdog ----------
//
// An awake account page can die without WebView2 saying so (ProcessFailed covers crashed page
// processes only): it stays white, on about:blank, on a network error page after a proxy hiccup,
// or Threads never finishes loading. Every `BEAT_EVERY` the page is asked for a sign of life
// through the title channel (`BEAT_JS` → "\u{2063}HVP:<ui><online>"); one that does not answer for
// `BEAT_SILENT`, or answers but shows no Threads for `STUCK_AFTER`, is loaded again, with a longer
// grace after each reload; more than `WATCH_MAX` reloads within `WATCH_WINDOW` put the account to
// sleep (the open one is just left alone). Model: Hivogram's frameWatchdog.ts.

const BEAT_TAG: &str = "\u{2063}HVP:";
/// The page answers with 1/0 «Threads shows something» (https, a real DOM) and 1/0 «online».
const BEAT_JS: &str = r#"(() => { try { const t = document.title; if (t.startsWith('\u2063')) return; const b = document.body; const n = b ? b.getElementsByTagName('*').length : 0; const ui = location.protocol === 'https:' && n >= 8 ? 1 : 0; document.title = '\u2063HVP:' + ui + (navigator.onLine ? 1 : 0); setTimeout(() => { if (document.title.startsWith('\u2063HVP:')) document.title = t; }, 30); } catch (_) {} })();"#;
const BEAT_EVERY: Duration = Duration::from_secs(15);
/// No answer for this long (4 asks) after the grace: the page hangs or is gone.
const BEAT_SILENT: Duration = Duration::from_secs(60);
/// After a (re)load the page is not judged for this long, plus `WATCH_BACKOFF` per recent reload.
const WATCH_GRACE: Duration = Duration::from_secs(45);
const WATCH_BACKOFF: Duration = Duration::from_secs(60);
/// Answers but shows no Threads (blank, about:blank, an error page) this long after the load.
const STUCK_AFTER: Duration = Duration::from_secs(120);
const WATCH_WINDOW: Duration = Duration::from_secs(600);
const WATCH_MAX: usize = 3;

/// "\u{2063}HVP:…" from an account page: its sign of life.
fn beat_title<R: Runtime>(app: &AppHandle<R>, id: &str, title: &str) -> bool {
    let Some(rest) = title.strip_prefix(BEAT_TAG) else {
        return false;
    };
    let b = rest.as_bytes();
    if let Some(w) = app.state::<State>().watch.lock_ok().get_mut(id) {
        w.last_beat = Some(Instant::now());
        w.ui_ok = b.first() == Some(&b'1');
        w.online = b.get(1) != Some(&b'0');
    }
    true
}

/// The account's page starts loading Threads now.
fn watch_loaded<R: Runtime>(app: &AppHandle<R>, id: &str) {
    let state = app.state::<State>();
    let mut watch = state.watch.lock_ok();
    let w = watch.entry(id.to_string()).or_default();
    w.loaded_at = Some(Instant::now());
    w.last_ask = None;
    w.last_beat = None;
    w.ui_ok = false;
    w.online = true;
}

/// The account's page went to sleep (about:blank on purpose): nothing to watch.
fn watch_unloaded<R: Runtime>(app: &AppHandle<R>, id: &str) {
    if let Some(w) = app.state::<State>().watch.lock_ok().get_mut(id) {
        w.loaded_at = None;
        w.last_beat = None;
    }
}

/// The computer is offline: pages that answered lately all say so (navigator.onLine). Unknown
/// (no page answered) counts as online.
fn is_offline<R: Runtime>(app: &AppHandle<R>, now: Instant) -> bool {
    let state = app.state::<State>();
    let watch = state.watch.lock_ok();
    let mut recent = watch
        .values()
        .filter(|w| {
            w.loaded_at.is_some()
                && w.last_beat
                    .is_some_and(|t| now.duration_since(t) < BEAT_SILENT)
        })
        .peekable();
    recent.peek().is_some() && recent.all(|w| !w.online)
}

/// What the watchdog does with one page.
#[derive(Debug, PartialEq)]
enum WatchVerdict {
    Fine,
    Reload,
    /// reloaded too often lately: sleep (or leave the open account alone)
    GiveUp,
}

fn watch_verdict(w: &Watch, now: Instant, offline: bool) -> WatchVerdict {
    let Some(loaded) = w.loaded_at else {
        return WatchVerdict::Fine;
    };
    let recent = w
        .reloads
        .iter()
        .filter(|t| now.duration_since(**t) < WATCH_WINDOW)
        .count();
    let grace = WATCH_GRACE + WATCH_BACKOFF * recent as u32;
    let age = now.duration_since(loaded);
    // offline: an error page or a stalled load says nothing about the page
    if age < grace || offline || (w.last_beat.is_some() && !w.online) {
        return WatchVerdict::Fine;
    }
    let silent = w
        .last_beat
        .is_none_or(|t| now.duration_since(t) >= BEAT_SILENT);
    let stuck = !w.ui_ok && age >= grace.max(STUCK_AFTER);
    if !(silent || stuck) {
        WatchVerdict::Fine
    } else if recent >= WATCH_MAX {
        WatchVerdict::GiveUp
    } else {
        WatchVerdict::Reload
    }
}

/// Every tick (10 s): asks awake pages for a sign of life and reloads the dead or stuck ones.
fn watch_tick<R: Runtime>(app: &AppHandle<R>) {
    if demo() {
        return;
    }
    let now = Instant::now();
    let offline = is_offline(app, now);
    let state = app.state::<State>();
    let (active, ids): (Option<String>, Vec<String>) = {
        let store = state.store.lock_ok();
        let live = state.live.lock_ok();
        (
            store.active.clone(),
            live.iter()
                .filter(|(_, l)| !l.asleep)
                .map(|(id, _)| id.clone())
                .collect(),
        )
    };
    for id in ids {
        let Some(webview) = app.get_webview(&label_of(&id)) else {
            continue;
        };
        let (ask, verdict) = {
            let mut watch = state.watch.lock_ok();
            let Some(w) = watch.get_mut(&id) else {
                continue;
            };
            w.reloads.retain(|t| now.duration_since(*t) < WATCH_WINDOW);
            let verdict = watch_verdict(w, now, offline);
            let ask = w.loaded_at.is_some()
                && w.last_ask
                    .is_none_or(|t| now.duration_since(t) >= BEAT_EVERY);
            if ask {
                w.last_ask = Some(now);
            }
            match verdict {
                WatchVerdict::Reload => w.reloads.push(now),
                // the open account stays as it is: judged again after the grace, reloaded
                // once the old reloads leave the window
                WatchVerdict::GiveUp => w.loaded_at = Some(now),
                WatchVerdict::Fine => {}
            }
            (ask, verdict)
        };
        match verdict {
            WatchVerdict::Fine => {
                if ask {
                    let _ = webview.eval(BEAT_JS);
                }
            }
            WatchVerdict::Reload => {
                log_line(&format!(
                    "page of {id} shows nothing / does not answer: reloaded"
                ));
                reload(app, &id);
            }
            WatchVerdict::GiveUp => {
                log_line(&format!(
                    "page of {id} keeps failing: watchdog gives up for now"
                ));
                if active.as_deref() != Some(id.as_str()) {
                    set_asleep(app, &id, true);
                    notify_changed(app);
                }
            }
        }
    }
}

fn downloads_dir<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    let base = app
        .path()
        .download_dir()
        .or_else(|_| app.path().home_dir().map(|h| h.join("Downloads")))
        .ok()?;
    Some(base.join(APP_NAME))
}

/// Every download lands in Downloads\Hivo Threads under the name the page suggested (cleaned),
/// never over an existing file.
fn download_target<R: Runtime>(app: &AppHandle<R>, suggested: &std::path::Path) -> Option<PathBuf> {
    let dir = downloads_dir(app)?;
    std::fs::create_dir_all(&dir).ok()?;
    let name = guard::safe_file_name(
        &suggested
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
    );
    let path = std::path::Path::new(&name);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut candidate = dir.join(&name);
    let mut i = 1;
    while candidate.exists() && i < 1000 {
        candidate = dir.join(format!("{stem} ({i}){ext}"));
        i += 1;
    }
    Some(candidate)
}

/// Re-creates every account webview, so a changed init script takes effect.
fn rebuild_webviews<R: Runtime>(app: &AppHandle<R>) {
    let ids: Vec<(String, bool)> = {
        let state = app.state::<State>();
        let store = state.store.lock_ok();
        let live = state.live.lock_ok();
        store
            .accounts
            .iter()
            .map(|a| (a.id.clone(), live.get(&a.id).is_some_and(|l| l.asleep)))
            .collect()
    };
    for (label, webview) in app.webviews() {
        if label.starts_with(ACCOUNT_PREFIX) {
            let _ = webview.close();
        }
    }
    let app = app.clone();
    // Closing is asynchronous: give WebView2 a moment before the same labels are used again.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        for (id, asleep) in &ids {
            create_account_webview(&app, id, false, *asleep);
        }
        show_current(&app);
    });
}

/// Re-creates one account's webview (its browser process has gone).
#[cfg_attr(not(windows), allow(dead_code))]
fn rebuild_account<R: Runtime>(app: &AppHandle<R>, id: &str) {
    let Some(w) = app.get_webview(&label_of(id)) else {
        return;
    };
    let _ = w.close();
    let app = app.clone();
    let id = id.to_string();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        let asleep = app
            .state::<State>()
            .live
            .lock_ok()
            .get(&id)
            .is_some_and(|l| l.asleep);
        create_account_webview(&app, &id, false, asleep);
        show_current(&app);
    });
}

fn open_folder(path: &std::path::Path) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer").arg(path).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(path).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(path).spawn();
    }
}

/// Brings the window back: from the tray, or for a second start of the app.
fn show_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(w) = app.get_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
    lock::refocus(app);
}

/// The icon near the clock: a click opens the window, its menu also quits the app.
fn tray<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let menu = MenuBuilder::new(app)
        .item(&MenuItemBuilder::with_id("tray_show", format!("Открыть {APP_NAME}")).build(app)?)
        .item(&MenuItemBuilder::with_id("tray_quit", "Выйти").build(app)?)
        .build()?;
    let mut icon = TrayIconBuilder::with_id("tray")
        .tooltip(APP_NAME)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id().as_ref() {
            "tray_show" => show_window(app),
            "tray_quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                show_window(tray.app_handle());
            }
        });
    if let Some(i) = app.default_window_icon().cloned() {
        icon = icon.icon(i);
    }
    icon.build(app)?;
    Ok(())
}

/// «Запускать вместе с Windows»: HKCU\...\Run, nothing else is touched.
fn set_autostart(on: bool) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let mut cmd = std::process::Command::new("reg");
        if on {
            let Ok(exe) = std::env::current_exe() else {
                return;
            };
            cmd.args([
                "add",
                KEY,
                "/v",
                APP_NAME,
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{}\"", exe.display()),
                "/f",
            ]);
        } else {
            cmd.args(["delete", KEY, "/v", APP_NAME, "/f"]);
        }
        let _ = cmd.creation_flags(CREATE_NO_WINDOW).status();
    }
    #[cfg(not(windows))]
    let _ = on;
}

/// Checks for an update off the UI thread; `manual` also reports "no update" / errors.
fn check_update<R: Runtime>(app: &AppHandle<R>, manual: bool) {
    let app = app.clone();
    std::thread::spawn(move || {
        let result = update::check();
        match &result {
            Ok(found) => {
                *app.state::<State>().update.lock_ok() = found.clone();
                notify_changed(&app);
            }
            Err(e) => eprintln!("update check failed: {e}"),
        }
        if manual {
            let text = match result {
                Ok(Some(u)) => format!(
                    "Есть обновление: {} (сборка {}). Нажмите «Установить».",
                    u.version, u.build
                ),
                Ok(None) => format!(
                    "Установлена последняя версия: {} (сборка {}).",
                    update::current_version(),
                    update::current_build()
                ),
                Err(e) => format!("Не удалось проверить обновления: {e}"),
            };
            let _ = app.emit("notice", text);
        }
    });
}

fn snapshot<R: Runtime>(app: &AppHandle<R>) -> Snapshot {
    let state = app.state::<State>();
    let store = state.store.lock_ok();
    let unread = state.unread.lock_ok();
    let live = state.live.lock_ok();
    let pending = state.update.lock_ok().clone();
    let panel_open = *state.panel_open.lock_ok();
    let net_restart = state.net_restart.lock_ok().clone();
    let root = *state.root.lock_ok();
    let pool_wait = state.pool_wait.lock_ok().clone();
    let pool_short = state.pool_short.lock_ok().clone();
    let now = Instant::now();
    Snapshot {
        accounts: store
            .accounts
            .iter()
            .map(|a| {
                let l = live.get(&a.id);
                AccountView {
                    id: a.id.clone(),
                    name: a.name.clone(),
                    color: a.color.clone(),
                    unread: unread.get(&a.id).copied().unwrap_or(0),
                    keep_awake: a.keep_awake,
                    asleep: l.is_some_and(|l| l.asleep),
                    checking: l.is_some_and(|l| l.wake_until.is_some_and(|t| t > now)),
                    checked_at: l.and_then(|l| l.checked_at),
                    net: a.net.as_ref().map(Net::view),
                    net_now: effective(&store, a).view(),
                    net_waiting: cfg!(windows) && wants_own(&store, a, root) != a.own_home,
                    net_restart: net_restart.contains(&a.id),
                    pool: a.pool.then(|| {
                        store.pool.badge(
                            &a.id,
                            pool_short.get(&a.id).copied(),
                            pool_wait.get(&a.id).map(String::as_str),
                        )
                    }),
                }
            })
            .collect(),
        active: store.active.clone(),
        groups: store.groups.clone(),
        update: pending,
        settings: store.settings.clone(),
        panel_open,
        save_problem: SAVE_PROBLEM
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone(),
        lock: lock::view(app),
        app_net: store.net.clone().unwrap_or(Net::Direct).view(),
        pool: store.pool.view(),
        version: update::current_version().to_string(),
        build: update::current_build(),
    }
}

fn notify_changed<R: Runtime>(app: &AppHandle<R>) {
    let snap = snapshot(app);
    let total: u32 = snap.accounts.iter().map(|a| a.unread).sum();
    if let Some(window) = app.get_window("main") {
        let title = if total > 0 {
            format!("{APP_NAME} ({total})")
        } else {
            APP_NAME.to_string()
        };
        let _ = window.set_title(&title);
    }
    let _ = app.emit_to(RAIL_LABEL, "state", snap.clone());
    let _ = app.emit_to(PANEL_LABEL, "state", snap);
}

/// The account's page is shown on screen now (the active account, settings closed).
fn is_shown<R: Runtime>(app: &AppHandle<R>, id: &str) -> bool {
    let state = app.state::<State>();
    let open = *state.panel_open.lock_ok();
    !open && !lock::is_locked(app) && state.store.lock_ok().active.as_deref() == Some(id)
}

// ---------- commands (our local pages only) ----------

fn from_ui<R: Runtime>(webview: &Webview<R>) -> Result<(), String> {
    if [RAIL_LABEL, PANEL_LABEL].contains(&webview.label()) {
        Ok(())
    } else {
        Err("forbidden".into())
    }
}

#[tauri::command(async)]
fn state_get<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Result<Snapshot, String> {
    from_ui(&webview)?;
    Ok(snapshot(&app))
}

fn select<R: Runtime>(app: &AppHandle<R>, id: &str) {
    let state = app.state::<State>();
    {
        let mut store = state.store.lock_ok();
        if let Some(prev) = store.active.clone() {
            if let Some(l) = state.live.lock_ok().get_mut(&prev) {
                l.last_used = Some(Instant::now());
            }
        }
        store.active = Some(id.to_string());
        store.groups.reveal(id);
        save_store(app, &store);
    }
    *state.panel_open.lock_ok() = false;
    if let Some(l) = state.live.lock_ok().get_mut(id) {
        l.last_used = Some(Instant::now());
        l.held = false;
    }
    set_asleep(app, id, false);
    show_current(app);
    reconcile(app);
    notify_changed(app);
}

/// Adds an account. `net`: its network before the first sign-in (`None` = as the app); `name`: what
/// to call it.
#[tauri::command(async)]
fn account_add<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    net: Option<Net>,
    name: Option<String>,
    pool: Option<bool>,
) -> Result<String, String> {
    from_ui(&webview)?;
    let net = net.map(Net::normalized).transpose()?;
    let pool = pool.unwrap_or(false);
    let name: Option<String> = name
        .map(|n| n.trim().chars().take(40).collect())
        .filter(|n: &String| !n.is_empty());
    let state = app.state::<State>();
    let id = {
        let mut store = state.store.lock_ok();
        if store.accounts.len() >= MAX_ACCOUNTS {
            return Err(format!("Не больше {MAX_ACCOUNTS} аккаунтов"));
        }
        let id = new_id();
        let n = store.accounts.len();
        store.accounts.push(Account {
            id: id.clone(),
            name: name.unwrap_or_else(|| format!("Аккаунт {}", n + 1)),
            color: COLORS[n % COLORS.len()].to_string(),
            keep_awake: false,
            net,
            own_home: false,
            pool,
        });
        // a new account joins the group on the rail: it would not be seen there otherwise
        let shown = store.groups.current.clone();
        store.groups.put(&id, &shown);
        if pool {
            // its exit before the first sign-in: Threads sees that IP from the start
            pool_take(&app, &mut store, &id, "");
        }
        save_store(&app, &store);
        id
    };
    create_account_webview(&app, &id, false, false);
    select(&app, &id);
    Ok(id)
}

#[tauri::command(async)]
fn account_select<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: String,
) -> Result<(), String> {
    from_ui(&webview)?;
    if !app
        .state::<State>()
        .store
        .lock_ok()
        .accounts
        .iter()
        .any(|a| a.id == id)
    {
        return Err("unknown account".into());
    }
    create_account_webview(&app, &id, false, false);
    select(&app, &id);
    Ok(())
}

#[derive(Deserialize)]
struct AccountPatch {
    name: Option<String>,
    color: Option<String>,
    keep_awake: Option<bool>,
}

#[tauri::command(async)]
fn account_update<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: String,
    patch: AccountPatch,
) -> Result<(), String> {
    from_ui(&webview)?;
    {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        let Some(a) = store.accounts.iter_mut().find(|a| a.id == id) else {
            return Err("unknown account".into());
        };
        if let Some(name) = patch.name {
            let name: String = name.trim().chars().take(40).collect();
            if !name.is_empty() {
                a.name = name;
            }
        }
        if let Some(color) = patch.color {
            let ok = color.len() == 7
                && color.starts_with('#')
                && color[1..].chars().all(|c| c.is_ascii_hexdigit());
            if ok {
                a.color = color;
            }
        }
        if let Some(k) = patch.keep_awake {
            a.keep_awake = k;
        }
        save_store(&app, &store);
    }
    reconcile(&app);
    notify_changed(&app);
    Ok(())
}

#[tauri::command(async)]
fn account_reload<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: String,
) -> Result<(), String> {
    from_ui(&webview)?;
    reload(&app, &id);
    Ok(())
}

fn reload<R: Runtime>(app: &AppHandle<R>, id: &str) {
    let asleep = app
        .state::<State>()
        .live
        .lock_ok()
        .get(id)
        .is_some_and(|l| l.asleep);
    if !asleep {
        if let Some(w) = app.get_webview(&label_of(id)) {
            watch_loaded(app, id);
            let _ = w.navigate(account_url(app, id));
        }
    }
}

/// Sets the network of an account (`id`), or of the whole app (`id` = None). `net` = None: the
/// account follows the app again / the app goes straight.
#[tauri::command(async)]
fn net_set<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: Option<String>,
    net: Option<Net>,
) -> Result<(), String> {
    from_ui(&webview)?;
    let net = net.map(Net::normalized).transpose()?;
    let touched: Vec<String> = {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        let touched = match &id {
            Some(id) => {
                let Some(a) = store.accounts.iter_mut().find(|a| &a.id == id) else {
                    return Err("unknown account".into());
                };
                if a.net == net && !a.pool {
                    return Ok(());
                }
                a.net = net;
                // a network chosen by hand: the account leaves the pool
                a.pool = false;
                store.pool.leave(id);
                vec![id.clone()]
            }
            None => {
                let net = net.filter(|n| !n.is_direct());
                if store.net == net {
                    return Ok(());
                }
                store.net = net;
                store
                    .accounts
                    .iter()
                    .filter(|a| own_net(&store, a).is_none())
                    .map(|a| a.id.clone())
                    .collect()
            }
        };
        save_store(&app, &store);
        touched
    };
    if id.is_none() {
        // the shared browser's lane follows the app at once
        if root(&app).port.is_some() {
            let app_net = app
                .state::<State>()
                .store
                .lock_ok()
                .net
                .clone()
                .unwrap_or(Net::Direct);
            net::set_lane(
                tauri::async_runtime::handle().inner(),
                net::APP_LANE,
                Some(&app_net),
            )?;
        }
    }
    for id in &touched {
        apply_net(&app, id);
    }
    notify_changed(&app);
    Ok(())
}

/// Puts a changed network into effect for one account. Its own browser stays: only what is behind
/// its lane changes, and the page reloads. Its browser changes (own ↔ shared): the page closes, the
/// profile moves, and it opens again.
fn apply_net<R: Runtime>(app: &AppHandle<R>, id: &str) {
    let root = root(app);
    let (eff, want, home) = {
        let state = app.state::<State>();
        let store = state.store.lock_ok();
        match store.accounts.iter().find(|a| a.id == id) {
            Some(a) => (effective(&store, a), wants_own(&store, a, root), a.own_home),
            None => return,
        }
    };
    let rt = tauri::async_runtime::handle();
    if cfg!(windows) && want == home {
        if want {
            let _ = net::set_lane(rt.inner(), id, Some(&eff));
        }
        reload(app, id);
        return;
    }
    let had = match app.get_webview(&label_of(id)) {
        Some(w) => {
            let _ = w.close();
            true
        }
        None => false,
    };
    // the old lane closes: nothing can go out through it any more
    let _ = net::set_lane(rt.inner(), id, None);
    let app = app.clone();
    let id = id.to_string();
    std::thread::spawn(move || {
        // WebView2 lets go of the profile a moment after the page closes
        let mut placed = false;
        for _ in 0..40 {
            std::thread::sleep(Duration::from_millis(500));
            if place_profile(&app, &id) {
                placed = true;
                break;
            }
        }
        {
            let state = app.state::<State>();
            let mut restart = state.net_restart.lock_ok();
            if placed {
                restart.remove(&id);
            } else {
                restart.insert(id.clone());
            }
        }
        let asleep = app
            .state::<State>()
            .live
            .lock_ok()
            .get(&id)
            .is_none_or(|l| l.asleep);
        if had || !asleep {
            create_account_webview(&app, &id, false, false);
        }
        show_current(&app);
        notify_changed(&app);
    });
}

/// Tries a network setting before it is saved: milliseconds to open www.threads.com through it.
#[tauri::command]
async fn net_check<R: Runtime>(webview: Webview<R>, net: Net) -> Result<u64, String> {
    from_ui(&webview)?;
    net::check(net).await
}

/// Tunnel state of WireGuard lanes: accounts by id, the shared browser as `app`.
#[tauri::command(async)]
fn net_status<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
) -> Result<HashMap<String, wg::Status>, String> {
    from_ui(&webview)?;
    let ids: Vec<String> = {
        let state = app.state::<State>();
        let store = state.store.lock_ok();
        store.accounts.iter().map(|a| a.id.clone()).collect()
    };
    Ok(ids
        .into_iter()
        .chain([net::APP_LANE.to_string()])
        .filter_map(|lane| net::lane_status(&lane).map(|s| (lane, s)))
        .collect())
}

// ---------- «Пул VPN и прокси» (pool.rs) ----------

/// The lane that checks an exit's IP. It shares the tunnel with an account that uses the same
/// exit, so a check never opens a second tunnel with the same key.
const PROBE_LANE: &str = "pool-probe";
/// Who says which IP and country a request came from.
const IP_INFO: &str = "https://ipinfo.io/json";

fn roll() -> u64 {
    let mut b = [0u8; 8];
    let _ = getrandom::getrandom(&mut b);
    u64::from_le_bytes(b)
}

/// Gives a pool account its next exit (or a first one). True when it got one. `prefer`: the country
/// a first exit should come from ("" = the pool's most common one).
fn pool_take<R: Runtime>(app: &AppHandle<R>, store: &mut Store, id: &str, prefer: &str) -> bool {
    let prefer = if prefer.is_empty() {
        store
            .pool
            .view()
            .countries
            .into_iter()
            .map(|(c, _)| c)
            .find(|c| c != "?")
            .unwrap_or_default()
    } else {
        prefer.to_string()
    };
    let state = app.state::<State>();
    match store.pool.choose(id, &prefer, roll()) {
        Ok(exit) => {
            store.pool.assign(id, &exit, now_secs());
            state.pool_short.lock_ok().remove(id);
            true
        }
        Err(short) => {
            state.pool_short.lock_ok().insert(id.to_string(), short);
            false
        }
    }
}

/// Why the account's exit must not change right now, if it must not.
fn pool_busy<R: Runtime>(app: &AppHandle<R>, id: &str) -> Option<&'static str> {
    in_view(app, id).then_some(USER_IN_IT)
}
const USER_IN_IT: &str = "вы сейчас в этом аккаунте";

/// Changes the account's exit. `asked`: the user pressed «Сменить сейчас» (being in the account
/// is then no reason to wait). Ok(false) = nothing to change to.
fn pool_change<R: Runtime>(app: &AppHandle<R>, id: &str, asked: bool) -> Result<bool, String> {
    let has_exit = {
        let state = app.state::<State>();
        let store = state.store.lock_ok();
        store.pool.net_of(id).is_some()
    };
    // a first exit is taken at once; a change waits for a quiet moment
    if has_exit {
        if let Some(why) = pool_busy(app, id).filter(|w| !(asked && *w == USER_IN_IT)) {
            app.state::<State>()
                .pool_wait
                .lock_ok()
                .insert(id.to_string(), why.to_string());
            return Err(format!(
                "Сейчас нельзя: {why}. Смена пройдёт, когда закончится."
            ));
        }
    }
    let changed = {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        if !store.accounts.iter().any(|a| a.id == id && a.pool) {
            return Ok(false);
        }
        let ok = pool_take(app, &mut store, id, "");
        if ok {
            save_store(app, &store);
        }
        ok
    };
    app.state::<State>().pool_wait.lock_ok().remove(id);
    if changed {
        apply_net(app, id);
        // what the new exit shows to the internet, once its tunnel is up
        let exit = app
            .state::<State>()
            .store
            .lock_ok()
            .pool
            .slots
            .get(id)
            .map(|s| s.exit.clone());
        if let Some(exit) = exit {
            let app = app.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(4));
                pool_probe_one(&app, &exit);
            });
        }
    }
    Ok(changed)
}

/// Once a minute: accounts whose exit is due change it, accounts without one get one.
fn pool_tick<R: Runtime>(app: &AppHandle<R>) {
    let now = now_secs();
    let todo: Vec<String> = {
        let state = app.state::<State>();
        let store = state.store.lock_ok();
        store
            .accounts
            .iter()
            .filter(|a| a.pool && !store.pool.exits.is_empty())
            .filter(|a| store.pool.net_of(&a.id).is_none() || store.pool.due(&a.id, now))
            .map(|a| a.id.clone())
            .collect()
    };
    let before = (
        app.state::<State>().pool_wait.lock_ok().clone(),
        app.state::<State>().pool_short.lock_ok().clone(),
    );
    let mut changed = false;
    for id in todo {
        changed |= pool_change(app, &id, false).unwrap_or(false);
    }
    let after = (
        app.state::<State>().pool_wait.lock_ok().clone(),
        app.state::<State>().pool_short.lock_ok().clone(),
    );
    if changed || before != after {
        notify_changed(app);
    }
}

/// Which IP and country the exit shows: through a lane of ours, the way an account's browser goes.
fn probe_net(net: &Net) -> Result<pool::Seen, String> {
    let rt = tauri::async_runtime::handle();
    let port = net::set_lane(rt.inner(), PROBE_LANE, Some(net))?;
    let got = (|| {
        let proxy =
            ureq::Proxy::new(format!("socks5://127.0.0.1:{port}")).map_err(|e| e.to_string())?;
        let agent = ureq::AgentBuilder::new()
            .proxy(proxy)
            .timeout_connect(Duration::from_secs(30))
            .timeout(Duration::from_secs(45))
            .user_agent("HivoThreads")
            .build();
        let body = agent
            .get(IP_INFO)
            .call()
            .map_err(|e| match e {
                ureq::Error::Status(c, _) => format!("сервис проверки IP ответил {c}"),
                ureq::Error::Transport(_) => {
                    "выход не отвечает: сайты через него не открываются".into()
                }
            })?
            .into_string()
            .map_err(|e| e.to_string())?;
        pool::read_seen(&body, now_secs())
            .ok_or_else(|| "непонятный ответ сервиса проверки IP".to_string())
    })();
    let _ = net::set_lane(rt.inner(), PROBE_LANE, None);
    got
}

/// Checks one exit and keeps what it showed; a country found this way fills an unknown one.
fn pool_probe_one<R: Runtime>(app: &AppHandle<R>, exit: &str) {
    let state = app.state::<State>();
    let _one = state.pool_probe.lock_ok();
    let Some(net) = state.store.lock_ok().pool.exit(exit).map(|e| e.net.clone()) else {
        return;
    };
    let seen = probe_net(&net).unwrap_or_else(|e| pool::Seen {
        at: now_secs(),
        error: Some(e),
        ..Default::default()
    });
    {
        let mut store = state.store.lock_ok();
        if let Some(e) = store.pool.exits.iter_mut().find(|e| e.id == exit) {
            if e.country.is_empty() && !seen.country.is_empty() {
                e.country = seen.country.clone();
            }
            e.seen = Some(seen);
        }
        save_store(app, &store);
    }
    notify_changed(app);
}

#[derive(Deserialize)]
struct PoolFile {
    name: String,
    text: String,
}

#[derive(Serialize)]
struct PoolAdded {
    added: usize,
    /// already in the pool
    same: usize,
    errors: Vec<String>,
}

/// Adds exits: WireGuard config files and / or a list of proxies.
#[tauri::command(async)]
fn pool_add<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    files: Vec<PoolFile>,
    list: Option<String>,
) -> Result<PoolAdded, String> {
    from_ui(&webview)?;
    let mut exits = Vec::new();
    let mut errors = Vec::new();
    // a file or pasted text: WireGuard configs or a list of proxies, whichever it is
    for f in files.iter().take(500) {
        let (ex, bad) = pool::exits_from_text(&f.name, &f.text);
        exits.extend(ex);
        errors.extend(bad);
    }
    if let Some(list) = list {
        let (ex, bad) = pool::exits_from_text("", &list);
        exits.extend(ex);
        errors.extend(bad);
    }
    let total = exits.len();
    let new_ids: Vec<String> = exits.iter().map(|e| e.id.clone()).collect();
    let added = {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        let n = store.pool.add(exits);
        save_store(&app, &store);
        n
    };
    // accounts waiting for an exit get one; new exits of an unknown country are checked
    let app2 = app.clone();
    std::thread::spawn(move || {
        pool_tick(&app2);
        let unknown: Vec<String> = {
            let state = app2.state::<State>();
            let store = state.store.lock_ok();
            store
                .pool
                .exits
                .iter()
                .filter(|e| new_ids.contains(&e.id) && e.country.is_empty())
                .map(|e| e.id.clone())
                .collect()
        };
        for id in unknown {
            pool_probe_one(&app2, &id);
        }
    });
    notify_changed(&app);
    Ok(PoolAdded {
        added,
        same: total - added,
        errors,
    })
}

/// Removes one exit, or all of them (`exit` = None). Accounts that had it get another one.
#[tauri::command(async)]
fn pool_remove<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    exit: Option<String>,
) -> Result<(), String> {
    from_ui(&webview)?;
    let lost: Vec<String> = {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        let ids: Vec<String> = match &exit {
            Some(e) => vec![e.clone()],
            None => store.pool.exits.iter().map(|e| e.id.clone()).collect(),
        };
        let mut lost = Vec::new();
        for e in ids {
            lost.extend(store.pool.remove(&e));
        }
        for id in &lost {
            store.pool.leave(id);
        }
        save_store(&app, &store);
        lost
    };
    for id in &lost {
        // another exit at once if there is one, else it follows its own setting / the app
        if !pool_change(&app, id, true).unwrap_or(false) {
            apply_net(&app, id);
        }
    }
    notify_changed(&app);
    Ok(())
}

/// How often exits change (days, 0 = only by hand) and whether only within the same country.
#[tauri::command(async)]
fn pool_config<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    every_days: u32,
    same_country: bool,
) -> Result<(), String> {
    from_ui(&webview)?;
    {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        store.pool.every_days = every_days.min(90);
        store.pool.same_country = same_country;
        save_store(&app, &store);
    }
    notify_changed(&app);
    Ok(())
}

/// The account takes part in the pool (gets an exit at once), or leaves it.
#[tauri::command(async)]
fn pool_account<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: String,
    on: bool,
) -> Result<(), String> {
    from_ui(&webview)?;
    {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        let Some(a) = store.accounts.iter_mut().find(|a| a.id == id) else {
            return Err("unknown account".into());
        };
        if a.pool == on {
            return Ok(());
        }
        a.pool = on;
        if !on {
            store.pool.leave(&id);
            state.pool_short.lock_ok().remove(&id);
            state.pool_wait.lock_ok().remove(&id);
        }
        save_store(&app, &store);
    }
    if on {
        if !pool_change(&app, &id, true)? {
            notify_changed(&app);
        }
    } else {
        apply_net(&app, &id);
    }
    notify_changed(&app);
    Ok(())
}

/// «Сменить сейчас».
#[tauri::command(async)]
fn pool_rotate<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: String,
) -> Result<bool, String> {
    from_ui(&webview)?;
    let r = pool_change(&app, &id, true);
    notify_changed(&app);
    r
}

/// Checks the IP of one exit, or of every exit (`exit` = None, one after another in the
/// background). Results come with the next state.
#[tauri::command(async)]
fn pool_check<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    exit: Option<String>,
) -> Result<(), String> {
    from_ui(&webview)?;
    match exit {
        Some(e) => pool_probe_one(&app, &e),
        None => {
            let ids: Vec<String> = {
                let state = app.state::<State>();
                let store = state.store.lock_ok();
                store.pool.exits.iter().map(|e| e.id.clone()).collect()
            };
            std::thread::spawn(move || {
                for id in ids {
                    pool_probe_one(&app, &id);
                }
            });
        }
    }
    Ok(())
}

/// Moves the account to position `to` (drag-and-drop in the rail, arrows in settings).
#[tauri::command(async)]
fn account_move<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: String,
    to: usize,
) -> Result<(), String> {
    from_ui(&webview)?;
    {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        if let Some(i) = store.accounts.iter().position(|a| a.id == id) {
            let a = store.accounts.remove(i);
            let to = to.min(store.accounts.len());
            store.accounts.insert(to, a);
            save_store(&app, &store);
        }
    }
    notify_changed(&app);
    Ok(())
}

/// Removes the account and deletes its profile (sign-out on this computer).
#[tauri::command]
async fn account_remove<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: String,
) -> Result<(), String> {
    from_ui(&webview)?;
    let next = {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        store.accounts.retain(|a| a.id != id);
        store.pool.leave(&id);
        store.clean_groups();
        if store.active.as_deref() == Some(id.as_str()) {
            store.active = store.accounts.first().map(|a| a.id.clone());
        }
        save_store(&app, &store);
        state.unread.lock_ok().remove(&id);
        state.live.lock_ok().remove(&id);
        state.told.lock_ok().remove(&id);
        state.net_restart.lock_ok().remove(&id);
        state.pool_wait.lock_ok().remove(&id);
        state.pool_short.lock_ok().remove(&id);
        state.watch.lock_ok().remove(&id);
        store.active.clone()
    };
    if let Some(w) = app.get_webview(&label_of(&id)) {
        let _ = w.clear_all_browsing_data();
        let _ = w.close();
    }
    let _ = net::set_lane(tauri::async_runtime::handle().inner(), &id, None);
    #[cfg(windows)]
    {
        // an account's own browser: its folder goes once the browser has closed
        let own = own_root(&app, &id);
        if own.exists() {
            std::thread::spawn(move || {
                for _ in 0..60 {
                    std::thread::sleep(Duration::from_millis(500));
                    if std::fs::remove_dir_all(&own).is_ok() || !own.exists() {
                        break;
                    }
                }
            });
        }
    }
    #[cfg(windows)]
    if let Some(bytes) = id_bytes(&id) {
        // The profile is gone once no webview uses it; WebView2 may hold it a moment longer.
        let _ = app.remove_profile(bytes).await;
    }
    #[cfg(not(windows))]
    {
        let _ = std::fs::remove_dir_all(profile_dir(&app, &id));
    }
    if let Some(next) = next {
        create_account_webview(&app, &next, false, false);
        select(&app, &next);
    } else {
        show_current(&app);
        notify_changed(&app);
    }
    Ok(())
}

/// «Группы аккаунтов» as the settings card has them now (names, accounts, notifications, order).
#[tauri::command(async)]
fn groups_set<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    list: Vec<groups::Group>,
) -> Result<(), String> {
    from_ui(&webview)?;
    {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        store.groups.list = list;
        store.clean_groups();
        save_store(&app, &store);
    }
    notify_changed(&app);
    Ok(())
}

/// The menu of the rail's «Группы» tile: which accounts the rail and the common lists show.
#[tauri::command(async)]
fn groups_menu<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Result<(), String> {
    from_ui(&webview)?;
    let e = |e: tauri::Error| e.to_string();
    let groups = app.state::<State>().store.lock_ok().groups.clone();
    let mut menu = MenuBuilder::new(&app).item(
        &CheckMenuItemBuilder::with_id("group-show:", "Все аккаунты")
            .checked(groups.current.is_empty())
            .build(&app)
            .map_err(e)?,
    );
    for g in &groups.list {
        menu = menu.item(
            &CheckMenuItemBuilder::with_id(format!("group-show:{}", g.id), menu_text(&g.name))
                .checked(g.id == groups.current)
                .build(&app)
                .map_err(e)?,
        );
    }
    let menu = menu
        .separator()
        .item(
            &MenuItemBuilder::with_id("groupset:", "Настроить группы…")
                .build(&app)
                .map_err(e)?,
        )
        .build()
        .map_err(e)?;
    if let Some(window) = app.get_window("main") {
        window.popup_menu(&menu).map_err(e)?;
    }
    Ok(())
}

/// A name in a native menu: «&» would underline the next letter.
fn menu_text(name: &str) -> String {
    name.replace('&', "&&")
}

/// Native context menu for an account tile (a page menu could not draw over the Threads webview).
#[tauri::command(async)]
fn account_menu<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    id: String,
) -> Result<(), String> {
    from_ui(&webview)?;
    let (keep, asleep) = {
        let state = app.state::<State>();
        let keep = state
            .store
            .lock_ok()
            .accounts
            .iter()
            .find(|a| a.id == id)
            .is_some_and(|a| a.keep_awake);
        let asleep = state.live.lock_ok().get(&id).is_some_and(|l| l.asleep);
        (keep, asleep)
    };
    let e = |e: tauri::Error| e.to_string();
    let item = |key: &str, text: &str| {
        MenuItemBuilder::with_id(format!("{key}:{id}"), text)
            .build(&app)
            .map_err(e)
    };
    let keep_item = CheckMenuItemBuilder::with_id(format!("keep:{id}"), "Не усыплять")
        .checked(keep)
        .build(&app)
        .map_err(e)?;
    // «Группа»: into which one the account goes
    let groups = app.state::<State>().store.lock_ok().groups.clone();
    let own = groups.of(&id).map_or(String::new(), |g| g.id.clone());
    let mut group_menu = SubmenuBuilder::new(&app, "Группа");
    for (gid, name) in std::iter::once((String::new(), "Без группы".to_string())).chain(
        groups
            .list
            .iter()
            .map(|g| (g.id.clone(), menu_text(&g.name))),
    ) {
        group_menu = group_menu.item(
            &CheckMenuItemBuilder::with_id(format!("group-put:{id}/{gid}"), name)
                .checked(gid == own)
                .build(&app)
                .map_err(e)?,
        );
    }
    let group_menu = group_menu
        .separator()
        .item(
            &MenuItemBuilder::with_id("groupset:", "Настроить группы…")
                .build(&app)
                .map_err(e)?,
        )
        .build()
        .map_err(e)?;
    let mut menu = MenuBuilder::new(&app)
        .item(&item("edit", "Изменить…")?)
        .item(&item("reload", "Перезагрузить")?)
        .item(&keep_item)
        .item(&group_menu);
    if !asleep {
        menu = menu.item(&item("sleep", "Усыпить сейчас")?);
    }
    let menu = menu
        .separator()
        .item(&item("remove", "Удалить аккаунт…")?)
        .build()
        .map_err(e)?;
    if let Some(window) = app.get_window("main") {
        window.popup_menu(&menu).map_err(e)?;
    }
    Ok(())
}

/// Builds the settings page if it is not there yet (hidden unless the panel is open).
/// Returns true if it was built now.
fn ensure_panel<R: Runtime>(app: &AppHandle<R>, focus: Option<&str>, intent: Option<&str>) -> bool {
    let state = app.state::<State>();
    let _building = state.building.lock_ok();
    if app.get_webview(PANEL_LABEL).is_some() {
        return false;
    }
    let Some(window) = app.get_window("main") else {
        return false;
    };
    let (pos, size) = content_bounds(app);
    let mut page = match focus {
        Some(id) => format!("settings.html#account={id}"),
        None => "settings.html#".into(),
    };
    if let Some(intent) = intent {
        page.push_str(&format!("&intent={}", intent_param(intent)));
    }
    match window.add_child(local_page(app, PANEL_LABEL, &page), pos, size) {
        Ok(w) => {
            if !*state.panel_open.lock_ok() || lock::is_locked(app) {
                let _ = w.hide();
            }
            true
        }
        Err(e) => {
            eprintln!("cannot create the settings page: {e}");
            false
        }
    }
}

/// Percent-encodes an intent for the settings page URL (letters, digits and `-_.:` stay as they are).
fn intent_param(intent: &str) -> String {
    intent
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b':' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[derive(Clone, Serialize)]
struct Intent {
    intent: String,
    /// The panel was closed and opened only for this: it closes again when the dialog is answered.
    solo: bool,
}

fn open_panel<R: Runtime>(app: &AppHandle<R>, focus: Option<String>) {
    open_panel_for(app, focus, None);
}

/// Opens the settings panel, optionally for a dialog the rail cannot draw in its narrow strip
/// (removing an account, installing an update, a message): `remove:<id>`, `install`, `notice:<text>`.
fn open_panel_for<R: Runtime>(app: &AppHandle<R>, focus: Option<String>, intent: Option<String>) {
    let was_open = std::mem::replace(&mut *app.state::<State>().panel_open.lock_ok(), true);
    let intent = intent.map(|i| if was_open { i } else { format!("solo:{i}") });
    if ensure_panel(app, focus.as_deref(), intent.as_deref()) {
        // Just built: the page reads the focused account and the intent from its URL.
    } else if let Some(i) = intent {
        let (solo, i) = match i.strip_prefix("solo:") {
            Some(rest) => (true, rest.to_string()),
            None => (false, i),
        };
        if !was_open {
            let _ = app.emit_to(PANEL_LABEL, "opened", ());
        }
        let _ = app.emit_to(PANEL_LABEL, "intent", Intent { intent: i, solo });
    } else if let Some(id) = focus {
        let _ = app.emit_to(PANEL_LABEL, "focus-account", id);
    } else {
        let _ = app.emit_to(PANEL_LABEL, "opened", ());
    }
    show_current(app);
    notify_changed(app);
}

#[tauri::command(async)]
fn panel_open<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    account: Option<String>,
    intent: Option<String>,
) -> Result<(), String> {
    from_ui(&webview)?;
    if let Some(i) = &intent {
        let ok = i == "install"
            || i == "add"
            || i == "switch"
            || i.starts_with("notice:")
            || i.starts_with("error:")
            || i.strip_prefix("remove:")
                .is_some_and(|id| id_bytes(id).is_some());
        if !ok || i.len() > 2000 {
            return Err("unknown intent".into());
        }
    }
    open_panel_for(&app, account, intent);
    Ok(())
}

#[tauri::command(async)]
fn panel_close<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Result<(), String> {
    from_ui(&webview)?;
    *app.state::<State>().panel_open.lock_ok() = false;
    show_current(&app);
    notify_changed(&app);
    Ok(())
}

#[tauri::command(async)]
fn settings_set<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    settings: Settings,
) -> Result<(), String> {
    from_ui(&webview)?;
    let new = settings.clamp();
    let old = {
        let state = app.state::<State>();
        let mut store = state.store.lock_ok();
        let old = store.settings.clone();
        store.settings = new.clone();
        save_store(&app, &store);
        old
    };
    if old.files != new.files {
        rebuild_webviews(&app);
    }
    if old.zoom != new.zoom {
        for (label, w) in app.webviews() {
            if label.starts_with(ACCOUNT_PREFIX) {
                let _ = w.set_zoom(new.zoom as f64 / 100.0);
            }
        }
    }
    if old.autostart != new.autostart {
        set_autostart(new.autostart);
    }
    reconcile(&app);
    notify_changed(&app);
    Ok(())
}

#[tauri::command(async)]
fn check_sleeping_now<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Result<(), String> {
    from_ui(&webview)?;
    sleep_tick(&app, true);
    notify_changed(&app);
    Ok(())
}

#[tauri::command(async)]
fn downloads_open<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Result<(), String> {
    from_ui(&webview)?;
    if let Some(dir) = downloads_dir(&app) {
        open_folder(&dir);
    }
    Ok(())
}

#[tauri::command(async)]
fn update_check<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Result<(), String> {
    from_ui(&webview)?;
    check_update(&app, true);
    Ok(())
}

/// Downloads, checks and starts the update found by `check_update`; the app quits after.
#[tauri::command]
async fn update_install<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Result<(), String> {
    from_ui(&webview)?;
    let found = app
        .state::<State>()
        .update
        .lock_ok()
        .clone()
        .ok_or("Обновление не найдено")?;
    let path = tauri::async_runtime::spawn_blocking(move || update::download(&found))
        .await
        .map_err(|e| e.to_string())??;
    std::process::Command::new(&path)
        // /UPDATE: without it an installer of the same version (a newer build) removes the app first
        .args(["/P", "/R", "/UPDATE"])
        .spawn()
        .map_err(|e| format!("не удалось запустить установщик: {e}"))?;
    app.exit(0);
    Ok(())
}

#[derive(Clone, Serialize)]
struct MenuAction {
    action: String,
    id: String,
}

fn on_menu<R: Runtime>(app: &AppHandle<R>, raw: &str) {
    let Some((action, id)) = raw.split_once(':') else {
        return;
    };
    match action {
        "groupset" => open_panel_for(app, None, Some("groups".into())),
        "group-show" => {
            {
                let state = app.state::<State>();
                let mut store = state.store.lock_ok();
                store.groups.current = id.to_string();
                store.clean_groups();
                save_store(app, &store);
            }
            notify_changed(app);
        }
        "group-put" => {
            {
                let state = app.state::<State>();
                let mut store = state.store.lock_ok();
                if let Some((account, group)) = id.split_once('/') {
                    store.groups.put(account, group);
                    store.clean_groups();
                    save_store(app, &store);
                }
            }
            notify_changed(app);
        }
        "reload" => reload(app, id),
        "edit" => open_panel(app, Some(id.to_string())),
        "sleep" => {
            let state = app.state::<State>();
            let active = state.store.lock_ok().active.clone();
            if active.as_deref() != Some(id) {
                if let Some(l) = state.live.lock_ok().get_mut(id) {
                    l.last_used = None;
                    l.wake_until = None;
                }
                set_asleep(app, id, true);
                notify_changed(app);
            }
        }
        "keep" => {
            {
                let state = app.state::<State>();
                let mut store = state.store.lock_ok();
                if let Some(a) = store.accounts.iter_mut().find(|a| a.id == id) {
                    a.keep_awake = !a.keep_awake;
                }
                save_store(app, &store);
            }
            reconcile(app);
            notify_changed(app);
        }
        _ => {
            let _ = app.emit_to(
                RAIL_LABEL,
                "menu",
                MenuAction {
                    action: action.to_string(),
                    id: id.to_string(),
                },
            );
        }
    }
}

pub fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            // A second copy would fight over the same profiles: focus the running one.
            show_window(app);
        }))
        .plugin(tauri_plugin_notification::init())
        .manage(State::default())
        .setup(|app| {
            let handle = app.handle().clone();
            if let Ok(dir) = handle.path().app_data_dir() {
                install_panic_log(dir);
            }
            lock::load(&handle);
            let mut store = load_store(&handle);
            store.active = store
                .active
                .clone()
                .filter(|id| store.accounts.iter().any(|a| &a.id == id))
                .or_else(|| store.accounts.first().map(|a| a.id.clone()));
            // At start: the active account, «Не усыплять» and the next ones in rail order up to
            // `keep_recent` load now; the rest start asleep and are checked in turns.
            let mut budget = store.settings.keep_recent as usize;
            let plan: Vec<(String, bool)> = store
                .accounts
                .iter()
                .map(|a| {
                    let awake = !store.settings.sleep
                        || Some(&a.id) == store.active.as_ref()
                        || a.keep_awake
                        || (budget > 0 && {
                            budget -= 1;
                            true
                        });
                    (a.id.clone(), !awake)
                })
                .collect();
            // The shared browser's network is fixed for this run: through the app's lane if the
            // app has a proxy or WireGuard now (if that cannot start, the lane refuses: nothing goes
            // out straight), else straight.
            let port = match store.net.clone().filter(|n| !n.is_direct() && !demo()) {
                Some(n) => {
                    let rt = tauri::async_runtime::handle();
                    net::set_lane(rt.inner(), net::APP_LANE, Some(&n))
                        .or_else(|_| net::set_lane(rt.inner(), net::APP_LANE, None))
                        .ok()
                }
                None => None,
            };
            *handle.state::<State>().root.lock_ok() = Root { port };
            *handle.state::<State>().store.lock_ok() = store;
            let window = tauri::window::WindowBuilder::new(app, "main")
                .title(APP_NAME)
                .inner_size(1280.0, 820.0)
                .min_inner_size(600.0, 440.0)
                .build()?;
            let size = window
                .inner_size()?
                .to_logical::<f64>(window.scale_factor()?);
            window.add_child(
                local_page(&handle, RAIL_LABEL, "index.html"),
                LogicalPosition::new(0.0, 0.0),
                LogicalSize::new(RAIL_WIDTH, size.height),
            )?;
            if lock::is_locked(&handle) {
                show_current(&handle); // the rail goes too
                lock::cover(&handle);
            }

            // The window shows right away with the rail; pages load behind it, one by one:
            // the open account first, then the settings page (hidden, so the gear opens it
            // instantly), then the other awake accounts. Sleeping accounts get no webview at all
            // until they are opened or checked.
            for (id, asleep) in &plan {
                ensure_live(&handle, id, *asleep);
            }
            let h = handle.clone();
            std::thread::spawn(move || {
                let active = h.state::<State>().store.lock_ok().active.clone();
                if let Some(id) = &active {
                    create_account_webview(&h, id, false, false);
                    show_current(&h);
                }
                ensure_panel(&h, None, None);
                for (id, asleep) in &plan {
                    if *asleep || Some(id) == active.as_ref() {
                        continue;
                    }
                    std::thread::sleep(Duration::from_millis(1500));
                    create_account_webview(&h, id, false, false);
                    show_current(&h);
                }
            });

            let h = handle.clone();
            window.on_window_event(move |event| match event {
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => layout(&h),
                WindowEvent::CloseRequested { api, .. } if settings(&h).close_to_tray => {
                    api.prevent_close();
                    if let Some(w) = h.get_window("main") {
                        let _ = w.hide();
                    }
                }
                _ => {}
            });
            tray(&handle)?;
            layout(&handle);

            // Sleep mode: first check 30 s after start, then every `check_every_min`.
            *handle.state::<State>().last_cycle.lock_ok() = Some(
                Instant::now() - Duration::from_secs(settings(&handle).check_every_min as u64 * 60)
                    + Duration::from_secs(30),
            );
            let h = handle.clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_secs(10));
                sleep_tick(&h, false);
                watch_tick(&h);
                lock::tick(&h);
            });

            // «Пул VPN и прокси»: exits change when due, checked once a minute.
            if !demo() {
                let h = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(45));
                    loop {
                        pool_tick(&h);
                        std::thread::sleep(Duration::from_secs(60));
                    }
                });
            }

            // Cloud updates: 20 s after start, then every hour.
            let h = handle.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(20));
                loop {
                    check_update(&h, false);
                    std::thread::sleep(Duration::from_secs(3600));
                }
            });
            Ok(())
        })
        .on_menu_event(|app, event| {
            // Off the menu callback: "edit" may build the settings page.
            let app = app.clone();
            let raw = event.id().as_ref().to_string();
            std::thread::spawn(move || on_menu(&app, &raw));
        })
        .invoke_handler(tauri::generate_handler![
            state_get,
            account_add,
            account_select,
            account_update,
            account_reload,
            account_move,
            net_set,
            net_check,
            net_status,
            pool_add,
            pool_remove,
            pool_config,
            pool_account,
            pool_rotate,
            pool_check,
            account_remove,
            account_menu,
            groups_set,
            groups_menu,
            panel_open,
            panel_close,
            backup_export,
            backup_restore,
            settings_set,
            lock::lock_open,
            lock::lock_now,
            lock::lock_set,
            lock::lock_off,
            lock::lock_auto,
            check_sleeping_now,
            downloads_open,
            update_check,
            update_install
        ])
        .run(tauri::generate_context!())
        .expect("error while running Hivo Threads");
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_backup_comes_back_without_touching_the_network_of_accounts_here() {
        use super::*;
        assert_eq!(civil_date(1_766_016_000), (2025, 12, 18));
        let acc = |id: &str, name: &str| Account {
            id: id.into(),
            name: name.into(),
            color: COLORS[0].into(),
            keep_awake: false,
            net: None,
            own_home: false,
            pool: false,
        };
        let id1 = "0123456789abcdef0123456789abcdef";
        let id2 = "fedcba9876543210fedcba9876543210";
        let mut from: Store = serde_json::from_str(r#"{"accounts":[],"active":null}"#).unwrap();
        from.accounts = vec![acc(id1, "Работа"), acc(id2, "Магазин")];
        from.accounts[1].net = Some(Net::Proxy {
            url: "socks5://1.2.3.4:1080".into(),
        });
        let json = serde_json::to_string(&backup_of(&from)).unwrap();
        let mut here: Store = serde_json::from_str(r#"{"accounts":[],"active":null}"#).unwrap();
        here.accounts = vec![acc(id1, "Старое имя")];
        let (added, updated) =
            restore_into(&mut here, serde_json::from_str(&json).unwrap()).unwrap();
        assert_eq!((added, updated), (1, 1));
        assert_eq!(here.accounts[0].name, "Работа");
        assert!(here.accounts[1].net.is_some());
        assert!(restore_into(
            &mut here,
            serde_json::from_str(r#"{"app":"x","version":1,"saved_at":0,"accounts":[]}"#).unwrap()
        )
        .is_err());
    }

    #[test]
    fn a_backup_colour_that_is_not_hex_falls_back_to_the_first_one() {
        use super::*;
        let file = r##"{"app":"Hivo Threads","version":1,"saved_at":0,
            "accounts":[{"id":"0123456789abcdef","name":"А","color":"#\"><b>x"},
                        {"id":"fedcba9876543210","name":"Б","color":"#12ab9F"}]}"##;
        let mut here: Store = serde_json::from_str(r#"{"accounts":[],"active":null}"#).unwrap();
        restore_into(&mut here, serde_json::from_str(file).unwrap()).unwrap();
        assert_eq!(here.accounts[0].color, COLORS[0]);
        assert_eq!(here.accounts[1].color, "#12ab9F");
    }

    #[test]
    fn a_failing_page_is_reloaded_then_put_to_sleep() {
        use super::{recovery_for, Recovery};
        assert_eq!(recovery_for(1, 1), Recovery::Reload);
        assert_eq!(recovery_for(2, 3), Recovery::Reload);
        assert_eq!(recovery_for(0, 1), Recovery::Restart);
        assert_eq!(recovery_for(1, 4), Recovery::Sleep);
        assert_eq!(recovery_for(6, 9), Recovery::Nothing);
    }

    #[test]
    fn a_blank_or_silent_page_is_reloaded_with_backoff_then_left() {
        use super::{watch_verdict, Watch, WatchVerdict as V};
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut w = Watch {
            loaded_at: Some(t0),
            ..Watch::default()
        };
        // in the grace nothing is judged; then silence reloads
        assert_eq!(watch_verdict(&w, at(30), false), V::Fine);
        assert_eq!(watch_verdict(&w, at(50), false), V::Reload);
        // offline (the computer, or the page says so): never reloaded
        assert_eq!(watch_verdict(&w, at(50), true), V::Fine);
        w.last_beat = Some(at(45));
        w.online = false;
        assert_eq!(watch_verdict(&w, at(100), false), V::Fine);
        // answers and shows Threads: fine; answers but blank: reloaded after STUCK_AFTER
        w.online = true;
        w.ui_ok = true;
        assert_eq!(watch_verdict(&w, at(100), false), V::Fine);
        w.ui_ok = false;
        assert_eq!(watch_verdict(&w, at(100), false), V::Fine);
        w.last_beat = Some(at(115));
        assert_eq!(watch_verdict(&w, at(121), false), V::Reload);
        // each recent reload makes the grace longer; WATCH_MAX of them: give up
        w.reloads = vec![at(0)];
        assert_eq!(watch_verdict(&w, at(100), false), V::Fine);
        w.reloads = vec![at(0), at(1), at(2)];
        w.last_beat = None;
        assert_eq!(watch_verdict(&w, at(300), false), V::GiveUp);
        assert_eq!(watch_verdict(&w, at(700), false), V::Reload);
        // a sleeping page is not watched
        w.loaded_at = None;
        assert_eq!(watch_verdict(&w, at(700), false), V::Fine);
    }

    #[test]
    fn checks_wake_fewer_pages_when_memory_is_short() {
        use super::check_slots;
        assert_eq!(check_slots(3, None), 3);
        assert_eq!(check_slots(3, Some(50)), 3);
        assert_eq!(check_slots(3, Some(70)), 2);
        assert_eq!(check_slots(1, Some(70)), 1);
        assert_eq!(check_slots(3, Some(80)), 0);
    }

    #[test]
    fn a_store_that_cannot_be_read_is_never_saved_over() {
        let dir = std::env::temp_dir().join(format!("hivothreads-test-{}", super::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("accounts.json");
        // no file: a fresh start
        assert!(matches!(super::load_json::<super::Store>(&path), Ok(None)));
        // broken file, good copy: the copy
        std::fs::write(&path, b"{broken").unwrap();
        std::fs::write(
            path.with_extension("json.bak"),
            br#"{"accounts":[],"active":"x"}"#,
        )
        .unwrap();
        let s = super::load_json::<super::Store>(&path).unwrap().unwrap();
        assert_eq!(s.active.as_deref(), Some("x"));
        // both broken: failed, the file is kept as .bad
        std::fs::write(path.with_extension("json.bak"), b"also broken").unwrap();
        assert!(super::load_json::<super::Store>(&path).is_err());
        assert_eq!(
            std::fs::read(path.with_extension("json.bad")).unwrap(),
            b"{broken"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    use super::*;

    fn acc(id: &str, keep: bool) -> Account {
        Account {
            id: id.into(),
            name: id.into(),
            color: "#000000".into(),
            keep_awake: keep,
            net: None,
            own_home: false,
            pool: false,
        }
    }

    /// WireGuard on and off: the profile moves between the shared browser and the account's own,
    /// with the sign-in key, and back; a new account has nothing to move.
    #[test]
    fn profile_moves_for_wireguard() {
        let base = std::env::temp_dir().join(format!("hivothreads-move-{}", new_id()));
        let (shared, own) = (base.join("webview"), base.join("wg").join("ab"));
        let prof = shared.join("EBWebView").join("WV2Profile_ab");
        std::fs::create_dir_all(prof.join("Network")).unwrap();
        std::fs::write(prof.join("Network").join("Cookies"), b"signed in").unwrap();
        std::fs::write(shared.join("EBWebView").join("Local State"), b"key").unwrap();

        move_profile(&shared, &own, "ab", true).unwrap();
        let moved = own.join("EBWebView").join("WV2Profile_ab");
        assert_eq!(
            std::fs::read(moved.join("Network").join("Cookies")).unwrap(),
            b"signed in"
        );
        assert_eq!(
            std::fs::read(own.join("EBWebView").join("Local State")).unwrap(),
            b"key"
        );
        assert!(!prof.exists());

        move_profile(&own, &shared, "ab", false).unwrap();
        assert!(prof.join("Network").join("Cookies").exists());
        assert!(!moved.exists());

        move_profile(&shared, &base.join("wg").join("new"), "new", true).unwrap();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn network_setting_and_old_files() {
        let mut a = acc("x", false);
        let plain = serde_json::to_string(&a).unwrap();
        assert!(!plain.contains("\"net\":"), "{plain}");
        a.net = Some(Net::Proxy {
            url: "socks5://1.2.3.4:1080".into(),
        });
        let back: Account = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(back.net, a.net);
    }

    #[test]
    fn which_browser_an_account_needs() {
        let proxy = Net::Proxy {
            url: "socks5://1.2.3.4:1080".into(),
        };
        let mut store = Store::default();
        let mut a = acc("x", false);
        let plain = Root::default();
        let proxied = Root { port: Some(1) };
        assert!(!wants_own(&store, &a, plain));
        // the app gets a proxy during the run: accounts that follow it need a browser of their own
        store.net = Some(proxy.clone());
        assert!(wants_own(&store, &a, plain));
        // ...after a restart the shared browser has it
        assert!(!wants_own(&store, &a, proxied));
        a.net = Some(Net::Direct);
        assert!(wants_own(&store, &a, proxied));
        assert!(!wants_own(&store, &a, plain));
        assert!(effective(&store, &a).is_direct());
        assert!(browser_args(Some(7)).contains("disable_non_proxied_udp"));
        assert!(!browser_args(None).contains("proxy"));
    }

    fn live(asleep: bool, used_ago: u64, now: Instant) -> Live {
        Live {
            last_used: Some(now - Duration::from_secs(used_ago)),
            asleep,
            wake_until: None,
            last_check: None,
            checked_at: None,
            held: false,
        }
    }

    #[test]
    fn sleep_keeps_active_recent_and_pinned() {
        let now = Instant::now() + Duration::from_secs(100_000);
        let store = Store {
            accounts: vec![
                acc("a", false),
                acc("b", false),
                acc("c", true),
                acc("d", false),
            ],
            active: Some("a".into()),
            settings: Settings {
                keep_recent: 1,
                sleep_after_min: 10,
                ..Settings::default()
            },
            net: None,
            pool: Default::default(),
            groups: Groups::default(),
            load_failed: false,
        };
        let mut l = HashMap::new();
        l.insert("a".to_string(), live(false, 5000, now));
        l.insert("b".to_string(), live(false, 4000, now)); // most recent other
        l.insert("c".to_string(), live(true, 9000, now)); // pinned
        l.insert("d".to_string(), live(false, 5000, now)); // idle > 10 min
        let mut awake = awake_set(&store, &l, now);
        awake.sort();
        assert_eq!(awake, vec!["a", "b", "c"]);

        // A background check keeps a sleeping account loaded for a while.
        l.get_mut("d").unwrap().wake_until = Some(now + Duration::from_secs(30));
        assert!(awake_set(&store, &l, now).contains(&"d".to_string()));

        // Sleep off: everything stays loaded.
        let store = Store {
            settings: Settings {
                sleep: false,
                ..Settings::default()
            },
            ..store
        };
        assert_eq!(awake_set(&store, &l, now).len(), 4);

        // Put to sleep for memory: stays asleep even with the sleep mode off, until a check or
        // opening it; the open account is never held.
        l.get_mut("d").unwrap().wake_until = None;
        l.get_mut("d").unwrap().held = true;
        l.get_mut("a").unwrap().held = true;
        let awake = awake_set(&store, &l, now);
        assert!(!awake.contains(&"d".to_string()) && awake.contains(&"a".to_string()));
        l.get_mut("d").unwrap().wake_until = Some(now + Duration::from_secs(30));
        assert!(awake_set(&store, &l, now).contains(&"d".to_string()));
    }

    #[test]
    fn a_failed_write_is_told_and_a_good_one_clears_it() {
        let dir = std::env::temp_dir().join(format!("hivo-save-{}", new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        // the folder's place is taken by a file: nothing can be written there
        std::fs::write(dir.join("busy"), b"x").unwrap();
        save_json(&dir.join("busy").join("state.json"), b"{}");
        assert!(SAVE_PROBLEM.lock().unwrap().contains("state.json"));
        save_json(&dir.join("state.json"), b"{}");
        assert!(SAVE_PROBLEM.lock().unwrap().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unread_from_title() {
        assert_eq!(parse_unread("(3) Threads"), 3);
        assert_eq!(parse_unread("(20+) Главная • Threads"), 20);
        assert_eq!(parse_unread("Threads"), 0);
        // a profile's own title is no counter
        assert_eq!(parse_unread("Ира (@ira22) • Threads"), 0);
        assert_eq!(parse_unread("(@ira22) Threads"), 0);
    }

    #[test]
    fn new_events_are_told_once() {
        // the first number of a page that has just loaded was there before
        assert_eq!(to_tell(None, 3, false, true), (Some(3), false));
        // the page reloads: no number for a moment, then the same one
        assert_eq!(to_tell(Some(3), 0, false, true), (Some(3), false));
        assert_eq!(to_tell(Some(3), 3, false, true), (Some(3), false));
        assert_eq!(to_tell(Some(3), 4, false, false), (Some(4), true));
        // read on the phone, then a new one
        assert_eq!(to_tell(Some(4), 1, false, false), (Some(1), false));
        assert_eq!(to_tell(Some(1), 2, false, false), (Some(2), true));
        // the user is in the account
        assert_eq!(to_tell(Some(1), 2, true, false), (Some(2), false));
        assert_eq!(to_tell(Some(2), 0, true, false), (Some(0), false));
        assert_eq!(to_tell(Some(0), 1, false, false), (Some(1), true));
        assert_eq!(to_tell(None, 1, false, false), (Some(1), true));
    }

    #[test]
    fn links_stay_or_leave() {
        let u = |s: &str| Url::parse(s).unwrap();
        for ok in [
            "https://www.threads.com/@ira/post/1",
            "https://www.threads.net/login",
            "https://www.instagram.com/accounts/login/",
            "https://accountscenter.instagram.com/",
            "about:blank",
        ] {
            assert!(host_allowed(&u(ok)), "{ok}");
        }
        for no in [
            "https://example.com/",
            "https://notthreads.com/",
            "https://threads.com.evil.example/",
        ] {
            assert!(!host_allowed(&u(no)), "{no}");
        }
        assert_eq!(
            link_out(&u(
                "https://l.threads.com/?u=https%3A%2F%2Fexample.com%2Fa%3Fb%3D1&e=x"
            )),
            Some(u("https://example.com/a?b=1"))
        );
        assert_eq!(
            link_out(&u("https://l.threads.com/?u=file%3A%2F%2F%2Fc")),
            None
        );
        assert_eq!(
            link_out(&u("https://www.threads.com/?u=https%3A%2F%2Fa.b")),
            None
        );
        assert!(is_threads(&u("https://www.threads.com/@ira")));
        assert!(is_sign_in(&u(
            "https://www.instagram.com/accounts/login/?next=x"
        )));
        assert!(is_sign_in(&u("https://www.facebook.com/v1/dialog/oauth")));
        assert!(!is_sign_in(&u("https://www.instagram.com/ira/")));
        assert!(!is_sign_in(&u("https://example.com/login")));
    }

    #[test]
    fn old_settings_files_load() {
        let s: Store = serde_json::from_str(r##"{"accounts":[{"id":"x","name":"n","color":"#fff000"}],"active":null,"files":"off"}"##).unwrap();
        assert!(s.settings.sleep);
        assert!(!s.accounts[0].keep_awake);
    }
}
