//! Downloadable modules: optional parts too big for every installer
//! (analysis engines, ML models, FFmpeg, ...). A module is a separate
//! program or data, installed into OpenCrate's app data folder on first use and
//! removable in Settings → Modules.
//!
//! Trust: the catalogue (`modules.json` in the public downloads repo) and
//! every module archive are signed with OpenCrate's update key (the same
//! minisign key that signs app updates; its public half is in
//! `tauri.conf.json`). Nothing is installed unless the catalogue's
//! signature, the archive's size and SHA-256 from the catalogue, and the
//! archive's own signature all check out.
//!
//! Layout: `<modules root>/<id>/` holds the unpacked archive plus
//! `module.json` (what's installed). Installing unpacks into a temporary
//! folder first and only then swaps it in, so a failed or interrupted
//! install never leaves a half-installed module.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::util::now_unix;
use crate::{Error, Result};

/// The signed list of modules.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub modules: Vec<ModuleInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleInfo {
    /// Stable id, also the folder name (`a-z`, `0-9`, `-`).
    pub id: String,
    pub name: String,
    pub description: String,
    pub version: String,
    /// The oldest OpenCrate that can use this version.
    #[serde(default)]
    pub min_app_version: Option<String>,
    /// Download per platform (see [`platform`]).
    pub platforms: BTreeMap<String, ModuleFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleFile {
    /// A `.tar.gz` archive.
    pub url: String,
    pub size: u64,
    pub sha256: String,
    /// Base64 minisign signature of the archive (as `tauri signer sign`
    /// writes it).
    pub signature: String,
}

/// What `module.json` in an installed module's folder records.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Installed {
    pub id: String,
    pub name: String,
    pub version: String,
    /// Unix seconds.
    pub installed_at: i64,
    pub size: u64,
}

const MODULE_JSON: &str = "module.json";

/// This computer's platform key in the catalogue, as in `latest.json`:
/// `darwin-aarch64`, `darwin-x86_64`, `windows-x86_64`, …
pub fn platform() -> String {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    };
    format!("{os}-{}", std::env::consts::ARCH)
}

fn module_error(msg: impl Into<String>) -> Error {
    Error::Module(msg.into())
}

/// Check a base64 minisign `signature` of `data` against OpenCrate's base64
/// public key (both as Tauri's signer writes them: base64 of the minisign
/// text files).
pub fn verify_signature(data: &[u8], signature: &str, public_key: &str) -> Result<()> {
    use base64::Engine;
    let text = |b64: &str, what: &str| -> Result<String> {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64.trim())
            .map_err(|_| module_error(format!("{what} isn't valid base64")))?;
        String::from_utf8(bytes).map_err(|_| module_error(format!("{what} isn't text")))
    };
    let key = minisign_verify::PublicKey::decode(&text(public_key, "the public key")?)
        .map_err(|e| module_error(format!("bad public key: {e}")))?;
    let sig = minisign_verify::Signature::decode(&text(signature, "the signature")?)
        .map_err(|e| module_error(format!("bad signature: {e}")))?;
    key.verify(data, &sig, false)
        .map_err(|_| module_error("the signature doesn't match; not trusting this download"))
}

/// Parse the catalogue after checking its signature.
pub fn parse_catalog(bytes: &[u8], signature: &str, public_key: &str) -> Result<Catalog> {
    verify_signature(bytes, signature, public_key)?;
    let catalog: Catalog = serde_json::from_slice(bytes)?;
    for m in &catalog.modules {
        valid_id(&m.id)?;
    }
    Ok(catalog)
}

fn valid_id(id: &str) -> Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err(module_error(format!("not a module id: {id:?}")))
    }
}

/// `version` ≥ `min` (dotted numbers; a suffix like `-alpha` is ignored).
pub fn version_at_least(version: &str, min: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.split(['-', '+'])
            .next()
            .unwrap_or("")
            .split('.')
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    };
    let (mut a, mut b) = (parts(version), parts(min));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a >= b
}

