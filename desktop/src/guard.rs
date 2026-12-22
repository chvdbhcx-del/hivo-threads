//! What a Threads page may touch on this computer.
//!
//! - No File System Access API (`showOpenFilePicker`, `showSaveFilePicker`, `showDirectoryPicker`,
//!   `getAsFileSystemHandle`): the page can never get a handle to a file or folder on disk, so it
//!   cannot read a folder, write back to a file or keep access between sessions.
//! - No folder uploads (`webkitdirectory`, dropped folders): a whole directory cannot be sent.
//! - Files reach the page only one at a time, when the user picks them in the system dialog,
//!   drags them in or pastes them. In the strict mode (`FilesMode::Off`) even that is blocked,
//!   the clipboard gives the page text only.
//! - Browser permissions that reach into the device are refused without asking: file system,
//!   fonts list, geolocation, sensors, MIDI, window management, automatic multiple downloads.
//!   Microphone and camera are asked for as in a browser. Notifications are refused: Hivo Threads
//!   shows its own, which follow its quiet hours, groups and lock.
//! - Downloads go only to `Downloads\Hivo Threads`, never to a path the page suggests.

use serde::{Deserialize, Serialize};
use tauri::webview::{PermissionKind, PermissionResponse};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FilesMode {
    /// Files only through the system file dialog, drag-and-drop or paste.
    #[default]
    Picker,
    /// No files at all: the page cannot open a file dialog and dropped / pasted files are ignored.
    Off,
}

const SCRIPT: &str = r#"(() => {
  'use strict';
  const FILES_OFF = __FILES_OFF__;
  const lock = (obj, key, value) => {
    try { Object.defineProperty(obj, key, { value, writable: false, configurable: false }); } catch (_) {}
  };
  // File System Access API: no handles to files or folders on disk.
  for (const k of ['showOpenFilePicker', 'showSaveFilePicker', 'showDirectoryPicker', 'chooseFileSystemEntries']) {
    lock(window, k, undefined);
  }
  if (window.DataTransferItem) {
    lock(DataTransferItem.prototype, 'getAsFileSystemHandle', undefined);
    const entry = DataTransferItem.prototype.webkitGetAsEntry;
    if (entry) {
      lock(DataTransferItem.prototype, 'webkitGetAsEntry', function () {
        const e = entry.call(this);
        return e && e.isDirectory ? null : e;   // no dropped folders
      });
    }
  }
  // No folder uploads.
  try {
    Object.defineProperty(HTMLInputElement.prototype, 'webkitdirectory', { get() { return false; }, set() {}, configurable: false });
  } catch (_) {}
  const setAttr = Element.prototype.setAttribute;
  lock(Element.prototype, 'setAttribute', function (name, value) {
    const n = String(name).toLowerCase();
    if (this instanceof HTMLInputElement && (n === 'webkitdirectory' || n === 'directory' || n === 'mozdirectory')) return;
    return setAttr.call(this, name, value);
  });
  if (!FILES_OFF) return;

  // Strict mode: no files at all.
  const isFile = (el) => el instanceof HTMLInputElement && String(el.type).toLowerCase() === 'file';
  const click = HTMLInputElement.prototype.click;
  lock(HTMLInputElement.prototype, 'click', function () { if (!isFile(this)) return click.call(this); });
  const showPicker = HTMLInputElement.prototype.showPicker;
  if (showPicker) {
    lock(HTMLInputElement.prototype, 'showPicker', function () { if (!isFile(this)) return showPicker.call(this); });
  }
  const stop = (e) => { e.preventDefault(); e.stopImmediatePropagation(); };
  window.addEventListener('click', (e) => { if (isFile(e.target)) stop(e); }, true);
  const hasFiles = (dt) => !!dt && Array.from(dt.types || []).includes('Files');
  for (const t of ['dragover', 'drop']) {
    window.addEventListener(t, (e) => { if (e.isTrusted && hasFiles(e.dataTransfer)) stop(e); }, true);
  }
  window.addEventListener('paste', (e) => { if (e.isTrusted && hasFiles(e.clipboardData)) stop(e); }, true);
  // The async clipboard API: text only.
  if (window.Clipboard && Clipboard.prototype.read && window.ClipboardItem) {
    const read = Clipboard.prototype.read;
    lock(Clipboard.prototype, 'read', function () {
      return read.apply(this, arguments).then((items) => items.map((it) => {
        const t = it.types.filter((x) => x.startsWith('text/'));
        if (t.length === it.types.length) return it;
        if (!t.length) return null;
        const o = {};
        for (const x of t) o[x] = it.getType(x);
        return new ClipboardItem(o);
      }).filter(Boolean));
    });
  }
})();"#;

/// The script that runs in every frame of a Threads page before the page's own code.
pub fn init_script(mode: FilesMode) -> String {
    let off = mode == FilesMode::Off;
    SCRIPT.replace("__FILES_OFF__", if off { "true" } else { "false" })
}

pub fn permission(kind: PermissionKind) -> PermissionResponse {
    match kind {
        PermissionKind::FileSystemAccess
        | PermissionKind::LocalFonts
        | PermissionKind::Geolocation
        | PermissionKind::Sensors
        | PermissionKind::Midi
        | PermissionKind::WindowManagement
        | PermissionKind::AutomaticDownloads
        | PermissionKind::Notifications => PermissionResponse::Deny,
        // Microphone, camera, clipboard: asked as in a browser.
        _ => PermissionResponse::Default,
    }
}

/// A file name the page suggested, reduced to a safe plain name.
pub fn safe_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim();
    let cleaned: String = cleaned.chars().take(150).collect();
    if cleaned.is_empty() {
        "file".into()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names() {
        assert_eq!(safe_file_name("..\\..\\evil.exe"), "_.._evil.exe");
        assert_eq!(safe_file_name("photo.jpg"), "photo.jpg");
        assert_eq!(safe_file_name("..."), "file");
        assert_eq!(safe_file_name("a:b"), "a_b");
    }

    #[test]
    fn script_modes() {
        assert!(init_script(FilesMode::Off).contains("const FILES_OFF = true;"));
        assert!(init_script(FilesMode::Picker).contains("const FILES_OFF = false;"));
    }

    #[test]
    fn permissions() {
        for no in [PermissionKind::Geolocation, PermissionKind::Notifications] {
            assert_eq!(permission(no), PermissionResponse::Deny);
        }
        assert_eq!(
            permission(PermissionKind::Camera),
            PermissionResponse::Default
        );
    }
}
