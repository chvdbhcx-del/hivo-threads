//! Cloud updates, the scheme of the Hivo family: releases are published in the public repo
//! chvdbhcx-del/hivo-threads by its workflow `windows.yml` with the tag
//! `hivothreads-vX.Y.Z-build.N`, an NSIS installer and `SHA256SUMS.txt` signed with minisign
//! (secret UPDATE_SIGNING_KEY there, public half in `desktop/update-key.pub`; the signature's
//! trusted comment names the tag). The app checks the release list 20 s after start and every hour,
//! shows a button on the rail, and on a click downloads the signed checksums, checks the signature,
//! downloads the installer, checks its SHA-256 in memory, writes it to a fresh temp folder, starts it
//! in passive mode (/P, /R = start the app again, /UPDATE = over the installed one) and quits. The page never sees a URL: everything
//! comes from the release found here.

use std::io::Read;

use serde::{Deserialize, Serialize};

const RELEASES: &str =
    "https://api.github.com/repos/chvdbhcx-del/hivo-threads/releases?per_page=100";
const RELEASE_PREFIX: &str = "https://github.com/chvdbhcx-del/hivo-threads/releases/download/";
const TAG_PREFIX: &str = "hivothreads-v";
const SUMS_NAME: &str = "SHA256SUMS.txt";
const MAX_INSTALLER: u64 = 200 * 1024 * 1024;
const MAX_SMALL: u64 = 2 * 1024 * 1024;

/// The update signing key's public half (minisign). `tools/new-update-key.mjs` made the pair and put
/// the secret half straight into the repository's secrets; `tools/minisign.mjs` signs with it.
const UPDATE_PUBLIC_KEY: &str = include_str!("../update-key.pub");

#[derive(Clone, Debug, Serialize)]
pub struct Update {
    pub tag: String,
    pub version: String,
    pub build: u64,
    #[serde(skip)]
    installer_url: String,
    #[serde(skip)]
    installer_name: String,
    #[serde(skip)]
    sums_url: String,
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
        let installer = r.assets.iter().find(|a| {
            a.name.ends_with("-setup.exe")
                && plain(&a.name)
                && a.browser_download_url == format!("{base}{}", a.name)
        });
        let sums = r.assets.iter().find(|a| {
            a.name == SUMS_NAME && a.browser_download_url == format!("{base}{SUMS_NAME}")
        });
        let (Some(installer), Some(sums)) = (installer, sums) else {
            continue;
        };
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
                installer_url: installer.browser_download_url.clone(),
                installer_name: installer.name.clone(),
                sums_url: sums.browser_download_url.clone(),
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

fn expected_sum(sums: &str, name: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (hex, file) = line.trim().split_once(char::is_whitespace)?;
        let file = file.trim_start().trim_start_matches('*');
        (file == name && hex.len() == 64 && hex.chars().all(|c| c.is_ascii_hexdigit()))
            .then(|| hex.to_ascii_lowercase())
    })
}

