//! Cloud destinations through the rclone module (a separate program).
//!
//! rclone is only ever run with `--config <OpenCrate's own file>`, never with
//! the user's rclone setup. That file holds the sign-in token, so neither it
//! nor anything rclone prints is logged or put into an error: failures are
//! translated into fixed, plain sentences (see [`explain`]).

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;

use super::store::{CLOUD_FULL, DISK_FULL, Entry, Store, cancelled, check_path};
use crate::{Error, Result};

/// The module's id in the module catalogue.
pub const MODULE_ID: &str = "rclone";

/// How long the user gets to finish signing in in the browser.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// For operations that can't be stopped.
static NEVER: AtomicBool = AtomicBool::new(false);

/// The rclone program: the installed module's (or, in debug builds,
/// `KRATE_RCLONE`). None when it isn't installed.
pub fn binary_in(modules_root: &Path) -> Option<PathBuf> {
    if cfg!(debug_assertions)
        && let Some(path) = std::env::var_os("KRATE_RCLONE")
    {
        let path = PathBuf::from(path);
        return path.is_file().then_some(path);
    }
    let name = if cfg!(windows) {
        "rclone.exe"
    } else {
        "rclone"
    };
    let program = crate::modules::module_dir(modules_root, MODULE_ID)?.join(name);
    program.is_file().then_some(program)
}

/// Is `remote` set up in OpenCrate's rclone config file?
pub fn is_connected(config: &Path, remote: &str) -> bool {
    let Ok(text) = fs::read_to_string(config) else {
        return false;
    };
    match config_value(&text, remote, "type") {
        // A Dropbox entry without a token is a sign-in that never finished.
        Some("dropbox") => config_value(&text, remote, "token").is_some_and(|t| !t.is_empty()),
        Some(_) => true,
        None => false,
    }
}

/// Sign in to Dropbox in the browser and save the result as `remote`.
///
/// Blocks until the browser sign-in is done, `cancel` is set, or five minutes
/// pass. Nothing is written unless the sign-in succeeds.
pub fn connect_dropbox(
    binary: &Path,
    config: &Path,
    remote: &str,
    cancel: &AtomicBool,
) -> Result<()> {
    sign_in(binary, config, remote, &[], cancel, SIGN_IN_TIMEOUT)
}

/// [`connect_dropbox`] with what tests need to change.
fn sign_in(
    binary: &Path,
    config: &Path,
    remote: &str,
    extra_args: &[String],
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<()> {
    check_remote(remote)?;
    let config = std::path::absolute(config)?;
    // `authorize` opens the browser, waits for Dropbox to answer on
    // localhost and prints the token. Unlike `config create`, it writes no
    // file, so a stopped sign-in can't leave half a remote behind.
    let mut command = rclone(binary, &config);
    command.args(["authorize", "dropbox"]).args(extra_args);
    let done = run(command, cancel, Some(timeout))?;
    // rclone can exit with success after a failed sign-in, so the token in
    // its output is what counts.
    let token = token_in(&done.stdout).ok_or_else(|| explain(&done))?;

    let mut text = without_section(&read_config(&config)?, remote);
    text.push_str(&format!("[{remote}]\ntype = dropbox\ntoken = {token}\n"));
    write_config(&config, &text)?;
    log::info!("cloud: signed in to Dropbox");
    Ok(())
}

/// Forget the sign-in.
pub fn disconnect(config: &Path, remote: &str) -> Result<()> {
    check_remote(remote)?;
    let text = read_config(config)?;
    if config_value(&text, remote, "type").is_some() {
        write_config(config, &without_section(&text, remote))?;
        log::info!("cloud: signed out");
    }
    Ok(())
}

/// A destination reached through rclone.
pub struct RcloneStore {
    binary: PathBuf,
    config: PathBuf,
    remote: String,
    /// Empty except in tests (to slow transfers down).
    extra_args: Vec<String>,
}

impl RcloneStore {
    pub fn new(binary: &Path, config: &Path, remote: &str) -> Result<Self> {
        check_remote(remote)?;
        if !binary.is_file() {
            return Err(Error::Invalid("the rclone module isn't installed".into()));
        }
        if !is_connected(config, remote) {
            return Err(Error::Invalid(
                "not signed in to the cloud account: connect it first".into(),
            ));
        }
        Ok(Self {
            binary: binary.to_path_buf(),
            config: std::path::absolute(config)?,
            remote: remote.to_string(),
            extra_args: Vec::new(),
        })
    }

    /// `path` as rclone names it (`dropbox:OpenCrate/…`).
    fn target(&self, path: &str) -> Result<String> {
        check_path(path)?;
        Ok(format!("{}:{path}", self.remote))
    }

    fn command(&self) -> Command {
        let mut command = rclone(&self.binary, &self.config);
        // Give up in a reasonable time when the network is gone (rclone's
        // defaults can take many minutes). `--timeout` is for a silent
        // connection, so a long upload that keeps moving isn't affected.
        command.args([
            "--contimeout=20s",
            "--timeout=60s",
            "--retries=2",
            "--low-level-retries=5",
        ]);
        command.args(&self.extra_args);
        command
    }

    /// `copyto` copies one file to one file. `--ignore-times` makes it copy
    /// even when size and date suggest the files are already the same.
    fn copy(
        &self,
        from: &std::ffi::OsStr,
        to: &std::ffi::OsStr,
        cancel: &AtomicBool,
    ) -> Result<Finished> {
        let mut command = self.command();
        // `--copy-links`: rclone would otherwise silently skip a symlink.
        command
            .args(["copyto", "--ignore-times", "--copy-links"])
            .arg(from)
            .arg(to);
        run(command, cancel, None)
    }
}

/// One item of `rclone lsjson`.
#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Listed {
    path: String,
    /// -1 when the service doesn't know.
    size: i64,
    is_dir: bool,
}

