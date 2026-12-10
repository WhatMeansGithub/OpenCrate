//! The services OpenCrate reaches through rclone, and connecting them.
//!
//! Connecting is two steps. [`sign_in_browser`] or [`sign_in_server`] signs
//! in and *tries the account out* against a temporary config file; only the
//! returned [`Prepared`] can then be saved, so an account that doesn't work is
//! never shown as connected.
//!
//! Secrets are never given to rclone as command-line arguments (other
//! programs on the computer can read those): passwords go to `rclone obscure`
//! on standard input, Google's client secret through the environment, and
//! everything else straight into the config file.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::ROOT;
use super::rclone::{
    ROOT_KEY, RcloneStore, check_remote, config_value, explain, rclone, read_config, run, token_in,
    without_section, write_config,
};
use super::store::{Store, cancelled};
use crate::{Error, Result};

/// How long the user gets to finish signing in in the browser.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// How long trying the account out may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(2 * 60);

/// The only part of Google Drive OpenCrate asks for: the files it made.
const DRIVE_SCOPE: &str = "drive.file";

/// A place backups can be sent to without its own app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Dropbox,
    Onedrive,
    Gdrive,
    Pcloud,
    Box,
    Webdav,
    Sftp,
    S3,
}

impl Service {
    pub const ALL: [Service; 8] = [
        Service::Dropbox,
        Service::Onedrive,
        Service::Gdrive,
        Service::Pcloud,
        Service::Box,
        Service::Webdav,
        Service::Sftp,
        Service::S3,
    ];

    /// The remote's name in OpenCrate's rclone config (and in the setting
    /// that says where the backups go).
    pub fn remote(self) -> &'static str {
        match self {
            Service::Dropbox => "dropbox",
            Service::Onedrive => "onedrive",
            Service::Gdrive => "gdrive",
            Service::Pcloud => "pcloud",
            Service::Box => "box",
            Service::Webdav => "webdav",
            Service::Sftp => "sftp",
            Service::S3 => "s3",
        }
    }

    pub fn from_remote(remote: &str) -> Option<Service> {
        Service::ALL.into_iter().find(|s| s.remote() == remote)
    }

    pub fn name(self) -> &'static str {
        match self {
            Service::Dropbox => "Dropbox",
            Service::Onedrive => "OneDrive",
            Service::Gdrive => "Google Drive",
            Service::Pcloud => "pCloud",
            Service::Box => "Box",
            Service::Webdav => "WebDAV server",
            Service::Sftp => "SFTP server",
            Service::S3 => "S3 storage",
        }
    }

    /// The name in a sentence: "Uploaded to …".
    pub fn place(self) -> &'static str {
        match self {
            Service::Webdav => "your WebDAV server",
            Service::Sftp => "your SFTP server",
            Service::S3 => "your S3 storage",
            other => other.name(),
        }
    }

    /// Signed in to in the browser (the others take a form).
    pub fn in_browser(self) -> bool {
        !matches!(self, Service::Webdav | Service::Sftp | Service::S3)
    }

    /// rclone's name for the kind of storage.
    fn backend(self) -> &'static str {
        match self {
            Service::Gdrive => "drive",
            other => other.remote(),
        }
    }
}

/// The Google OAuth client OpenCrate signs in to Drive with. (rclone's own is
/// shared by all its users and not meant for other programs.) No `Debug`, so
/// the secret can't be printed by accident.
#[derive(Clone)]
pub struct OAuthClient {
    id: String,
    secret: String,
}

/// The client built into this copy of OpenCrate, else the one in the data
/// folder's `google-client.json`. `None`: Google Drive isn't set up.
pub fn google_client(data_dir: &Path) -> Result<Option<OAuthClient>> {
    // `option_env!` reads the variable while compiling, not while running.
    if let (Some(id), Some(secret)) = (
        option_env!("OPENCRATE_GOOGLE_CLIENT_ID"),
        option_env!("OPENCRATE_GOOGLE_CLIENT_SECRET"),
    ) && !id.is_empty()
        && !secret.is_empty()
    {
        return Ok(Some(OAuthClient {
            id: id.to_string(),
            secret: secret.to_string(),
        }));
    }
    match std::fs::read(data_dir.join("google-client.json")) {
        Ok(bytes) => parse_google_client(&bytes).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// The file Google Cloud Console downloads for a "Desktop app" client.
fn parse_google_client(bytes: &[u8]) -> Result<OAuthClient> {
    #[derive(Deserialize)]
    struct File {
        installed: Installed,
    }
    #[derive(Deserialize)]
    struct Installed {
        client_id: String,
        client_secret: String,
    }
    serde_json::from_slice::<File>(bytes)
        .ok()
        .map(|f| f.installed)
        .filter(|c| !c.client_id.is_empty() && !c.client_secret.is_empty())
        .map(|c| OAuthClient {
            id: c.client_id,
            secret: c.client_secret,
        })
        .ok_or_else(|| {
            Error::Invalid(
                "google-client.json isn't a Google \"Desktop app\" client file".to_string(),
            )
        })
}

/// A OneDrive drive, which rclone has to be told about.
#[derive(Debug, PartialEq, Eq)]
pub struct Drive {
    pub id: String,
    /// "personal", "business" or "documentLibrary".
    pub kind: String,
}

impl Drive {
    /// Microsoft Graph's answer to `GET /me/drive` (the user's default one).
    pub fn from_graph(json: &[u8]) -> Result<Drive> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Answer {
            id: String,
            drive_type: String,
        }
        serde_json::from_slice::<Answer>(json)
            .ok()
            .filter(|a| !a.id.is_empty() && !a.drive_type.is_empty())
            .map(|a| Drive {
                id: a.id,
                kind: a.drive_type,
            })
            .ok_or_else(|| Error::Invalid("OneDrive didn't say which drive to use".into()))
    }
}

/// What a browser sign-in needs besides the browser.
pub struct Browser<'a> {
    /// For Google Drive.
    pub google: Option<&'a OAuthClient>,
    /// For OneDrive: asks Microsoft for the default drive, given the access
    /// token. (The app does the web request; this crate has no HTTP client.)
    pub find_drive: &'a dyn Fn(&str) -> Result<Drive>,
}