fn check_signature(key: &str, sums: &[u8], sig: &str, tag: &str) -> Result<(), String> {
    let key = minisign_verify::PublicKey::from_base64(key.trim()).map_err(|e| e.to_string())?;
    let sig = minisign_verify::Signature::decode(sig).map_err(|_| "подпись повреждена")?;
    key.verify(sums, &sig, false)
        .map_err(|_| "контрольные суммы не совпадают с подписью")?;
    let field = format!("tag:{tag}");
    if !sig.trusted_comment().split(['\t', ' ']).any(|f| f == field) {
        return Err("подпись от другого выпуска".into());
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Downloads and checks the installer, returns the path of the checked file.
pub fn download(update: &Update) -> Result<std::path::PathBuf, String> {
    use std::io::Write;
    let sums = get(&update.sums_url, MAX_SMALL)?;
    let sig = get(&format!("{}.minisig", update.sums_url), MAX_SMALL)
        .map_err(|_| "выпуск не подписан".to_string())?;
    check_signature(
        UPDATE_PUBLIC_KEY,
        &sums,
        &String::from_utf8_lossy(&sig),
        &update.tag,
    )?;
    let expected = expected_sum(&String::from_utf8_lossy(&sums), &update.installer_name)
        .ok_or("установщика нет в списке контрольных сумм")?;
    let installer = get(&update.installer_url, MAX_INSTALLER)?;
    if sha256_hex(&installer) != expected {
        return Err("скачанный установщик повреждён".into());
    }
    let tmp = std::env::temp_dir();
    if let Ok(entries) = std::fs::read_dir(&tmp) {
        for e in entries.flatten() {
            if e.file_name()
                .to_string_lossy()
                .starts_with("HivoThreads-update-")
            {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let mut rnd = [0u8; 16];
    getrandom::getrandom(&mut rnd).map_err(|e| e.to_string())?;
    let suffix: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
    let dir = tmp.join(format!("HivoThreads-update-{suffix}"));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let path = dir.join(&update.installer_name);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    f.write_all(&installer).map_err(|e| e.to_string())?;
    f.sync_all().map_err(|e| e.to_string())?;
    Ok(path)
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
            assets: vec![
                Asset {
                    name: "HivoThreads-setup.exe".into(),
                    browser_download_url: format!("{base}HivoThreads-setup.exe"),
                },
                Asset {
                    name: SUMS_NAME.into(),
                    browser_download_url: format!("{base}{SUMS_NAME}"),
                },
            ],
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
    }

    #[test]
    fn foreign_urls_refused() {
        let mut r = rel("hivothreads-v0.2.0-build.6", false);
        r.assets[0].browser_download_url = "https://evil.example/x-setup.exe".into();
        assert!(pick(vec![r], "0.1.0", 1).is_none());
    }

    #[test]
    fn sums() {
        let s = format!("{}  HivoThreads-setup.exe\n", "a".repeat(64));
        assert_eq!(
            expected_sum(&s, "HivoThreads-setup.exe"),
            Some("a".repeat(64))
        );
        assert_eq!(expected_sum(&s, "other.exe"), None);
    }

    /// A pair made only for this test; the secret half was never saved.
    const TEST_KEY: &str = "RWTt2i9P9Ft+jT4qyX1D/yu3N2NrjReQqur5qALSDdipy4my3s+xVVKK";
    const SIGNED_SUMS: &str = "x  a.exe\n";
    const SIGNED_SIG: &str = "untrusted comment: signature from Hivo Threads update key 8D7E5BF44F2FDAED\nRUTt2i9P9Ft+jdfymRnyAV3/ZzFqaYvOQQolkvkxI2cKuflx5O98nGpaZd8Gctwm8GGowZyzYdw4ppYn2ll1vrrDlCVgjgYBzAw=\ntrusted comment: timestamp:1\tfile:S.txt\ttag:hivothreads-v9.9.9-build.1\nZPfVLVquHIrltzXucJ1zVRqK/22B43r5ehUeM+EWFNB2n8Z9or3ax4M15ArZnRnUJ3j0x5pvYUtvdwA34ULmDg==\n";

    #[test]
    fn signature() {
        let tag = "hivothreads-v9.9.9-build.1";
        let check =
            |sums: &str, tag: &str| check_signature(TEST_KEY, sums.as_bytes(), SIGNED_SIG, tag);
        assert!(check(SIGNED_SUMS, tag).is_ok());
        // another release's tag
        assert!(check(SIGNED_SUMS, "hivothreads-v9.9.9-build.2").is_err());
        // a changed list
        assert!(check("y  a.exe\n", tag).is_err());
        // another key
        let other = "RWTVBLKk8LxrgECpv+S3vys0VoR4VRl6DlnPK3eByrdJbRjLDw4EjVu7";
        assert!(check_signature(other, SIGNED_SUMS.as_bytes(), SIGNED_SIG, tag).is_err());
    }

    /// The key the releases are signed with is in place and well formed.
    #[test]
    fn release_key() {
        assert!(minisign_verify::PublicKey::from_base64(UPDATE_PUBLIC_KEY.trim()).is_ok());
    }
}