impl Store for RcloneStore {
    fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let mut command = self.command();
        command
            .args(["lsjson", "-R", "--files-only", "--no-modtime"])
            .args(["--no-mimetype"])
            .arg(self.target(dir)?);
        let done = run(command, &NEVER, None)?;
        match done.code {
            Some(0) => {}
            // "Directory not found".
            Some(3) => return Ok(Vec::new()),
            _ => return Err(explain(&done)),
        }
        let listed: Vec<Listed> = serde_json::from_slice(&done.stdout)?;
        let mut out: Vec<Entry> = listed
            .into_iter()
            .filter(|item| {
                // The same files a folder destination ignores, and the
                // temporary file of a stopped copy.
                !item.is_dir
                    && !item.path.split('/').any(|part| part.starts_with('.'))
                    && !item.path.ends_with(".partial")
                    && !item.path.ends_with(".opencrate-part")
            })
            .map(|item| Entry {
                path: format!("{dir}/{}", item.path),
                size: item.size.max(0) as u64,
                online_only: false,
            })
            .collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    fn upload(&self, from: &Path, to: &str, cancel: &AtomicBool) -> Result<()> {
        let target = self.target(to)?;
        if !from.is_file() {
            return Err(Error::NotFound(from.to_path_buf()));
        }
        // An absolute path can't be mistaken for a `remote:path`.
        let source = std::path::absolute(from)?;
        let done = self.copy(source.as_os_str(), target.as_ref(), cancel)?;
        if done.code != Some(0) {
            return Err(explain(&done));
        }
        log::info!("cloud: uploaded {to}");
        Ok(())
    }

    fn free_space(&self) -> Result<Option<u64>> {
        #[derive(Deserialize)]
        struct About {
            free: Option<u64>,
        }
        let mut command = self.command();
        command
            .args(["about", "--json"])
            .arg(format!("{}:", self.remote));
        let done = run(command, &NEVER, None)?;
        // Not every service can tell.
        if done.code != Some(0) {
            return Ok(None);
        }
        Ok(serde_json::from_slice::<About>(&done.stdout)
            .ok()
            .and_then(|about| about.free))
    }

    fn download(&self, from: &str, to: &Path, cancel: &AtomicBool) -> Result<()> {
        let source = self.target(from)?;
        let to = std::path::absolute(to)?;
        let parent = to
            .parent()
            .ok_or_else(|| Error::NotFound(to.to_path_buf()))?;
        fs::create_dir_all(parent)?;
        // rclone writes into a temporary folder next to `to`. The folder (and
        // whatever a stopped download left in it) is deleted when `staging`
        // goes out of scope, however this function ends.
        let staging = tempfile::Builder::new()
            .prefix(".opencrate-part-")
            .tempdir_in(parent)?;
        let part = staging.path().join("file");
        let done = self.copy(source.as_ref(), part.as_os_str(), cancel)?;
        let missing = || Error::NotFound(PathBuf::from(from));
        match done.code {
            // 3 and 4: directory / file not found.
            Some(3 | 4) => return Err(missing()),
            Some(0) if part.is_file() => {}
            Some(0) => return Err(missing()),
            _ => return Err(explain(&done)),
        }
        // Opened for writing because Windows refuses to flush otherwise.
        fs::OpenOptions::new().write(true).open(&part)?.sync_all()?;
        fs::rename(&part, &to)?;
        Ok(())
    }

