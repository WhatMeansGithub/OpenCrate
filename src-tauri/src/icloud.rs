//! Has iCloud Drive really uploaded a folder's files? Copying a file into
//! iCloud Drive succeeds even when the account is full and nothing is sent,
//! so macOS has to be asked file by file.

use std::path::Path;

/// How many files under `folder` iCloud hasn't uploaded yet. `None` if the
/// folder isn't in iCloud Drive (or this isn't macOS): nothing to say then.
/// Only reads file attributes; nothing is opened or downloaded.
#[cfg(target_os = "macos")]
pub fn not_uploaded(folder: &Path) -> Option<usize> {
    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSURLIsUbiquitousItemKey, NSURLUbiquitousItemIsUploadedKey};

    // Reading one of Foundation's constant strings is `unsafe` in Rust.
    let (in_icloud, uploaded) =
        unsafe { (NSURLIsUbiquitousItemKey, NSURLUbiquitousItemIsUploadedKey) };
    // An "autorelease pool" frees the temporary Objective-C objects; a plain
    // background thread has none of its own.
    let named = match krate_core::datadir::synced_service(folder) {
        Some("iCloud Drive") => true,
        // Another service's folder.
        Some(_) => return None,
        // E.g. Documents synced by iCloud, which only macOS knows about.
        None => autoreleasepool(|_| flag(folder, in_icloud)) == Some(true),
    };
    if !named {
        return None;
    }
    let mut waiting = 0;
    let mut folders = vec![folder.to_path_buf()];
    while let Some(dir) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            // Hidden files include `.name.icloud` placeholders, and only
            // uploaded files are ever replaced by one.
            if entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push(entry.path());
            } else if autoreleasepool(|_| flag(&entry.path(), uploaded)) != Some(true) {
                waiting += 1;
            }
        }
    }
    Some(waiting)
}

/// A yes/no attribute of a file, as macOS knows it.
#[cfg(target_os = "macos")]
fn flag(path: &Path, key: &objc2_foundation::NSURLResourceKey) -> Option<bool> {
    use objc2_foundation::{NSNumber, NSString, NSURL};

    let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_str()?));
    let mut value = None;
    // Safe: these keys' values are numbers, which `downcast` checks anyway.
    unsafe { url.getResourceValue_forKey_error(&mut value, key) }.ok()?;
    value?.downcast::<NSNumber>().ok().map(|n| n.boolValue())
}

#[cfg(not(target_os = "macos"))]
pub fn not_uploaded(_folder: &Path) -> Option<usize> {
    None
}