/// What the user typed for a server of their own. No `Debug`: it holds
/// passwords.
#[derive(Deserialize)]
#[serde(tag = "service", rename_all = "lowercase")]
pub enum Login {
    Webdav {
        url: String,
        user: String,
        password: String,
        /// The user accepted that `http://` sends the password readably.
        allow_plain: bool,
    },
    Sftp {
        host: String,
        port: u16,
        user: String,
        password: String,
        /// A private key file instead of the password.
        key_file: String,
        key_passphrase: String,
        /// Where on the server ("" = the account's home folder).
        folder: String,
    },
    S3 {
        /// "" = Amazon.
        endpoint: String,
        region: String,
        bucket: String,
        access_key: String,
        secret_key: String,
        allow_plain: bool,
    },
}

/// One line of a remote's section.
#[derive(PartialEq, Eq)]
struct Setting {
    key: &'static str,
    value: String,
    /// rclone wants it obscured.
    password: bool,
}

fn plain(key: &'static str, value: impl Into<String>) -> Setting {
    Setting {
        key,
        value: value.into(),
        password: false,
    }
}

fn password(key: &'static str, value: &str) -> Setting {
    Setting {
        key,
        value: value.to_string(),
        password: true,
    }
}

fn invalid<T>(message: &str) -> Result<T> {
    Err(Error::Invalid(message.to_string()))
}

fn required<'a>(value: &'a str, what: &str) -> Result<&'a str> {
    match value.trim() {
        "" => invalid(&format!("fill in the {what}")),
        value => Ok(value),
    }
}

/// `address` as a web address; `https://` is assumed when none is given, and
/// `http://` only passes when the user asked for it.
fn web_address(address: &str, allow_plain: bool) -> Result<String> {
    let address = address.trim();
    let (scheme, rest) = match address.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => ("https".to_string(), address),
    };
    match scheme.as_str() {
        "https" => {}
        "http" if allow_plain => {}
        "http" => {
            return invalid(
                "that address isn't encrypted: use https://, or tick the box to allow http",
            );
        }
        _ => return invalid("the address must start with https://"),
    }
    let host = rest.split('/').next().unwrap_or_default();
    if host.is_empty() || rest.contains(char::is_whitespace) {
        return invalid("that isn't a usable address");
    }
    // `user:password@host` would put the password where it can be seen.
    if host.contains('@') {
        return invalid("leave the user name and password out of the address");
    }
    Ok(format!("{scheme}://{rest}"))
}

/// The config lines for what the user typed.
fn settings(login: &Login) -> Result<(Service, Vec<Setting>)> {
    Ok(match login {
        Login::Webdav {
            url,
            user,
            password: secret,
            allow_plain,
        } => {
            let url = web_address(required(url, "address")?, *allow_plain)?;
            // Nextcloud and ownCloud-style addresses upload big files in parts.
            let vendor = if url.contains("/remote.php/dav/files/") {
                "nextcloud"
            } else {
                "other"
            };
            let mut out = vec![plain("url", url), plain("vendor", vendor)];
            if !user.trim().is_empty() {
                out.push(plain("user", user.trim()));
            }
            if !secret.is_empty() {
                out.push(password("pass", secret));
            }
            (Service::Webdav, out)
        }
        Login::Sftp {
            host,
            port,
            user,
            password: secret,
            key_file,
            key_passphrase,
            folder,
        } => {
            let host = required(host, "server")?;
            if host.contains(|c: char| c.is_whitespace() || c == '/' || c == '@') {
                return invalid("the server is a name or an address, such as nas.local");
            }
            if *port == 0 {
                return invalid("the port can't be 0");
            }
            let mut out = vec![
                plain("host", host),
                plain("port", port.to_string()),
                plain("user", required(user, "user name")?),
            ];
            let key_file = key_file.trim();
            if !key_file.is_empty() {
                if !Path::new(key_file).is_file() {
                    return invalid("the key file isn't there");
                }
                out.push(plain("key_file", key_file));
                if !key_passphrase.is_empty() {
                    out.push(password("key_file_pass", key_passphrase));
                }
            } else if secret.is_empty() {
                return invalid("give a password or a key file");
            } else {
                out.push(password("pass", secret));
            }
            let folder = folder.trim();
            if folder.split('/').any(|part| part == "..") {
                return invalid("the folder can't contain \"..\"");
            }
            out.push(plain(ROOT_KEY, folder));
            (Service::Sftp, out)
        }
        Login::S3 {
            endpoint,
            region,
            bucket,
            access_key,
            secret_key,
            allow_plain,
        } => {
            let bucket = required(bucket, "bucket")?;
            if bucket.contains(|c: char| c.is_whitespace() || c == '/' || c == ':') {
                return invalid("the bucket is only its name, such as my-backups");
            }
            let endpoint = match endpoint.trim() {
                "" => String::new(),
                address => web_address(address, *allow_plain)?,
            };
            let amazon =
                endpoint.is_empty() || endpoint.trim_end_matches('/').ends_with(".amazonaws.com");
            let mut out = vec![
                plain("provider", if amazon { "AWS" } else { "Other" }),
                plain("access_key_id", required(access_key, "access key")?),
                plain("secret_access_key", required(secret_key, "secret key")?),
                // Never create a bucket (a typo would make a new one).
                plain("no_check_bucket", "true"),
                plain(ROOT_KEY, bucket),
            ];
            if !endpoint.is_empty() {
                out.push(plain("endpoint", endpoint));
            }
            if !region.trim().is_empty() {
                out.push(plain("region", region.trim()));
            }
            (Service::S3, out)
        }
    })
}

/// A remote's section of the config file.
fn section(service: Service, settings: &[Setting]) -> Result<String> {
    let mut text = format!("[{}]\ntype = {}\n", service.remote(), service.backend());
    for Setting { key, value, .. } in settings {
        // A line break would start a new line (or account) in the file.
        if value.chars().any(char::is_control) {
            return invalid("one of the fields contains a line break or other control character");
        }
        text.push_str(&format!("{key} = {value}\n"));
    }
    Ok(text)
}

