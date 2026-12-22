//! New versions: releases are published in the public repo chvdbhcx-del/hivo-threads by its workflow
//! `windows.yml` with the tag `hivothreads-vX.Y.Z-build.N` and an NSIS installer. The app checks the
//! release list 20 s after start and every hour and shows a button on the rail; a click opens the
//! release page in the browser, where the user downloads the installer. Nothing is downloaded or
//! started by the app itself: the releases are not signed, so it could not tell a real one.

use std::io::Read;

use serde::{Deserialize, Serialize};

const RELEASES: &str =
    "https://api.github.com/repos/chvdbhcx-del/hivo-threads/releases?per_page=100";
const RELEASE_PREFIX: &str = "https://github.com/chvdbhcx-del/hivo-threads/releases/download/";
const TAG_PREFIX: &str = "hivothreads-v";
#[derive(Clone, Debug, Serialize)]
pub struct Update {
    pub tag: String,
    pub version: String,
    pub build: u64,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// This build's number: `HIVOTHREADS_BUILD` at compile time (the CI run), 0 for a build made by hand.
pub fn current_build() -> u64 {
    option_env!("HIVOTHREADS_BUILD")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

fn parse_version(v: &str) -> Option<(u64, u64, u64)> {
    let mut it = v.split('.').map(|p| p.parse::<u64>().ok());
    let triple = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(triple)
}

fn parse_tag(tag: &str) -> Option<((u64, u64, u64), u64)> {
    let (version, build) = tag.strip_prefix(TAG_PREFIX)?.split_once("-build.")?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(build) || !version.split('.').all(digits) {
        return None;
    }
    Some((parse_version(version)?, build.parse().ok()?))
}

/// Newer version, or the same version with a newer build (a hand-made build 0 only takes a newer version).
fn is_newer(tag: &str, current: &str, build: u64) -> bool {
    let (Some((tv, tb)), Some(cur)) = (parse_tag(tag), parse_version(current)) else {
        return false;
    };
    if tv != cur {
        return tv > cur;
    }
    build > 0 && tb > build
}

fn plain(s: &str) -> bool {
    !s.is_empty()
        && !s.contains("..")
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn pick(releases: Vec<Release>, current: &str, build: u64) -> Option<Update> {
    type Key = ((u64, u64, u64), u64);
    let mut best: Option<(Key, Update)> = None;
    for r in releases {
        if r.draft || r.prerelease || !plain(&r.tag_name) || !is_newer(&r.tag_name, current, build)
        {
            continue;
        }
        let key = parse_tag(&r.tag_name)?;
        let base = format!("{RELEASE_PREFIX}{}/", r.tag_name);
        let installer = r.assets.iter().any(|a| {
            a.name.ends_with("-setup.exe")
                && plain(&a.name)
                && a.browser_download_url == format!("{base}{}", a.name)
        });
        if !installer {
            continue;
        }
        if best.as_ref().is_some_and(|(k, _)| *k >= key) {
            continue;
        }
        let ((a, b, c), n) = key;
        best = Some((
            key,
            Update {
                tag: r.tag_name.clone(),
                version: format!("{a}.{b}.{c}"),
                build: n,
            },
        ));
    }
    best.map(|(_, u)| u)
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(20))
        .timeout_read(std::time::Duration::from_secs(60))
        .user_agent("HivoThreads-updater")
        .build()
}

fn get(url: &str, max: u64) -> Result<Vec<u8>, String> {
    let res = agent().get(url).call().map_err(|e| e.to_string())?;
    let mut body = Vec::new();
    res.into_reader()
        .take(max)
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    Ok(body)
}

/// The newest release newer than this app, if any.
pub fn check() -> Result<Option<Update>, String> {
    let body = get(RELEASES, 8 * 1024 * 1024)?;
    let releases: Vec<Release> = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    Ok(pick(releases, current_version(), current_build()))
}

/// The page of a release found by `check`.
pub fn page(update: &Update) -> String {
    format!(
        "https://github.com/chvdbhcx-del/hivo-threads/releases/tag/{}",
        update.tag
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(tag: &str, pre: bool) -> Release {
        let base = format!("{RELEASE_PREFIX}{tag}/");
        Release {
            tag_name: tag.into(),
            draft: false,
            prerelease: pre,
            assets: vec![Asset {
                name: "HivoThreads-setup.exe".into(),
                browser_download_url: format!("{base}HivoThreads-setup.exe"),
            }],
        }
    }

    #[test]
    fn tags() {
        assert!(is_newer("hivothreads-v0.2.0-build.3", "0.1.0", 9));
        assert!(is_newer("hivothreads-v0.1.0-build.10", "0.1.0", 9));
        assert!(!is_newer("hivothreads-v0.1.0-build.9", "0.1.0", 9));
        assert!(!is_newer("hivothreads-v0.1.0-build.10", "0.1.0", 0));
        assert!(!is_newer("lite-v9.0.0-build.1", "0.1.0", 1));
        assert!(!is_newer("hivogram-v9.0.0-build.1", "0.1.0", 1));
    }

    #[test]
    fn picks_newest_stable() {
        let u = pick(
            vec![
                rel("hivothreads-v0.1.0-build.5", false),
                rel("hivothreads-v0.3.0-build.7", true),
                rel("hivothreads-v0.2.0-build.6", false),
            ],
            "0.1.0",
            4,
        )
        .unwrap();
        assert_eq!(u.tag, "hivothreads-v0.2.0-build.6");
        assert_eq!(u.build, 6);
        assert!(page(&u).ends_with("/releases/tag/hivothreads-v0.2.0-build.6"));
    }

    #[test]
    fn foreign_urls_refused() {
        let mut r = rel("hivothreads-v0.2.0-build.6", false);
        r.assets[0].browser_download_url = "https://evil.example/x-setup.exe".into();
        assert!(pick(vec![r], "0.1.0", 1).is_none());
    }
}