    fn delete(&self, path: &str) -> Result<()> {
        let mut command = self.command();
        command.arg("deletefile").arg(self.target(path)?);
        let done = run(command, &NEVER, None)?;
        match done.code {
            Some(0) => log::info!("cloud: deleted {path}"),
            // Already gone.
            Some(3 | 4) => return Ok(()),
            _ => return Err(explain(&done)),
        }
        // `rmdir` only removes empty folders, so stop at the first refusal.
        let mut folder = path;
        while let Some((parent, _)) = folder.rsplit_once('/') {
            let mut command = self.command();
            command
                .args(["rmdir", "--retries=1"])
                .arg(self.target(parent)?);
            if run(command, &NEVER, None)?.code != Some(0) {
                break;
            }
            folder = parent;
        }
        Ok(())
    }
}

/// An rclone command that uses `config` and nothing of the user's own setup.
fn rclone(binary: &Path, config: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .arg("--config")
        .arg(config)
        // Never stop to ask for a password: there is nobody to answer.
        .arg("--ask-password=false")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // `RCLONE_*` variables can change flags and even define remotes.
    for (name, _) in std::env::vars_os() {
        if name.to_string_lossy().starts_with("RCLONE_") {
            command.env_remove(name);
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// What an rclone run left behind. `stderr` may hold secrets: it is only
/// searched, never shown.
struct Finished {
    /// None when the program was killed by a signal.
    code: Option<i32>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Read a pipe to its end on another thread: a program stops when a pipe
/// nobody is reading fills up.
fn drain(pipe: Option<impl Read + Send + 'static>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            // A read error just means less output to look at.
            let _ = pipe.read_to_end(&mut bytes);
        }
        bytes
    })
}

/// Run to the end, killing the program if `cancel` is set or `timeout` passes.
fn run(mut command: Command, cancel: &AtomicBool, timeout: Option<Duration>) -> Result<Finished> {
    if cancel.load(Ordering::Relaxed) {
        return Err(cancelled());
    }
    let mut child = command.spawn()?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        let stopped = cancel.load(Ordering::Relaxed);
        if stopped || timeout.is_some_and(|limit| started.elapsed() >= limit) {
            // `kill` fails only if the program already ended; `wait` then
            // collects it so no zombie process is left.
            let _ = child.kill();
            let _ = child.wait();
            return Err(if stopped {
                cancelled()
            } else {
                Error::Invalid("that took too long and was stopped; try again".into())
            });
        }
        thread::sleep(Duration::from_millis(50));
    };
    Ok(Finished {
        code: status.code(),
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

/// A plain-language error for a failed run. The text is chosen from a fixed
/// list; nothing rclone printed is copied into it.
fn explain(done: &Finished) -> Error {
    let output = String::from_utf8_lossy(&done.stderr).to_lowercase();
    // The first match wins. Network comes before sign-in, because a token
    // that can't be refreshed offline mentions both.
    let known: &[(&[&str], &str)] = &[
        (
            &["didn't find section in config"],
            "not signed in to the cloud account: connect it first",
        ),
        (
            &["address already in use", "only one usage of each socket"],
            "another sign-in is still waiting (or another program uses port 53682)",
        ),
        (&["access_denied"], "the sign-in was refused in the browser"),
        (
            &["no space left on device", "not enough space on the disk"],
            DISK_FULL,
        ),
        (
            &["insufficient_space", "quota exceeded", "quotaexceeded"],
            CLOUD_FULL,
        ),
        (
            &["too_many_requests", "too_many_write_operations"],
            "the cloud service is busy; try again in a few minutes",
        ),
        (
            &[
                "no such host",
                "dial tcp",
                "network is unreachable",
                "connection reset",
                "i/o timeout",
                "tls handshake",
                "context deadline exceeded",
            ],
            "can't reach the cloud service: check the internet connection",
        ),
        (
            &[
                "invalid_access_token",
                "expired_access_token",
                "invalid_grant",
                "couldn't fetch token",
                "empty token",
                "missing_scope",
            ],
            "the cloud account no longer accepts the sign-in: disconnect and connect again",
        ),
        (
            &["permission denied", "access is denied"],
            "no permission to read or write a file",
        ),
    ];
    let message = known
        .iter()
        .find(|(needles, _)| needles.iter().any(|n| output.contains(n)))
        .map(|(_, message)| (*message).to_string())
        .unwrap_or_else(|| match done.code {
            Some(code) => format!("the cloud transfer failed (rclone error {code})"),
            None => "the cloud transfer was interrupted".to_string(),
        });
    Error::Invalid(message)
}

/// The token in `rclone authorize`'s output: the line of JSON after
/// `Paste the following into your remote machine --->`.
fn token_in(stdout: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(stdout).ok()?;
    let (_, after) = text.split_once("--->")?;
    let (token, _) = after.split_once("<---")?;
    let token = token.trim();
    let json: serde_json::Value = serde_json::from_str(token).ok()?;
    let usable = json["access_token"].as_str().is_some_and(|t| !t.is_empty());
    (usable && !token.contains('\n')).then(|| token.to_string())
}

/// A name that can't be read as a flag, a path or an on-the-fly remote.
fn check_remote(remote: &str) -> Result<()> {
    let ok = remote
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && remote.starts_with(|c: char| c.is_ascii_alphanumeric());
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "not a usable cloud account name: {remote:?}"
        )))
    }
}