/// Obscure a password the way rclone's config wants it. It goes in on
/// standard input, so it never shows up in the list of running programs.
/// (Obscured is not encrypted: it only stops reading over a shoulder.)
fn obscure(binary: &Path, config: &Path, secret: &str) -> Result<String> {
    let mut command = rclone(binary, config);
    command.args(["obscure", "-"]).stdin(Stdio::piped());
    let mut child = command.spawn()?;
    // `take` gives the pipe away, so it closes at the end of this statement.
    if let Some(mut input) = child.stdin.take() {
        input.write_all(secret.as_bytes())?;
        input.write_all(b"\n")?;
    }
    let done = child.wait_with_output()?;
    let obscured = String::from_utf8_lossy(&done.stdout).trim().to_string();
    if !done.status.success() || obscured.is_empty() {
        return invalid("rclone couldn't prepare the password");
    }
    Ok(obscured)
}

/// A signed-in account that has been tried out, ready to be saved.
pub struct Prepared {
    service: Service,
    section: String,
    /// SFTP: the fingerprint of the server key that is now pinned.
    pub fingerprint: Option<String>,
}

/// What tells one account or server from another (no secrets).
fn place_of(config_text: &str, remote: &str) -> Vec<String> {
    [
        "type",
        "url",
        "host",
        "port",
        "user",
        "endpoint",
        "access_key_id",
        "drive_id",
        ROOT_KEY,
    ]
    .iter()
    .map(|key| {
        config_value(config_text, remote, key)
            .unwrap_or_default()
            .to_string()
    })
    .collect()
}

impl Prepared {
    pub fn service(&self) -> Service {
        self.service
    }

    /// Save the account in `config`. Returns true if it isn't the account or
    /// server that was saved there before (so nothing is known to be on it).
    pub fn commit(self, config: &Path) -> Result<bool> {
        let remote = self.service.remote();
        let before = read_config(config)?;
        let moved = place_of(&before, remote) != place_of(&self.section, remote);
        let mut text = without_section(&before, remote);
        text.push_str(&self.section);
        write_config(config, &text)?;
        log::info!("cloud: connected {}", self.service.name());
        Ok(moved)
    }
}

/// A config file of its own for trying an account out, next to the real one.
/// The folder, and the secrets in it, are deleted when this is dropped.
struct Trial {
    dir: tempfile::TempDir,
}

impl Trial {
    fn new(config: &Path) -> Result<Self> {
        let config = std::path::absolute(config)?;
        let parent = config
            .parent()
            .ok_or_else(|| Error::NotFound(config.clone()))?;
        std::fs::create_dir_all(parent)?;
        let dir = tempfile::Builder::new()
            .prefix(".opencrate-signin-")
            .tempdir_in(parent)?;
        Ok(Self { dir })
    }

    fn config(&self) -> PathBuf {
        self.dir.path().join("rclone.conf")
    }

    fn store(&self, binary: &Path, service: Service, text: &str) -> Result<RcloneStore> {
        write_config(&self.config(), text)?;
        RcloneStore::unchecked(binary, &self.config(), service.remote())
    }
}

/// Can the account be listed? `flags` are for this one command.
fn check_list(store: &RcloneStore, flags: &[&str], cancel: &AtomicBool) -> Result<()> {
    let mut command = store.command();
    command
        .args(["lsjson", "--max-depth", "1", "--no-modtime"])
        // One try: a wrong password shouldn't be sent again and again.
        .args(["--retries=1", "--low-level-retries=1"])
        .args(flags)
        .arg(store.base());
    let done = run(command, cancel, Some(CHECK_TIMEOUT))?;
    match done.code {
        // 3: the folder isn't there yet.
        Some(0 | 3) => Ok(()),
        _ => Err(explain(&done)),
    }
}

/// Can a file be written and removed again? Backups need both.
fn check_write(store: &RcloneStore, trial: &Trial, cancel: &AtomicBool) -> Result<()> {
    let local = trial.dir.path().join("check");
    std::fs::write(&local, b"OpenCrate checks that it can write here.\n")?;
    let remote = format!(
        "{ROOT}/connection-check-{}.txt",
        uuid::Uuid::new_v4().simple()
    );
    store.upload(&local, &remote, cancel)?;
    store.delete(&remote)
}

/// Sign in to a server with what the user typed. Nothing is saved: see
/// [`Prepared::commit`].
pub fn sign_in_server(
    binary: &Path,
    config: &Path,
    login: &Login,
    cancel: &AtomicBool,
) -> Result<Prepared> {
    if !binary.is_file() {
        return invalid("the rclone module isn't installed");
    }
    let (service, mut settings) = settings(login)?;
    let trial = Trial::new(config)?;
    for setting in settings.iter_mut().filter(|s| s.password) {
        setting.value = obscure(binary, &trial.config(), &setting.value)?;
    }
    let mut text = section(service, &settings)?;

    // SFTP: the server's key is saved on the first connection and checked on
    // every one after it. Connecting again to the same server keeps the key
    // that is saved, so a server that changed it is refused here too.
    let mut pin: &[&str] = &[];
    if service == Service::Sftp {
        let remote = service.remote();
        let before = read_config(config)?;
        let same_server = ["host", "port"]
            .iter()
            .all(|key| config_value(&before, remote, key) == config_value(&text, remote, key));
        match config_value(&before, remote, "host_keys").filter(|_| same_server) {
            Some(keys) => text.push_str(&format!("host_keys = {keys}\n")),
            None => pin = &["--sftp-pin-host-key"],
        }
    }

    let store = trial.store(binary, service, &text)?;
    check_list(&store, pin, cancel)?;
    let mut fingerprint = None;
    if service == Service::Sftp {
        // rclone wrote what it learned about the server into the trial file.
        let learned = read_config(&trial.config())?;
        let keys = config_value(&learned, service.remote(), "host_keys").filter(|k| !k.is_empty());
        // An older rclone ignores the flag; don't connect unprotected.
        let Some(keys) = keys else {
            return invalid("this rclone module can't check the server's key: update it");
        };
        fingerprint = fingerprint_of(keys);
        text = learned;
    }
    check_write(&store, &trial, cancel)?;
    Ok(Prepared {
        service,
        section: text,
        fingerprint,
    })
}

