//! Project files for Home: every project has a file, so starting a new one never replaces
//! another. Projects not saved anywhere else live in MiniCut's own Projects folder.
use std::{
    fs,
    path::{Path, PathBuf},
};

use minicut::media;

/// Where projects without a file of their own are kept.
pub(super) fn dir() -> PathBuf {
    media::support_dir().join("Projects")
}

/// A free file in the Projects folder named after the project: "Name.minicut", "Name 2.minicut"…
pub(super) fn new_file(name: &str) -> PathBuf {
    let dir = dir();
    let _ = fs::create_dir_all(&dir);
    let stem: String = name
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, '/' | ':' | '\\') {
                '-'
            } else {
                c
            }
        })
        .collect();
    let stem = if stem.is_empty() {
        "Untitled".into()
    } else {
        stem
    };
    let mut path = dir.join(format!("{stem}.minicut"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem} {n}.minicut"));
        n += 1;
    }
    path
}

/// Whether MiniCut keeps this file itself (rather than the user saving it somewhere).
pub(super) fn is_managed(path: &Path) -> bool {
    let dir = dir();
    let dir = dir.canonicalize().unwrap_or(dir);
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    path.starts_with(dir)
}

/// The file of the project that was open when MiniCut last ran.
fn current_file() -> PathBuf {
    media::support_dir().join("Current.json")
}
pub(super) fn current() -> Option<PathBuf> {
    fs::read(current_file())
        .ok()
        .and_then(|b| serde_json::from_slice::<PathBuf>(&b).ok())
        .filter(|p| p.exists())
}
pub(super) fn set_current(path: Option<&Path>) {
    let _ = fs::create_dir_all(media::support_dir());
    match path {
        Some(path) => {
            if let Ok(bytes) = serde_json::to_vec(path) {
                let _ = fs::write(current_file(), bytes);
            }
        }
        None => {
            let _ = fs::remove_file(current_file());
        }
    }
}

/// Moves a project file to the Trash, where Finder can put it back.
pub(super) fn trash(path: &Path) -> Result<(), String> {
    if let Some(dir) = std::env::var_os("MINICUT_TRASH_DIR") {
        // Tests: a folder standing in for the Trash.
        let dir = PathBuf::from(dir);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        return fs::rename(path, dir.join(path.file_name().unwrap_or_default()))
            .map_err(|e| e.to_string());
    }
    trash_native(path)
}

#[cfg(target_os = "macos")]
fn trash_native(path: &Path) -> Result<(), String> {
    use objc2::{
        class, msg_send,
        runtime::{AnyObject, Bool},
    };
    let text =
        std::ffi::CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
    let moved = unsafe {
        let string: *mut AnyObject =
            msg_send![class!(NSString), stringWithUTF8String: text.as_ptr()];
        let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: string];
        let manager: *mut AnyObject = msg_send![class!(NSFileManager), defaultManager];
        let ok: Bool = msg_send![
            manager,
            trashItemAtURL: url,
            resultingItemURL: std::ptr::null_mut::<*mut AnyObject>(),
            error: std::ptr::null_mut::<*mut AnyObject>()
        ];
        ok.as_bool()
    };
    if moved {
        Ok(())
    } else {
        Err(format!("Could not move {} to the Trash.", path.display()))
    }
}

#[cfg(not(target_os = "macos"))]
fn trash_native(path: &Path) -> Result<(), String> {
    fs::remove_file(path).map_err(|e| e.to_string())
}
