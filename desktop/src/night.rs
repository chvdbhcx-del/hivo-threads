//! Times of day for «Тихие часы», and whether the app's window is the one in front.

/// «22:00» as minutes since midnight; None = no time.
pub fn parse_hm(t: &str) -> Option<u32> {
    let (h, m) = t.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

/// Inside the window from `from` till `to` (minutes since midnight; `from` = `to` = all day):
/// Some(the day number on which this night began).
pub fn window_key(from: u32, to: u32, local: i64) -> Option<i64> {
    let m = local.rem_euclid(1440) as u32;
    let inside = match from.cmp(&to) {
        std::cmp::Ordering::Equal => true,
        std::cmp::Ordering::Less => m >= from && m < to,
        std::cmp::Ordering::Greater => m >= from || m < to,
    };
    inside.then(|| (local - from as i64).div_euclid(1440))
}

/// The hours «с» and «до» as minutes since midnight; None = a value that is no time.
pub fn hours(from: &str, to: &str) -> Option<(u32, u32)> {
    Some((parse_hm(from)?, parse_hm(to)?))
}

/// «Тихие часы» as they are kept: «9:5» becomes «09:05», a value that is no time the usual one.
pub fn clean_hours(from: &str, to: &str) -> (String, String) {
    (
        hm(parse_hm(from).unwrap_or(22 * 60)),
        hm(parse_hm(to).unwrap_or(8 * 60)),
    )
}

/// Minutes since midnight on the computer's own clock.
#[cfg(windows)]
pub fn clock_min() -> i64 {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetLocalTime(p: *mut [u16; 8]);
    }
    // SYSTEMTIME: year, month, day of week, day, hour, minute, second, millisecond
    let mut t = [0u16; 8];
    // SAFETY: a valid out pointer to the 16 bytes of a SYSTEMTIME.
    unsafe { GetLocalTime(&mut t) };
    i64::from(t[4]) * 60 + i64::from(t[5])
}

/// Only Windows is released; elsewhere (tests) the clock is UTC.
#[cfg(not(windows))]
pub fn clock_min() -> i64 {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    s.map_or(0, |d| (d.as_secs() / 60 % 1440) as i64)
}

fn hm(m: u32) -> String {
    format!("{:02}:{:02}", m / 60, m % 60)
}

/// The app's window is in front and not minimised. `hwnd` = the main window's handle.
#[cfg(windows)]
pub fn in_front(hwnd: isize) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetForegroundWindow() -> isize;
        fn GetAncestor(h: isize, flags: u32) -> isize;
        fn IsIconic(h: isize) -> i32;
    }
    const GA_ROOT: u32 = 2;
    // SAFETY: plain Win32 calls; a stale handle only makes them fail.
    unsafe {
        if hwnd == 0 || IsIconic(hwnd) != 0 {
            return false;
        }
        let fg = GetForegroundWindow();
        fg != 0 && GetAncestor(fg, GA_ROOT) == hwnd
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_hours_are_kept_as_times() {
        assert_eq!(clean_hours("9:05", "x"), ("09:05".into(), "08:00".into()));
        assert_eq!(hours("22:00", "08:00"), Some((1320, 480)));
        assert_eq!(hours("25:00", "08:00"), None);
        assert!((0..1440).contains(&clock_min()));
    }

    #[test]
    fn the_window() {
        // over midnight, inside one day, all day
        assert!(window_key(22 * 60, 8 * 60, 23 * 60).is_some());
        assert!(window_key(22 * 60, 8 * 60, 7 * 60).is_some());
        assert!(window_key(22 * 60, 8 * 60, 8 * 60).is_none());
        assert_eq!(window_key(13 * 60, 14 * 60, 13 * 60 + 5), Some(0));
        assert_eq!(window_key(13 * 60, 14 * 60, 14 * 60), None);
        assert_eq!(window_key(600, 600, 1440 + 600), Some(1));
    }
}