/// Installed modules (folders with a readable `module.json`).
pub fn installed(root: &Path) -> Result<Vec<Installed>> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(root) else {
        return Ok(out);
    };
    for entry in entries {
        let dir = entry?.path();
        let Some(name) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || valid_id(name).is_err() {
            continue; // temporary folders
        }
        if let Ok(bytes) = fs::read(dir.join(MODULE_JSON))
            && let Ok(m) = serde_json::from_slice::<Installed>(&bytes)
        {
            out.push(m);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// An installed module's folder, if it's installed.
pub fn module_dir(root: &Path, id: &str) -> Option<PathBuf> {
    valid_id(id).ok()?;
    let dir = root.join(id);
    dir.join(MODULE_JSON).is_file().then_some(dir)
}

/// Unpack a `.tar.gz` into `dest` (which must be empty or missing).
/// Only plain files and folders inside `dest` are accepted: absolute
/// paths, `..`, links and devices are refused.
pub fn extract(archive: &[u8], dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in tar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let safe = path
            .components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
        if !safe || path.as_os_str().is_empty() {
            return Err(module_error(format!(
                "the archive contains an unsafe path: {}",
                path.display()
            )));
        }
        let target = dest.join(&path);
        match entry.header().entry_type() {
            tar::EntryType::Directory => fs::create_dir_all(&target)?,
            tar::EntryType::Regular | tar::EntryType::Continuous => {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut out = fs::File::create(&target)?;
                std::io::copy(&mut entry, &mut out)?;
                #[cfg(unix)]
                if let Ok(mode) = entry.header().mode() {
                    use std::os::unix::fs::PermissionsExt;
                    // Keep "executable", never set-uid or world-writable.
                    fs::set_permissions(&target, fs::Permissions::from_mode(mode & 0o755))?;
                }
            }
            other => {
                return Err(module_error(format!(
                    "the archive contains an unsupported entry ({other:?}): {}",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

/// Install `info` from its downloaded `archive` into `root/<id>`: checks
/// size, SHA-256 and signature first, unpacks into a temporary folder,
/// then replaces any older version.
pub fn install(
    root: &Path,
    info: &ModuleInfo,
    archive: &[u8],
    public_key: &str,
) -> Result<Installed> {
    valid_id(&info.id)?;
    let file = info
        .platforms
        .get(&platform())
        .ok_or_else(|| module_error(format!("{} isn't available for this computer", info.name)))?;
    if archive.len() as u64 != file.size {
        return Err(module_error(format!(
            "the download is {} bytes, expected {}",
            archive.len(),
            file.size
        )));
    }
    let sum: String = Sha256::digest(archive)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !sum.eq_ignore_ascii_case(&file.sha256) {
        return Err(module_error("the download's checksum doesn't match"));
    }
    verify_signature(archive, &file.signature, public_key)?;

    fs::create_dir_all(root)?;
    let staging = root.join(format!(".installing-{}", info.id));
    let _ = fs::remove_dir_all(&staging);
    let result = (|| {
        extract(archive, &staging)?;
        let record = Installed {
            id: info.id.clone(),
            name: info.name.clone(),
            version: info.version.clone(),
            installed_at: now_unix(),
            size: file.size,
        };
        crate::backup::write_atomically(
            &staging.join(MODULE_JSON),
            &serde_json::to_vec_pretty(&record)?,
        )?;
        Ok(record)
    })();
    let record = match result {
        Ok(r) => r,
        Err(e) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(e);
        }
    };
    let dest = root.join(&info.id);
    let old = root.join(format!(".old-{}", info.id));
    let _ = fs::remove_dir_all(&old);
    if dest.exists() {
        fs::rename(&dest, &old)?;
    }
    if let Err(e) = fs::rename(&staging, &dest) {
        // Put the previous version back.
        if old.exists() {
            let _ = fs::rename(&old, &dest);
        }
        let _ = fs::remove_dir_all(&staging);
        return Err(e.into());
    }
    let _ = fs::remove_dir_all(&old);
    log::info!("installed module {} {}", record.id, record.version);
    Ok(record)
}

/// Remove an installed module (its whole folder).
pub fn remove(root: &Path, id: &str) -> Result<()> {
    valid_id(id)?;
    let dir = root.join(id);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
        log::info!("removed module {id}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A throwaway key pair made for these tests with `tauri signer
    /// generate` (not OpenCrate's real key), and a test archive signed with it
    /// (`tests/fixtures/module-test.tar.gz`: `hello.txt` and `bin/tool`).
    const TEST_PUBLIC_KEY: &str = include_str!("../tests/fixtures/module-test.pub");
    const TEST_SIGNATURE: &str = include_str!("../tests/fixtures/module-test.tar.gz.sig");
    const TEST_ARCHIVE: &[u8] = include_bytes!("../tests/fixtures/module-test.tar.gz");

    fn info() -> ModuleInfo {
        let sum: String = Sha256::digest(TEST_ARCHIVE)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        ModuleInfo {
            id: "test-module".into(),
            name: "Test module".into(),
            description: String::new(),
            version: "1.0.0".into(),
            min_app_version: None,
            platforms: [(
                platform(),
                ModuleFile {
                    url: "https://example.invalid/m.tar.gz".into(),
                    size: TEST_ARCHIVE.len() as u64,
                    sha256: sum,
                    signature: TEST_SIGNATURE.into(),
                },
            )]
            .into(),
        }
    }

    #[test]
    fn signatures_are_checked() {
        verify_signature(TEST_ARCHIVE, TEST_SIGNATURE, TEST_PUBLIC_KEY).unwrap();
        let mut changed = TEST_ARCHIVE.to_vec();
        changed[20] ^= 1;
        assert!(verify_signature(&changed, TEST_SIGNATURE, TEST_PUBLIC_KEY).is_err());
        assert!(verify_signature(TEST_ARCHIVE, "bm9wZQ==", TEST_PUBLIC_KEY).is_err());
    }

    #[test]
    fn installs_replaces_and_removes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("modules");
        let rec = install(&root, &info(), TEST_ARCHIVE, TEST_PUBLIC_KEY).unwrap();
        assert_eq!(rec.version, "1.0.0");
        let dir = module_dir(&root, "test-module").unwrap();
        assert_eq!(
            fs::read_to_string(dir.join("hello.txt")).unwrap().trim(),
            "hello from a module"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join("bin/tool"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o111, 0o111, "stays executable");
        }
        // A newer version replaces it.
        let mut newer = info();
        newer.version = "1.1.0".into();
        install(&root, &newer, TEST_ARCHIVE, TEST_PUBLIC_KEY).unwrap();
        let all = installed(&root).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].version, "1.1.0");
        remove(&root, "test-module").unwrap();
        assert!(installed(&root).unwrap().is_empty());
        assert!(module_dir(&root, "test-module").is_none());
    }

    #[test]
    fn refuses_tampered_downloads_and_keeps_the_old_version() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("modules");
        install(&root, &info(), TEST_ARCHIVE, TEST_PUBLIC_KEY).unwrap();
        let mut bad = info();
        bad.version = "2.0.0".into();
        // Wrong checksum.
        bad.platforms
            .values_mut()
            .for_each(|f| f.sha256 = "00".repeat(32));
        assert!(install(&root, &bad, TEST_ARCHIVE, TEST_PUBLIC_KEY).is_err());
        // Wrong size.
        let mut short = info();
        short.platforms.values_mut().for_each(|f| f.size -= 1);
        assert!(install(&root, &short, TEST_ARCHIVE, TEST_PUBLIC_KEY).is_err());
        assert_eq!(installed(&root).unwrap()[0].version, "1.0.0");
        assert!(!root.join(".installing-test-module").exists());
    }

    #[test]
    fn unsafe_archives_are_refused() {
        let mut raw = Vec::new();
        {
            let gz = flate2::write::GzEncoder::new(&mut raw, flate2::Compression::fast());
            let mut b = tar::Builder::new(gz);
            let mut h = tar::Header::new_gnu();
            let data = b"x";
            h.set_size(1);
            h.set_mode(0o644);
            h.set_entry_type(tar::EntryType::Regular);
            // `set_path` refuses `..`; write the name bytes directly.
            h.as_old_mut().name[..9].copy_from_slice(b"../escape");
            h.set_cksum();
            b.append(&h, &data[..]).unwrap();
            b.into_inner().unwrap().finish().unwrap();
        }
        let tmp = tempfile::tempdir().unwrap();
        assert!(extract(&raw, &tmp.path().join("out")).is_err());
        assert!(!tmp.path().join("escape").exists());
    }

    /// OpenCrate's real update key (what the app checks modules with) loads.
    #[test]
    fn krate_public_key_loads() {
        use base64::Engine;
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../../../src-tauri/tauri.conf.json")).unwrap();
        let key = conf["plugins"]["updater"]["pubkey"].as_str().unwrap();
        let text = base64::engine::general_purpose::STANDARD
            .decode(key)
            .unwrap();
        minisign_verify::PublicKey::decode(std::str::from_utf8(&text).unwrap()).unwrap();
    }

    #[test]
    fn versions_and_ids() {
        assert!(version_at_least("0.1.6", "0.1.6"));
        assert!(version_at_least("0.2.0-alpha", "0.1.10"));
        assert!(!version_at_least("0.1.9", "0.1.10"));
        assert!(valid_id("essentia-2").is_ok());
        assert!(valid_id("../x").is_err());
        assert!(valid_id("").is_err());
    }
}
