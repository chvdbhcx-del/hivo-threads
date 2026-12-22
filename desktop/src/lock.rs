//! «Блокировка»: a password over the whole app, as in Hivogram. `<app data dir>/lock.json` keeps the salt and
//! the PBKDF2-SHA256 hash of the password (never the password) and the auto-lock delay.
//!
//! While locked, every page of the window (the rail, the accounts, the settings, the prompt) is hidden and the
//! lock page covers it; the accounts go on working, their notifications carry no message text. This is a lock of
//! the screen: the messenger's own data on the disk is not encrypted by it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, LogicalPosition, Manager, Runtime, Webview};

use crate::{LockExt, State, PANEL_LABEL, RAIL_LABEL};

pub const LABEL: &str = "lock";

const ITERATIONS: u32 = 310_000;
/// A file with fewer rounds than this is not ours.
const ITERATIONS_MIN: u32 = 100_000;
const MIN_LENGTH: usize = 4;
/// Minutes without the window in front before the app locks itself; 0 = never.
const AUTO_MINUTES: [u32; 6] = [0, 1, 5, 15, 60, 240];
/// Wrong passwords before the wait starts; then 30 s, doubling up to five minutes.
const FREE_TRIES: u32 = 5;
const WAIT_FIRST: u64 = 30;
const WAIT_MAX: u64 = 300;

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase")]
struct Config {
    salt: String,
    hash: String,
    iterations: u32,
    #[serde(default)]
    auto_lock_min: u32,
}

#[derive(Default)]
struct Tries {
    failed: u32,
    until: Option<Instant>,
}

impl Tries {
    /// Seconds left before the next try is taken.
    fn wait(&self, now: Instant) -> Option<u64> {
        let left = self.until?.checked_duration_since(now)?;
        (!left.is_zero()).then(|| left.as_secs() + 1)
    }

    fn fail(&mut self, now: Instant) {
        self.failed += 1;
        if self.failed >= FREE_TRIES {
            let step = (self.failed - FREE_TRIES).min(8);
            self.until = Some(now + Duration::from_secs((WAIT_FIRST << step).min(WAIT_MAX)));
        }
    }
}

#[derive(Default)]
pub struct Engine {
    config: Mutex<Option<Config>>,
    locked: AtomicBool,
    /// Held while a password is checked, so that parallel calls cannot get around the wait.
    tries: Mutex<Tries>,
    /// Since when the window has not been in front.
    away: Mutex<Option<Instant>>,
}

/// What the pages know of the lock.
#[derive(Clone, Copy, Serialize)]
pub struct View {
    on: bool,
    auto: u32,
}

// ---------- the password ----------

fn derive(password: &str, salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, iterations, &mut out);
    out
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

fn unb64(text: &str) -> Option<Vec<u8>> {
    base64::engine::general_purpose::STANDARD.decode(text).ok()
}

fn make(password: &str, auto_lock_min: u32) -> Result<Config, String> {
    let mut salt = [0u8; 16];
    getrandom::getrandom(&mut salt).map_err(|e| format!("Нет случайных чисел: {e}"))?;
    Ok(Config {
        salt: b64(&salt),
        hash: b64(&derive(password, &salt, ITERATIONS)),
        iterations: ITERATIONS,
        auto_lock_min,
    })
}

fn matches(config: &Config, password: &str) -> bool {
    let (Some(salt), Some(hash)) = (unb64(&config.salt), unb64(&config.hash)) else {
        return false;
    };
    let got = derive(password, &salt, config.iterations);
    // every byte is compared, however early they differ
    hash.len() == got.len() && hash.iter().zip(got).fold(0, |d, (a, b)| d | (a ^ b)) == 0
}

// ---------- lock.json ----------

fn path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    Ok(dir.join("lock.json"))
}

fn read(path: &Path) -> Option<Config> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                crate::log_line(&format!("lock.json is not read: {e}"));
            }
            return None;
        }
    };
    let config = serde_json::from_slice::<Config>(&bytes).ok().filter(|c| {
        c.iterations >= ITERATIONS_MIN && unb64(&c.hash).is_some_and(|h| h.len() == 32)
    });
    let Some(mut config) = config else {
        crate::log_line("lock.json is broken, the lock is off");
        return None;
    };
    if !AUTO_MINUTES.contains(&config.auto_lock_min) {
        config.auto_lock_min = 0;
    }
    Some(config)
}

/// Without the `.bak` of the other files: an old password must not stay on the disk.
fn write(path: &Path, config: Option<&Config>) -> std::io::Result<()> {
    let Some(config) = config else {
        return match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec(config)?)?;
    std::fs::rename(&tmp, path)
}

/// Saves and takes over the new settings; on an error the old ones stay in force.
fn store<R: Runtime>(app: &AppHandle<R>, config: Option<Config>) -> Result<(), String> {
    write(&path(app)?, config.as_ref())
        .map_err(|e| format!("Не удалось сохранить: {e}. Проверьте место на диске."))?;
    *app.state::<State>().lock.config.lock_ok() = config;
    crate::notify_changed(app);
    Ok(())
}