/// The `SHA256:…` form of the first saved key ("type base64, …"), as `ssh`
/// shows it, so the user can compare it with the server's.
fn fingerprint_of(host_keys: &str) -> Option<String> {
    let blob = host_keys.split(',').next()?.split_whitespace().nth(1)?;
    let key = base64::engine::general_purpose::STANDARD
        .decode(blob)
        .ok()?;
    Some(format!(
        "SHA256:{}",
        STANDARD_NO_PAD.encode(Sha256::digest(&key))
    ))
}

/// Sign in to `service` in the browser and get the token. `authorize` opens
/// the browser, waits for the answer on localhost and prints the token.
/// Unlike `config create` it writes no file.
fn authorize(
    binary: &Path,
    config: &Path,
    service: Service,
    google: Option<&OAuthClient>,
    extra_args: &[String],
    cancel: &AtomicBool,
    timeout: Duration,
) -> Result<String> {
    let mut command = rclone(binary, config);
    command
        .args(["authorize", service.backend()])
        .args(extra_args);
    if let Some(client) = google.filter(|_| service == Service::Gdrive) {
        command
            .env("RCLONE_DRIVE_CLIENT_ID", &client.id)
            .env("RCLONE_DRIVE_CLIENT_SECRET", &client.secret)
            .env("RCLONE_DRIVE_SCOPE", DRIVE_SCOPE);
    }
    let done = run(command, cancel, Some(timeout))?;
    // rclone can exit with success after a failed sign-in, so the token in
    // its output is what counts.
    token_in(&done.stdout).ok_or_else(|| explain(&done))
}