// The config is an INI file: `[remote]` lines, each followed by `key = value`.

fn section_name(line: &str) -> Option<&str> {
    line.trim().strip_prefix('[')?.strip_suffix(']')
}

/// The `'a` says the result borrows from `text` (not from the other
/// arguments), so it stays usable as long as `text` does.
fn config_value<'a>(text: &'a str, remote: &str, key: &str) -> Option<&'a str> {
    text.lines()
        .skip_while(|line| section_name(line) != Some(remote))
        .skip(1)
        .take_while(|line| section_name(line).is_none())
        .filter_map(|line| line.split_once('='))
        .find(|(name, _)| name.trim() == key)
        .map(|(_, value)| value.trim())
}

/// `text` without `remote`'s section.
fn without_section(text: &str, remote: &str) -> String {
    let mut skipping = false;
    let mut out = String::new();
    for line in text.lines() {
        if let Some(name) = section_name(line) {
            skipping = name == remote;
        }
        if !skipping {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The config file's text; empty if there is none yet.
fn read_config(config: &Path) -> Result<String> {
    match fs::read_to_string(config) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.into()),
    }
}

/// Replace the config atomically. A `NamedTempFile` is created readable by
/// the owner only (on Unix), and keeps that when renamed; rclone keeps the
/// mode when it later saves a refreshed token.
fn write_config(config: &Path, text: &str) -> Result<()> {
    let config = std::path::absolute(config)?;
    let dir = config
        .parent()
        .ok_or_else(|| Error::NotFound(config.clone()))?;
    fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(text.as_bytes())?;
    file.as_file().sync_all()?;
    file.persist(&config).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signing_out_removes_only_that_account() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("sub/rclone.conf");
        assert!(!is_connected(&config, "dropbox"));
        disconnect(&config, "dropbox").unwrap();
        assert!(!config.exists());
        write_config(
            &config,
            "[other]\ntype = alias\nremote = /x\n\n[dropbox]\ntype = dropbox\ntoken = {}\n",
        )
        .unwrap();
        assert!(is_connected(&config, "dropbox"));
        assert!(is_connected(&config, "other"));
        disconnect(&config, "dropbox").unwrap();
        assert!(!is_connected(&config, "dropbox"));
        assert!(is_connected(&config, "other"));
        assert!(!fs::read_to_string(&config).unwrap().contains("token"));
        // A sign-in that never got its token doesn't count.
        write_config(&config, "[dropbox]\ntype = dropbox\n").unwrap();
        assert!(!is_connected(&config, "dropbox"));
        for bad in ["", "-x", ":local", "a b", "a]\n[b"] {
            assert!(check_remote(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn errors_never_repeat_what_rclone_printed() {
        let failed = |stderr: &str| {
            explain(&Finished {
                code: Some(1),
                stdout: Vec::new(),
                stderr: stderr.as_bytes().to_vec(),
            })
            .to_string()
        };
        let offline = failed("couldn't fetch token: Post x: dial tcp: lookup y: no such host");
        assert!(offline.contains("internet"), "{offline}");
        assert!(failed("invalid_grant SECRET").contains("connect again"));
        assert_eq!(failed("path/insufficient_space/..."), CLOUD_FULL);
        assert!(!failed("something odd token=SECRET").contains("SECRET"));
    }

    /// A shell script standing in for rclone.
    #[cfg(unix)]
    fn fake_rclone(dir: &Path, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join("rclone");
        fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn a_sign_in_is_saved_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("rclone.conf");
        let binary = fake_rclone(
            dir.path(),
            "echo 'Paste the following into your remote machine --->'\n\
             echo '{\"access_token\":\"FAKE\",\"refresh_token\":\"FAKE\"}'\n\
             echo '<---End paste'",
        );
        let go = AtomicBool::new(false);
        connect_dropbox(&binary, &config, "dropbox", &go).unwrap();
        // Signing in again replaces the entry.
        connect_dropbox(&binary, &config, "dropbox", &go).unwrap();
        assert!(is_connected(&config, "dropbox"));
        let text = fs::read_to_string(&config).unwrap();
        assert_eq!(text.matches("[dropbox]").count(), 1);
        let mode = fs::metadata(&config).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn a_stopped_or_failed_sign_in_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("rclone.conf");
        let go = AtomicBool::new(false);
        // `exec` makes the script become `sleep`, so killing it kills that.
        let slow = fake_rclone(dir.path(), "exec sleep 30");
        let started = Instant::now();
        let late = sign_in(
            &slow,
            &config,
            "dropbox",
            &[],
            &go,
            Duration::from_millis(300),
        );
        assert!(late.unwrap_err().to_string().contains("too long"));
        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(300));
                stop.store(true, Ordering::Relaxed);
            });
            assert!(connect_dropbox(&slow, &config, "dropbox", &stop).is_err());
        });
        assert!(started.elapsed() < Duration::from_secs(10));
        // Success exit, but no token.
        let refused = fake_rclone(dir.path(), "echo 'Auth Error: access_denied' >&2");
        let error = connect_dropbox(&refused, &config, "dropbox", &go).unwrap_err();
        assert!(error.to_string().contains("refused"));
        assert!(!config.exists());
    }

    // The tests below need the real program: run them with
    // KRATE_RCLONE=/path/to/rclone. Nothing leaves this computer.

    fn real_rclone() -> Option<PathBuf> {
        std::env::var_os("KRATE_RCLONE").map(PathBuf::from)
    }

    /// A store whose remote `test` is the folder `<dir>/cloud`.
    fn local_store(binary: &Path, dir: &Path) -> RcloneStore {
        let cloud = dir.join("cloud");
        fs::create_dir(&cloud).unwrap();
        let config = dir.join("rclone.conf");
        write_config(
            &config,
            &format!("[test]\ntype = alias\nremote = {}\n", cloud.display()),
        )
        .unwrap();
        RcloneStore::new(binary, &config, "test").unwrap()
    }

    #[test]
    fn real_rclone_stores_lists_fetches_and_deletes() {
        let Some(binary) = real_rclone() else { return };
        let dir = tempfile::tempdir().unwrap();
        let store = local_store(&binary, dir.path());
        let local = dir.path().join("a b.txt");
        fs::write(&local, b"hello").unwrap();
        let go = AtomicBool::new(false);
        assert!(store.list("OpenCrate").unwrap().is_empty());

        store.upload(&local, "OpenCrate/x/ä b.txt", &go).unwrap();
        // Same size and date as before: still replaced.
        fs::write(&local, b"HELLO").unwrap();
        store.upload(&local, "OpenCrate/x/ä b.txt", &go).unwrap();
        store.upload(&local, "OpenCrate/y/z/c.txt", &go).unwrap();
        fs::write(dir.path().join("cloud/OpenCrate/.hidden"), b"x").unwrap();
        let entry = |path: &str| Entry {
            path: path.into(),
            size: 5,
            online_only: false,
        };
        assert_eq!(
            store.list("OpenCrate").unwrap(),
            [entry("OpenCrate/x/ä b.txt"), entry("OpenCrate/y/z/c.txt")]
        );

        let back = dir.path().join("out/back.txt");
        store.download("OpenCrate/x/ä b.txt", &back, &go).unwrap();
        assert_eq!(fs::read(&back).unwrap(), b"HELLO");
        for missing in ["OpenCrate/none", "none/none", "OpenCrate/x"] {
            let result = store.download(missing, &dir.path().join("out/no"), &go);
            assert!(matches!(result, Err(Error::NotFound(_))), "{missing}");
        }
        // No temporary folders left behind.
        assert_eq!(fs::read_dir(dir.path().join("out")).unwrap().count(), 1);

        assert!(store.free_space().unwrap().is_some_and(|free| free > 0));

        store.delete("OpenCrate/y/z/c.txt").unwrap();
        store.delete("OpenCrate/y/z/c.txt").unwrap();
        store.delete("no/such/file").unwrap();
        assert!(!dir.path().join("cloud/OpenCrate/y").exists());
        assert!(dir.path().join("cloud/OpenCrate/x").exists());
        assert!(store.upload(&dir.path().join("gone"), "a", &go).is_err());
        assert!(store.upload(&local, "../a", &go).is_err());
    }

    #[test]
    fn real_rclone_can_be_stopped() {
        let Some(binary) = real_rclone() else { return };
        let dir = tempfile::tempdir().unwrap();
        let mut store = local_store(&binary, dir.path());
        let big = dir.path().join("big");
        fs::write(&big, vec![7u8; 8 << 20]).unwrap();
        let go = AtomicBool::new(false);
        store.upload(&big, "big", &go).unwrap();
        // Without cloning, so the limit applies to a local copy too.
        store.extra_args = vec!["--bwlimit=200k".into(), "--local-no-clone".into()];
        let out = dir.path().join("out");
        for up in [false, true] {
            let stop = AtomicBool::new(false);
            let started = Instant::now();
            let result = thread::scope(|scope| {
                scope.spawn(|| {
                    thread::sleep(Duration::from_secs(1));
                    stop.store(true, Ordering::Relaxed);
                });
                if up {
                    store.upload(&big, "second", &stop)
                } else {
                    store.download("big", &out.join("big"), &stop)
                }
            });
            assert_eq!(result.unwrap_err().to_string(), "stopped");
            assert!(started.elapsed() < Duration::from_secs(10));
        }
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
        let names: Vec<_> = store_names(&dir.path().join("cloud"));
        assert!(!names.contains(&"second".to_string()), "{names:?}");
    }

    fn store_names(folder: &Path) -> Vec<String> {
        fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    /// The whole sign-in against a stand-in for Dropbox's token address; the
    /// test plays the browser. Checks that rclone still prints what
    /// [`token_in`] expects.
    #[cfg(unix)]
    #[test]
    fn real_rclone_sign_in_output_is_understood() {
        use std::net::{TcpListener, TcpStream};
        let Some(binary) = real_rclone() else { return };
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("rclone.conf");
        let log = dir.path().join("log");

        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let token_url = format!("http://{}/token", server.local_addr().unwrap());
        thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut request = [0u8; 4096];
            let _ = stream.read(&mut request);
            let body = r#"{"access_token":"FAKE","token_type":"bearer","refresh_token":"FAKE","expires_in":14400}"#;
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        });
        // Keeps a copy of what rclone prints, to learn the address to visit.
        let wrapper = fake_rclone(
            dir.path(),
            &format!("exec '{}' \"$@\" 2>'{}'", binary.display(), log.display()),
        );
        let args = [
            "--auth-no-open-browser".to_string(),
            format!("--dropbox-token-url={token_url}"),
        ];
        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..100 {
                    thread::sleep(Duration::from_millis(100));
                    let text = fs::read_to_string(&log).unwrap_or_default();
                    let Some((_, rest)) = text.split_once("/auth?state=") else {
                        continue;
                    };
                    let state = rest.split_whitespace().next().unwrap();
                    // What the browser does when Dropbox sends it back.
                    let mut browser = TcpStream::connect("127.0.0.1:53682").unwrap();
                    write!(
                        browser,
                        "GET /?code=abc&state={state} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
                    )
                    .unwrap();
                    let _ = browser.read_to_end(&mut Vec::new());
                    return;
                }
                stop.store(true, Ordering::Relaxed);
            });
            sign_in(
                &wrapper,
                &config,
                "dropbox",
                &args,
                &stop,
                Duration::from_secs(20),
            )
            .unwrap();
        });
        assert!(is_connected(&config, "dropbox"));
        assert!(RcloneStore::new(&binary, &config, "dropbox").is_ok());
    }
}