// ---------- locked / open ----------

/// At start, before any page is made: with a password the app starts locked.
pub fn load<R: Runtime>(app: &AppHandle<R>) {
    let config = path(app).ok().and_then(|p| read(&p));
    let engine = &app.state::<State>().lock;
    engine.locked.store(config.is_some(), Ordering::SeqCst);
    *engine.config.lock_ok() = config;
}

pub fn is_locked<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.state::<State>().lock.locked.load(Ordering::SeqCst)
}

pub fn view<R: Runtime>(app: &AppHandle<R>) -> View {
    let state = app.state::<State>();
    let config = state.lock.config.lock_ok();
    View {
        on: config.is_some(),
        auto: config.as_ref().map_or(0, |c| c.auto_lock_min),
    }
}

/// Builds the lock page over the whole window. Never call it from a WebView2 event.
pub fn cover<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<State>();
    let _building = state.building.lock_ok();
    if !is_locked(app) || app.get_webview(LABEL).is_some() {
        return;
    }
    let (Some(window), Some(size)) = (app.get_window("main"), crate::window_size(app)) else {
        return;
    };
    let page = crate::local_page(app, LABEL, "lock.html");
    match window.add_child(page, LogicalPosition::new(0.0, 0.0), size) {
        Ok(w) => {
            let _ = w.set_focus();
        }
        Err(e) => crate::log_line(&format!("cannot create the lock page: {e}")),
    }
}

/// Locks the app. Without a password there is nothing to lock with.
pub fn enter<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<State>();
    if state.lock.config.lock_ok().is_none() || state.lock.locked.swap(true, Ordering::SeqCst) {
        return;
    }
    crate::show_current(app);
    let app = app.clone();
    std::thread::spawn(move || cover(&app));
}

fn leave<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<State>();
    *state.lock.away.lock_ok() = None;
    if !state.lock.locked.swap(false, Ordering::SeqCst) {
        return;
    }
    crate::show_current(app);
    {
        let _building = state.building.lock_ok();
        if let Some(w) = app.get_webview(LABEL) {
            let _ = w.close();
        }
    }
    crate::notify_changed(app);
}

/// The window is the one the user works in.
#[cfg(windows)]
fn in_front<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.get_window("main")
        .and_then(|w| w.hwnd().ok())
        .is_some_and(|h| crate::night::in_front(h.0 as isize))
}

#[cfg(not(windows))]
fn in_front<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.get_window("main")
        .and_then(|w| w.is_focused().ok())
        .unwrap_or(false)
}

/// The time without the window in front is over `auto` minutes.
fn overdue(away: &mut Option<Instant>, in_front: bool, auto: u32, now: Instant) -> bool {
    if in_front {
        *away = None;
        return false;
    }
    let since = *away.get_or_insert(now);
    auto > 0 && now.duration_since(since) >= Duration::from_secs(u64::from(auto) * 60)
}

/// Every few seconds: the auto-lock.
pub fn tick<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<State>();
    let Some(auto) = state
        .lock
        .config
        .lock_ok()
        .as_ref()
        .map(|c| c.auto_lock_min)
    else {
        return;
    };
    let front = in_front(app);
    let due = overdue(&mut state.lock.away.lock_ok(), front, auto, Instant::now());
    if due {
        enter(app);
    }
}

/// Checks the password, with the wait after too many wrong ones.
fn check<R: Runtime>(app: &AppHandle<R>, password: &str) -> Result<(), String> {
    let state = app.state::<State>();
    let mut tries = state.lock.tries.lock_ok();
    if let Some(n) = tries.wait(Instant::now()) {
        return Err(format!("wait:{n}"));
    }
    let Some(config) = state.lock.config.lock_ok().clone() else {
        return Ok(());
    };
    if matches(&config, password) {
        *tries = Tries::default();
        return Ok(());
    }
    tries.fail(Instant::now());
    Err(match tries.wait(Instant::now()) {
        Some(n) => format!("wait:{n}"),
        None => "Неверный пароль".into(),
    })
}

// ---------- commands ----------

fn from<R: Runtime>(webview: &Webview<R>, labels: &[&str]) -> Result<(), String> {
    if labels.contains(&webview.label()) {
        Ok(())
    } else {
        Err("forbidden".into())
    }
}

/// The lock page's password. `Err("wait:N")` = too many tries, wait N seconds.
#[tauri::command(async)]
pub fn lock_open<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    password: String,
) -> Result<(), String> {
    from(&webview, &[LABEL])?;
    check(&app, &password)?;
    // The answer first, then the page that asked goes away.
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(180));
        leave(&app);
    });
    Ok(())
}