/// Sign in to `service` in the browser and try the account out. Blocks until
/// the sign-in is done, `cancel` is set, or five minutes pass. Nothing is
/// saved: see [`Prepared::commit`].
pub fn sign_in_browser(
    binary: &Path,
    config: &Path,
    service: Service,
    browser: &Browser,
    cancel: &AtomicBool,
) -> Result<Prepared> {
    check_remote(service.remote())?;
    if !service.in_browser() {
        return invalid("that service is connected with a form, not in the browser");
    }
    if !binary.is_file() {
        return invalid("the rclone module isn't installed");
    }
    if service == Service::Gdrive && browser.google.is_none() {
        return invalid("Google Drive isn't set up in this copy of OpenCrate");
    }
    let trial = Trial::new(config)?;
    let token = authorize(
        binary,
        &trial.config(),
        service,
        browser.google,
        &[],
        cancel,
        SIGN_IN_TIMEOUT,
    )?;

    let mut settings = vec![plain("token", token.as_str())];
    match service {
        Service::Gdrive => {
            // Needed again whenever the token is renewed.
            if let Some(client) = browser.google {
                settings.push(plain("client_id", client.id.as_str()));
                settings.push(plain("client_secret", client.secret.as_str()));
            }
            settings.push(plain("scope", DRIVE_SCOPE));
        }
        Service::Onedrive => {
            let json: serde_json::Value = serde_json::from_str(&token)?;
            let access = json["access_token"].as_str().unwrap_or_default();
            let drive = (browser.find_drive)(access)?;
            settings.push(plain("drive_id", drive.id));
            settings.push(plain("drive_type", drive.kind));
        }
        _ => {}
    }

    // pCloud has a US and an EU side, and `authorize` doesn't say which one
    // the account is on: only that one accepts the token.
    let hosts: &[&str] = if service == Service::Pcloud {
        &["api.pcloud.com", "eapi.pcloud.com"]
    } else {
        &[""]
    };
    let mut failed = cancelled();
    for host in hosts {
        let mut lines = section(service, &settings)?;
        if !host.is_empty() {
            lines.push_str(&format!("hostname = {host}\n"));
        }
        let store = trial.store(binary, service, &lines)?;
        match check_list(&store, &[], cancel) {
            Ok(()) => {
                // The token may have been renewed while checking.
                return Ok(Prepared {
                    service,
                    section: read_config(&trial.config())?,
                    fingerprint: None,
                });
            }
            Err(e) => failed = e,
        }
    }
    Err(failed)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io::Read;
    use std::net::{TcpListener, TcpStream};
    use std::process::{Child, Command};
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;
    use std::thread;
    use std::time::Instant;

    use super::super::rclone::is_connected;
    use super::super::store::Entry;
    use super::*;

    fn webdav(url: &str, allow_plain: bool) -> Login {
        Login::Webdav {
            url: url.into(),
            user: " dj ".into(),
            password: "p w".into(),
            allow_plain,
        }
    }

    fn lines(login: &Login) -> Result<(Service, String)> {
        let (service, settings) = settings(login)?;
        Ok((service, section(service, &settings)?))
    }

    fn refused(login: Login) -> String {
        lines(&login).unwrap_err().to_string()
    }

    #[test]
    fn webdav_wants_https_unless_told_otherwise() {
        let (service, text) = lines(&webdav("nas.local/dav", false)).unwrap();
        assert_eq!(service, Service::Webdav);
        assert_eq!(
            text,
            "[webdav]\ntype = webdav\nurl = https://nas.local/dav\nvendor = other\nuser = dj\npass = p w\n"
        );
        assert!(refused(webdav("http://nas.local", false)).contains("encrypted"));
        assert!(lines(&webdav("http://nas.local", true)).is_ok());
        assert!(refused(webdav("ftp://nas.local", true)).contains("https"));
        assert!(refused(webdav("https://me:pw@nas.local", false)).contains("leave the user"));
        assert!(refused(webdav("", false)).contains("address"));
        let (_, cloud) = lines(&webdav("https://x.y/remote.php/dav/files/dj/", false)).unwrap();
        assert!(cloud.contains("vendor = nextcloud"));
    }

    #[test]
    fn sftp_and_s3_settings() {
        let sftp = |host: &str, password: &str, key_file: &str, folder: &str| Login::Sftp {
            host: host.into(),
            port: 22,
            user: "dj".into(),
            password: password.into(),
            key_file: key_file.into(),
            key_passphrase: String::new(),
            folder: folder.into(),
        };
        let (_, text) = lines(&sftp("nas.local", "pw", "", "/volume1/dj")).unwrap();
        assert!(text.contains("port = 22\n") && text.contains("opencrate_root = /volume1/dj\n"));
        assert!(refused(sftp("dj@nas", "pw", "", "")).contains("server"));
        assert!(refused(sftp("nas", "", "", "")).contains("password or a key file"));
        assert!(refused(sftp("nas", "", "/no/such/key", "")).contains("key file"));
        assert!(refused(sftp("nas", "pw", "", "a/../b")).contains(".."));
        // Nothing typed can add a line of its own to the config.
        assert!(refused(sftp("nas", "pw", "", "a\n[dropbox]")).contains("line break"));

        let s3 = |endpoint: &str, bucket: &str| Login::S3 {
            endpoint: endpoint.into(),
            region: "eu-west-1".into(),
            bucket: bucket.into(),
            access_key: "AK".into(),
            secret_key: "SK".into(),
            allow_plain: false,
        };
        let (_, amazon) = lines(&s3("", "mine")).unwrap();
        assert!(amazon.contains("provider = AWS\n") && !amazon.contains("endpoint"));
        assert!(amazon.contains("no_check_bucket = true\n"));
        let (_, other) = lines(&s3("minio.local:9000", "mine")).unwrap();
        assert!(other.contains("provider = Other\n"));
        assert!(other.contains("endpoint = https://minio.local:9000\n"));
        assert!(refused(s3("http://minio.local", "mine")).contains("encrypted"));
        assert!(refused(s3("", "mine/sub")).contains("bucket"));
    }

    #[test]
    fn forms_arrive_as_the_window_sends_them() {
        let login: Login = serde_json::from_str(
            r#"{"service":"s3","endpoint":"","region":"","bucket":"b","access_key":"a",
                "secret_key":"s","allow_plain":false}"#,
        )
        .unwrap();
        assert_eq!(settings(&login).unwrap().0, Service::S3);
        for service in Service::ALL {
            assert_eq!(Service::from_remote(service.remote()), Some(service));
            let sent = serde_json::to_string(&service).unwrap();
            assert_eq!(sent, format!("\"{}\"", service.remote()));
        }
    }

    #[test]
    fn google_client_and_onedrive_drive_are_read() {
        let client = parse_google_client(
            br#"{"installed":{"client_id":"ID","client_secret":"S","project_id":"p"}}"#,
        )
        .unwrap();
        assert_eq!((client.id.as_str(), client.secret.as_str()), ("ID", "S"));
        for bad in [
            &br#"{"web":{"client_id":"ID","client_secret":"S"}}"#[..],
            br#"{"installed":{"client_id":"","client_secret":"S"}}"#,
            b"nonsense",
        ] {
            assert!(parse_google_client(bad).is_err());
        }
        let drive =
            Drive::from_graph(br#"{"id":"b!x","driveType":"business","name":"n"}"#).unwrap();
        assert_eq!(
            (drive.id.as_str(), drive.kind.as_str()),
            ("b!x", "business")
        );
        assert!(Drive::from_graph(br#"{"error":{}}"#).is_err());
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

    /// Prints a token for `authorize`; anything else runs `otherwise`. Writes
    /// down the arguments and the Drive variables it was given.
    #[cfg(unix)]
    fn signing_in(dir: &Path, otherwise: &str) -> PathBuf {
        fake_rclone(
            dir,
            &format!(
                "echo \"$@\" >> '{log}'\n\
                 case \"$*\" in *authorize*)\n\
                   env | grep ^RCLONE_DRIVE_ >> '{log}'\n\
                   echo 'Paste the following into your remote machine --->'\n\
                   echo '{{\"access_token\":\"FAKE\",\"refresh_token\":\"FAKE\"}}'\n\
                   echo '<---End paste';;\n\
                 *) {otherwise};;\n\
                 esac",
                log = dir.join("log").display()
            ),
        )
    }

    fn no_drive(_: &str) -> Result<Drive> {
        invalid("not asked for")
    }

    #[cfg(unix)]
    #[test]
    fn a_sign_in_that_works_is_saved_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("data/rclone.conf");
        let binary = signing_in(dir.path(), "echo '[]'");
        let go = AtomicBool::new(false);
        let google = OAuthClient {
            id: "MYID".into(),
            secret: "MYSECRET".into(),
        };
        let browser = Browser {
            google: Some(&google),
            find_drive: &|token| {
                assert_eq!(token, "FAKE");
                Ok(Drive {
                    id: "D1".into(),
                    kind: "personal".into(),
                })
            },
        };
        for service in Service::ALL.into_iter().filter(|s| s.in_browser()) {
            let ready = sign_in_browser(&binary, &config, service, &browser, &go).unwrap();
            assert!(!is_connected(&config, service.remote()));
            // New the first time, the same place the second.
            assert!(ready.commit(&config).unwrap());
            let again = sign_in_browser(&binary, &config, service, &browser, &go).unwrap();
            assert!(!again.commit(&config).unwrap());
            assert!(is_connected(&config, service.remote()), "{service:?}");
        }
        let text = fs::read_to_string(&config).unwrap();
        assert_eq!(text.matches("[dropbox]").count(), 1);
        assert!(text.contains("drive_id = D1\ndrive_type = personal\n"));
        assert!(text.contains("client_secret = MYSECRET\nscope = drive.file\n"));
        assert!(text.contains("hostname = api.pcloud.com\n"));
        let mode = fs::metadata(&config).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
        // The secret went to rclone in its environment, never as an argument.
        let log = fs::read_to_string(dir.path().join("log")).unwrap();
        let secrets: Vec<&str> = log.lines().filter(|l| l.contains("MYSECRET")).collect();
        assert!(!secrets.is_empty());
        assert!(
            secrets
                .iter()
                .all(|l| l.starts_with("RCLONE_DRIVE_CLIENT_SECRET="))
        );
        assert!(log.contains("RCLONE_DRIVE_SCOPE=drive.file"));
        // The trial files are gone.
        assert_eq!(fs::read_dir(dir.path().join("data")).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn pcloud_accounts_in_europe_are_found() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("rclone.conf");
        // Only the European side takes the token.
        let binary = signing_in(
            dir.path(),
            "grep -q eapi.pcloud.com \"$2\" && echo '[]' || { echo 'invalid_access_token' >&2; exit 1; }",
        );
        let browser = Browser {
            google: None,
            find_drive: &no_drive,
        };
        let go = AtomicBool::new(false);
        sign_in_browser(&binary, &config, Service::Pcloud, &browser, &go)
            .unwrap()
            .commit(&config)
            .unwrap();
        let text = fs::read_to_string(&config).unwrap();
        assert!(text.contains("hostname = eapi.pcloud.com\n"));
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
        let late = authorize(
            &slow,
            &config,
            Service::Dropbox,
            None,
            &[],
            &go,
            Duration::from_millis(300),
        );
        assert!(late.unwrap_err().to_string().contains("too long"));
        let browser = Browser {
            google: None,
            find_drive: &no_drive,
        };
        let sign_in = |binary: &Path, service, cancel: &AtomicBool| match sign_in_browser(
            binary, &config, service, &browser, cancel,
        ) {
            Ok(_) => panic!("signed in"),
            Err(e) => e.to_string(),
        };
        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(300));
                stop.store(true, Ordering::Relaxed);
            });
            assert_eq!(sign_in(&slow, Service::Dropbox, &stop), "stopped");
        });
        assert!(started.elapsed() < Duration::from_secs(10));
        // Success exit, but no token.
        let refused = fake_rclone(dir.path(), "echo 'Auth Error: access_denied' >&2");
        assert!(sign_in(&refused, Service::Box, &go).contains("refused"));
        // A token, but the account can't be used.
        let broken = signing_in(dir.path(), "echo 'accessNotConfigured SECRET' >&2; exit 1");
        let error = sign_in(&broken, Service::Dropbox, &go);
        assert!(
            error.contains("API") && !error.contains("SECRET"),
            "{error}"
        );
        // Without a client, Google Drive isn't even tried.
        assert!(sign_in(&broken, Service::Gdrive, &go).contains("isn't set up"));
        assert!(!config.exists());
    }

    // The tests below need the real program: run them with
    // KRATE_RCLONE=/path/to/rclone. Nothing leaves this computer.

    fn real_rclone() -> Option<PathBuf> {
        std::env::var_os("KRATE_RCLONE").map(PathBuf::from)
    }

    /// Every browser sign-in listens on the same port.
    static PORT_53682: Mutex<()> = Mutex::new(());

    /// Run `authorize` while the test plays the browser: it visits rclone's
    /// own page, hands the address it is sent on to to `visit`, and (with
    /// `answer`) comes back with a code.
    #[cfg(unix)]
    fn play_browser(
        binary: &Path,
        dir: &Path,
        service: Service,
        google: Option<&OAuthClient>,
        answer: bool,
        visit: &(dyn Fn(&str) + Sync),
    ) -> Result<String> {
        let log = dir.join("log");
        let _ = fs::remove_file(&log);
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let token_url = format!("http://{}/token", server.local_addr().unwrap());
        thread::spawn(move || {
            let Ok((mut stream, _)) = server.accept() else {
                return;
            };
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
            dir,
            &format!("exec '{}' \"$@\" 2>'{}'", binary.display(), log.display()),
        );
        let args = [
            "--auth-no-open-browser".to_string(),
            format!("--{}-token-url={token_url}", service.backend()),
        ];
        let get = |path: &str| {
            let mut browser = TcpStream::connect("127.0.0.1:53682").unwrap();
            write!(
                browser,
                "GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
            )
            .unwrap();
            let mut reply = String::new();
            let _ = browser.read_to_string(&mut reply);
            reply
        };
        let stop = AtomicBool::new(false);
        thread::scope(|scope| {
            scope.spawn(|| {
                for _ in 0..100 {
                    thread::sleep(Duration::from_millis(100));
                    let text = fs::read_to_string(&log).unwrap_or_default();
                    let Some((_, rest)) = text.split_once("/auth?state=") else {
                        continue;
                    };
                    let state = rest.split_whitespace().next().unwrap().to_string();
                    visit(&get(&format!("/auth?state={state}")));
                    if answer {
                        // What the browser does when the service sends it back.
                        get(&format!("/?code=abc&state={state}"));
                    } else {
                        stop.store(true, Ordering::Relaxed);
                    }
                    return;
                }
                stop.store(true, Ordering::Relaxed);
            });
            authorize(
                &wrapper,
                &dir.join("rclone.conf"),
                service,
                google,
                &args,
                &stop,
                Duration::from_secs(20),
            )
        })
    }

    /// The sign-in against a stand-in for each service's token address. Checks
    /// that rclone still prints what is expected, and that Google gets our
    /// client and only the `drive.file` scope.
    #[cfg(unix)]
    #[test]
    fn real_rclone_sign_in_output_is_understood() {
        let Some(binary) = real_rclone() else { return };
        let _port = PORT_53682.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir().unwrap();
        let google = OAuthClient {
            id: "MYID".into(),
            secret: "MYSECRET".into(),
        };
        for (service, address) in [
            (Service::Dropbox, "www.dropbox.com"),
            (Service::Onedrive, "login.microsoftonline.com"),
            (Service::Gdrive, "accounts.google.com"),
            (Service::Box, "app.box.com"),
        ] {
            let token = play_browser(
                &binary,
                dir.path(),
                service,
                Some(&google),
                true,
                &|reply| {
                    assert!(reply.contains(address), "{reply}");
                    if service == Service::Gdrive {
                        assert!(reply.contains("client_id=MYID&"), "{reply}");
                        assert!(reply.contains("%2Fauth%2Fdrive.file&"), "{reply}");
                    }
                },
            )
            .unwrap();
            assert!(token.contains("FAKE"), "{service:?}");
        }
        // pCloud's token address can't be replaced, so only the first half.
        let stopped = play_browser(
            &binary,
            dir.path(),
            Service::Pcloud,
            None,
            false,
            &|reply| {
                assert!(reply.contains("my.pcloud.com"), "{reply}");
            },
        );
        assert!(stopped.is_err());
    }

    /// `rclone serve …` on this computer, stopped when dropped.
    struct Server {
        child: Child,
        port: u16,
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// Serve `dir/served` over `kind` on a free port (`port` 0) or `port`.
    fn serve(binary: &Path, dir: &Path, kind: &str, port: u16, flags: &[&str]) -> Server {
        let served = dir.join("served");
        fs::create_dir_all(&served).unwrap();
        let port = match port {
            // Ask the system for a free one; it stays free for a moment.
            0 => TcpListener::bind("127.0.0.1:0")
                .unwrap()
                .local_addr()
                .unwrap()
                .port(),
            port => port,
        };
        let child = Command::new(binary)
            .args(["serve", kind])
            .arg(&served)
            .arg("--config")
            .arg(dir.join("server.conf"))
            .arg(format!("--addr=127.0.0.1:{port}"))
            .args(flags)
            .env("HOME", dir)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let server = Server { child, port };
        for _ in 0..200 {
            if TcpStream::connect(("127.0.0.1", port)).is_ok() {
                return server;
            }
            thread::sleep(Duration::from_millis(50));
        }
        panic!("rclone serve {kind} didn't start");
    }

    fn connect(binary: &Path, config: &Path, login: &Login) -> Result<Prepared> {
        sign_in_server(binary, config, login, &AtomicBool::new(false))
    }

    fn connect_error(binary: &Path, config: &Path, login: &Login) -> String {
        match connect(binary, config, login) {
            Ok(_) => panic!("connected"),
            Err(e) => e.to_string(),
        }
    }

    /// Upload, list, download and delete through a connected store.
    fn works(binary: &Path, dir: &Path, config: &Path, service: Service) {
        let store = RcloneStore::new(binary, config, service.remote()).unwrap();
        let go = AtomicBool::new(false);
        // The connection check left nothing behind.
        assert!(store.list(ROOT).unwrap().is_empty());
        let local = dir.join("a b.txt");
        fs::write(&local, b"hello").unwrap();
        store.upload(&local, "OpenCrate/x/ä b.txt", &go).unwrap();
        fs::write(&local, b"HELLO").unwrap();
        store.upload(&local, "OpenCrate/x/ä b.txt", &go).unwrap();
        store.upload(&local, "OpenCrate/y/z/c.txt", &go).unwrap();
        let entry = |path: &str| Entry {
            path: path.into(),
            size: 5,
            online_only: false,
        };
        assert_eq!(
            store.list(ROOT).unwrap(),
            [entry("OpenCrate/x/ä b.txt"), entry("OpenCrate/y/z/c.txt")]
        );
        let back = dir.join("out/back.txt");
        store.download("OpenCrate/x/ä b.txt", &back, &go).unwrap();
        assert_eq!(fs::read(&back).unwrap(), b"HELLO");
        let missing = store.download("OpenCrate/none", &dir.join("out/no"), &go);
        assert!(matches!(missing, Err(Error::NotFound(_))), "{missing:?}");
        assert_eq!(fs::read_dir(dir.join("out")).unwrap().count(), 1);
        store.free_space().unwrap();
        store.delete("OpenCrate/y/z/c.txt").unwrap();
        store.delete("OpenCrate/y/z/c.txt").unwrap();
        store.delete("OpenCrate/x/ä b.txt").unwrap();
        assert!(store.list(ROOT).unwrap().is_empty());
        // rclone saves what it learns about a server back into the file.
        check_config(config, PASSWORD);
    }

    /// The saved config is private and holds no readable password.
    fn check_config(config: &Path, password: &str) {
        let text = fs::read_to_string(config).unwrap();
        assert!(!text.contains(password), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(config).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    /// Characters that would trip up a shell or an INI file.
    const PASSWORD: &str = "p w'#;\"%$(x)=ü";

    #[test]
    fn real_webdav_server() {
        let Some(binary) = real_rclone() else { return };
        let dir = tempfile::tempdir().unwrap();
        let pass = format!("--pass={PASSWORD}");
        let server = serve(&binary, dir.path(), "webdav", 0, &["--user=dj", &pass]);
        let config = dir.path().join("data/rclone.conf");
        let port = server.port;
        let login = |password: &str, allow_plain| Login::Webdav {
            url: format!("http://127.0.0.1:{port}/"),
            user: "dj".into(),
            password: password.into(),
            allow_plain,
        };
        assert!(connect_error(&binary, &config, &login(PASSWORD, false)).contains("encrypted"));
        let wrong = connect_error(&binary, &config, &login("wrong", true));
        assert!(wrong.contains("refused the sign-in"), "{wrong}");
        // https against a plain server.
        let https = Login::Webdav {
            url: format!("127.0.0.1:{port}"),
            user: "dj".into(),
            password: PASSWORD.into(),
            allow_plain: false,
        };
        let secure = connect_error(&binary, &config, &https);
        assert!(secure.contains("https"), "{secure}");
        assert!(!config.exists());

        let ready = connect(&binary, &config, &login(PASSWORD, true)).unwrap();
        assert!(ready.commit(&config).unwrap());
        check_config(&config, PASSWORD);
        works(&binary, dir.path(), &config, Service::Webdav);

        drop(server);
        let gone = connect_error(&binary, &config, &login(PASSWORD, true));
        assert!(gone.contains("can't reach"), "{gone}");
        // The failed attempt left the saved account alone.
        assert!(is_connected(&config, "webdav"));
    }

    fn sftp(port: u16, password: &str, key_file: &Path, folder: &str) -> Login {
        let key_file = if key_file.as_os_str().is_empty() {
            String::new()
        } else {
            key_file.display().to_string()
        };
        Login::Sftp {
            host: "127.0.0.1".into(),
            port,
            user: "dj".into(),
            password: password.into(),
            key_passphrase: if key_file.is_empty() {
                String::new()
            } else {
                PASSWORD.into()
            },
            key_file,
            folder: folder.into(),
        }
    }

    #[test]
    fn real_sftp_server_and_its_pinned_key() {
        let Some(binary) = real_rclone() else { return };
        let dir = tempfile::tempdir().unwrap();
        let pass = format!("--pass={PASSWORD}");
        // The server makes its own key in its cache folder: a second folder
        // gives it another key, as a reinstalled (or impostor) server has.
        let cache = |n: u8| format!("--cache-dir={}", dir.path().join(format!("c{n}")).display());
        let first = serve(
            &binary,
            dir.path(),
            "sftp",
            0,
            &["--user=dj", &pass, &cache(1)],
        );
        let port = first.port;
        let config = dir.path().join("data/rclone.conf");
        let none = Path::new("");
        let wrong = connect_error(&binary, &config, &sftp(port, "wrong", none, ""));
        assert!(wrong.contains("refused the sign-in"), "{wrong}");
        assert!(!config.exists());

        let ready = connect(&binary, &config, &sftp(port, PASSWORD, none, "dj/backups")).unwrap();
        let fingerprint = ready.fingerprint.clone().unwrap();
        assert!(fingerprint.starts_with("SHA256:"), "{fingerprint}");
        ready.commit(&config).unwrap();
        check_config(&config, PASSWORD);
        let text = fs::read_to_string(&config).unwrap();
        assert!(text.contains("host_keys = ") && !text.contains("pin_host_key"));
        works(&binary, dir.path(), &config, Service::Sftp);
        assert!(dir.path().join("served/dj/backups").is_dir());

        // Connecting again to the same server keeps the pin.
        let again = connect(&binary, &config, &sftp(port, PASSWORD, none, "dj/backups")).unwrap();
        assert_eq!(again.fingerprint.as_ref(), Some(&fingerprint));
        assert!(!again.commit(&config).unwrap());

        drop(first);
        let _second = serve(
            &binary,
            dir.path(),
            "sftp",
            port,
            &["--user=dj", &pass, &cache(2)],
        );
        let store = RcloneStore::new(&binary, &config, "sftp").unwrap();
        let refused = store.list(ROOT).unwrap_err().to_string();
        assert!(refused.contains("server's key"), "{refused}");
        let local = dir.path().join("a b.txt");
        let go = AtomicBool::new(false);
        assert!(store.upload(&local, "OpenCrate/new", &go).is_err());
        assert!(!dir.path().join("served/dj/backups/OpenCrate/new").exists());
        // Typing the password again doesn't accept the new key either...
        let refused = connect_error(&binary, &config, &sftp(port, PASSWORD, none, ""));
        assert!(refused.contains("server's key"), "{refused}");
        // ... only disconnecting first does.
        super::super::rclone::disconnect(&config, "sftp").unwrap();
        let ready = connect(&binary, &config, &sftp(port, PASSWORD, none, "")).unwrap();
        assert_ne!(ready.fingerprint, Some(fingerprint));
    }

    #[test]
    fn real_sftp_server_with_a_key_file() {
        let Some(binary) = real_rclone() else { return };
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("id_ed25519");
        // Not on every system; skip without it.
        let made = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", PASSWORD, "-f"])
            .arg(&key)
            .status();
        if !made.is_ok_and(|status| status.success()) {
            return;
        }
        let authorized = format!(
            "--authorized-keys={}",
            dir.path().join("id_ed25519.pub").display()
        );
        let cache = format!("--cache-dir={}", dir.path().join("c").display());
        let server = serve(
            &binary,
            dir.path(),
            "sftp",
            0,
            &["--user=dj", &authorized, &cache],
        );
        let config = dir.path().join("data/rclone.conf");
        let ready = connect(&binary, &config, &sftp(server.port, "", &key, "")).unwrap();
        ready.commit(&config).unwrap();
        check_config(&config, PASSWORD);
        works(&binary, dir.path(), &config, Service::Sftp);

        let not_a_key = dir.path().join("note.txt");
        fs::write(&not_a_key, "hello").unwrap();
        let bad = connect_error(&binary, &config, &sftp(server.port, "", &not_a_key, ""));
        assert!(bad.contains("key file"), "{bad}");
    }

    #[test]
    fn real_s3_server() {
        let Some(binary) = real_rclone() else { return };
        let dir = tempfile::tempdir().unwrap();
        let server = serve(
            &binary,
            dir.path(),
            "s3",
            0,
            &["--auth-key=AKIDEXAMPLE,SECRETEXAMPLE"],
        );
        fs::create_dir(dir.path().join("served/backups")).unwrap();
        let config = dir.path().join("data/rclone.conf");
        let login = |secret: &str, bucket: &str| Login::S3 {
            endpoint: format!("http://127.0.0.1:{}", server.port),
            region: String::new(),
            bucket: bucket.into(),
            access_key: "AKIDEXAMPLE".into(),
            secret_key: secret.into(),
            allow_plain: true,
        };
        let wrong = connect_error(&binary, &config, &login("WRONG", "backups"));
        assert!(wrong.contains("refused the sign-in"), "{wrong}");
        let nowhere = connect_error(&binary, &config, &login("SECRETEXAMPLE", "no-such"));
        assert!(nowhere.contains("bucket"), "{nowhere}");
        assert!(!dir.path().join("served/no-such").exists());
        assert!(!config.exists());

        let ready = connect(&binary, &config, &login("SECRETEXAMPLE", "backups")).unwrap();
        ready.commit(&config).unwrap();
        works(&binary, dir.path(), &config, Service::S3);
        // The bucket itself stays.
        assert!(dir.path().join("served/backups").is_dir());
    }
}