#[tauri::command(async)]
pub fn lock_now<R: Runtime>(webview: Webview<R>, app: AppHandle<R>) -> Result<(), String> {
    from(&webview, &[RAIL_LABEL, PANEL_LABEL])?;
    enter(&app);
    Ok(())
}

/// Sets the password, or changes it (`current` = the one that is set).
#[tauri::command(async)]
pub fn lock_set<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    password: String,
    current: String,
) -> Result<(), String> {
    from(&webview, &[PANEL_LABEL])?;
    check(&app, &current)?;
    if password.chars().count() < MIN_LENGTH {
        return Err(format!("Не короче {MIN_LENGTH} символов"));
    }
    let auto = view(&app).auto;
    store(&app, Some(make(&password, auto)?))
}

#[tauri::command(async)]
pub fn lock_off<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    current: String,
) -> Result<(), String> {
    from(&webview, &[PANEL_LABEL])?;
    check(&app, &current)?;
    store(&app, None)
}

#[tauri::command(async)]
pub fn lock_auto<R: Runtime>(
    webview: Webview<R>,
    app: AppHandle<R>,
    minutes: u32,
) -> Result<(), String> {
    from(&webview, &[PANEL_LABEL])?;
    let config = app.state::<State>().lock.config.lock_ok().clone();
    match config {
        Some(config) if AUTO_MINUTES.contains(&minutes) => store(
            &app,
            Some(Config {
                auto_lock_min: minutes,
                ..config
            }),
        ),
        _ => Err("Сначала задайте пароль".into()),
    }
}

/// Tells the lock page to take the focus again (the window came back from the tray).
pub fn refocus<R: Runtime>(app: &AppHandle<R>) {
    if is_locked(app) {
        if let Some(w) = app.get_webview(LABEL) {
            let _ = w.set_focus();
            let _ = app.emit_to(LABEL, "lock-focus", ());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As `make`, with few rounds: the tests are built without optimisation.
    fn quick(password: &str) -> Config {
        let salt = [7u8; 16];
        Config {
            salt: b64(&salt),
            hash: b64(&derive(password, &salt, 10)),
            iterations: 10,
            auto_lock_min: 5,
        }
    }

    #[test]
    fn known_hash() {
        // RFC 7914, section 11: PBKDF2-HMAC-SHA-256 ("passwd", "salt", 1)
        let hex: String = derive("passwd", b"salt", 1)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(
            hex,
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc"
        );
    }

    #[test]
    fn password_is_checked() {
        let c = quick("пароль");
        assert!(matches(&c, "пароль"));
        assert!(!matches(&c, "Пароль"));
        assert!(!matches(&c, ""));
        let broken = Config {
            hash: String::new(),
            ..c
        };
        assert!(!matches(&broken, ""));
    }

    #[test]
    fn wrong_passwords_wait() {
        let now = Instant::now();
        let mut t = Tries::default();
        for _ in 0..FREE_TRIES - 1 {
            t.fail(now);
            assert_eq!(t.wait(now), None);
        }
        let mut waits = Vec::new();
        for _ in 0..6 {
            t.fail(now);
            waits.push(t.until.unwrap().duration_since(now).as_secs());
        }
        assert_eq!(waits, [30, 60, 120, 240, 300, 300]);
        assert_eq!(t.wait(now + Duration::from_secs(300)), None);
        for _ in 0..100 {
            t.fail(now);
        }
        assert_eq!(t.until, Some(now + Duration::from_secs(WAIT_MAX)));
    }

    #[test]
    fn file_round_trip() {
        let dir = std::env::temp_dir().join(format!("hivo-lock-{}", crate::new_id()));
        let file = dir.join("lock.json");
        assert_eq!(read(&file), None);
        let c = Config {
            iterations: ITERATIONS,
            ..quick("1234")
        };
        write(&file, Some(&c)).unwrap();
        assert_eq!(read(&file), Some(c.clone()));
        // too few rounds or an unknown delay: not taken as they are
        write(&file, Some(&quick("1234"))).unwrap();
        assert_eq!(read(&file), None);
        let odd = Config {
            auto_lock_min: 7,
            ..c
        };
        write(&file, Some(&odd)).unwrap();
        assert_eq!(read(&file).unwrap().auto_lock_min, 0);
        std::fs::write(&file, b"oops").unwrap();
        assert_eq!(read(&file), None);
        write(&file, None).unwrap();
        write(&file, None).unwrap();
        assert!(!file.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn auto_lock_counts_time_away() {
        let t0 = Instant::now();
        let min = |n: u64| t0 + Duration::from_secs(n * 60);
        let mut away = None;
        assert!(!overdue(&mut away, false, 5, t0));
        assert!(!overdue(&mut away, false, 5, min(4)));
        assert!(!overdue(&mut away, true, 5, min(4)));
        assert!(!overdue(&mut away, false, 5, min(6)));
        assert!(overdue(&mut away, false, 5, min(11)));
        assert!(!overdue(&mut away, false, 0, min(500)));
    }
}
