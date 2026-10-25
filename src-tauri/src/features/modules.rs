//! Downloadable modules (see `krate_core::modules`): the catalogue, and
//! downloading, installing and removing modules. Settings → Modules lists
//! them; features that need one ask for it when first used.

use std::path::PathBuf;

use krate_core::modules::{self, Catalog, Installed, ModuleInfo};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::state::*;

/// The catalogue and its signature, in the public downloads repo.
const CATALOG_URL: &str =
    "https://raw.githubusercontent.com/WhatMeansGithub/OpenCrate-releases/main/modules.json";

fn modules_root(app: &AppHandle) -> CmdResult<PathBuf> {
    data_dir(app).map(|d| d.join("modules"))
}

/// OpenCrate's update key (also signs modules), from `tauri.conf.json`.
fn public_key(app: &AppHandle) -> CmdResult<String> {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|u| u.get("pubkey"))
        .and_then(|k| k.as_str())
        .map(str::to_string)
        .ok_or_else(|| CommandError("OpenCrate's signing key is missing".into()))
}

fn client() -> CmdResult<reqwest::Client> {
    // The updater sets up TLS the same way when it's first used.
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    reqwest::Client::builder()
        .user_agent(concat!("OpenCrate/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| CommandError(format!("network: {e}")))
}

async fn get(client: &reqwest::Client, url: &str) -> CmdResult<Option<Vec<u8>>> {
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| CommandError(format!("couldn't reach GitHub: {e}")))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let resp = resp
        .error_for_status()
        .map_err(|e| CommandError(format!("download failed: {e}")))?;
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| CommandError(format!("download failed: {e}")))?;
    Ok(Some(bytes.to_vec()))
}

/// The signed catalogue (empty if none is published yet).
async fn fetch_catalog(app: &AppHandle) -> CmdResult<Catalog> {
    fetch_catalog_with(&public_key(app)?).await
}

async fn fetch_catalog_with(public_key: &str) -> CmdResult<Catalog> {
    let client = client()?;
    let Some(body) = get(&client, CATALOG_URL).await? else {
        return Ok(Catalog {
            modules: Vec::new(),
        });
    };
    let sig = get(&client, &format!("{CATALOG_URL}.sig"))
        .await?
        .ok_or_else(|| CommandError("the module list isn't signed; not trusting it".into()))?;
    let sig = String::from_utf8(sig).map_err(|_| CommandError("bad signature file".into()))?;
    Ok(modules::parse_catalog(&body, &sig, public_key)?)
}

/// One module as Settings shows it.
#[derive(Debug, Serialize)]
pub struct ModuleRow {
    pub id: String,
    pub name: String,
    pub description: String,
    /// The catalogue's version (None: installed but no longer listed).
    pub version: Option<String>,
    /// Download size for this computer (None: not available for it).
    pub size: Option<u64>,
    pub installed: Option<Installed>,
    /// This OpenCrate is new enough for the catalogue's version.
    pub compatible: bool,
    pub min_app_version: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ModulesView {
    pub modules: Vec<ModuleRow>,
    /// Why the catalogue couldn't be loaded (installed modules still show).
    pub problem: Option<String>,
}

fn app_version(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

fn row(info: &ModuleInfo, installed: Option<Installed>, app_version: &str) -> ModuleRow {
    let platform = modules::platform();
    ModuleRow {
        id: info.id.clone(),
        name: info.name.clone(),
        description: info.description.clone(),
        version: Some(info.version.clone()),
        size: info.platforms.get(&platform).map(|f| f.size),
        installed,
        compatible: info
            .min_app_version
            .as_deref()
            .is_none_or(|min| modules::version_at_least(app_version, min)),
        min_app_version: info.min_app_version.clone(),
    }
}

/// Every module: the catalogue's, plus installed ones it no longer lists.
#[tauri::command]
pub async fn modules_list(app: AppHandle) -> CmdResult<ModulesView> {
    let root = modules_root(&app)?;
    let installed = blocking(move || Ok(modules::installed(&root)?)).await?;
    let (catalog, problem) = match fetch_catalog(&app).await {
        Ok(c) => (c, None),
        Err(e) => {
            log::warn!("module list unavailable: {}", e.0);
            (
                Catalog {
                    modules: Vec::new(),
                },
                Some(e.0),
            )
        }
    };
    let version = app_version(&app);
    let mut rows: Vec<ModuleRow> = catalog
        .modules
        .iter()
        .map(|m| {
            row(
                m,
                installed.iter().find(|i| i.id == m.id).cloned(),
                &version,
            )
        })
        .collect();
    for i in installed {
        if !rows.iter().any(|r| r.id == i.id) {
            rows.push(ModuleRow {
                id: i.id.clone(),
                name: i.name.clone(),
                description: String::new(),
                version: None,
                size: None,
                compatible: true,
                min_app_version: None,
                installed: Some(i),
            });
        }
    }
    Ok(ModulesView {
        modules: rows,
        problem,
    })
}

/// Whether a module is installed (for features that need one).
#[tauri::command]
pub async fn module_installed(app: AppHandle, id: String) -> CmdResult<Option<Installed>> {
    let root = modules_root(&app)?;
    blocking(move || Ok(modules::installed(&root)?.into_iter().find(|m| m.id == id))).await
}

#[derive(Clone, Serialize)]
struct Progress {
    id: String,
    done: u64,
    total: u64,
}

/// Download, check and install (or update) a module. Reports progress as
/// `module-progress` events.
#[tauri::command]
pub async fn module_install(app: AppHandle, id: String) -> CmdResult<Installed> {
    let catalog = fetch_catalog(&app).await?;
    let info = catalog
        .modules
        .into_iter()
        .find(|m| m.id == id)
        .ok_or_else(|| CommandError(format!("no module called {id}")))?;
    let version = app_version(&app);
    if let Some(min) = info.min_app_version.as_deref()
        && !modules::version_at_least(&version, min)
    {
        return Err(CommandError(format!(
            "{} needs OpenCrate {min} or newer; please update OpenCrate first",
            info.name
        )));
    }
    let file = info
        .platforms
        .get(&modules::platform())
        .cloned()
        .ok_or_else(|| CommandError(format!("{} isn't available for this computer", info.name)))?;
    if !file.url.starts_with("https://") {
        return Err(CommandError("module downloads must use https".into()));
    }
    let mut resp = client()?
        .get(&file.url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| CommandError(format!("download failed: {e}")))?;
    let mut data = Vec::with_capacity(file.size as usize);
    let mut last = std::time::Instant::now();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| CommandError(format!("download failed: {e}")))?
    {
        data.extend_from_slice(&chunk);
        if data.len() as u64 > file.size {
            return Err(CommandError(
                "the download is bigger than expected; stopped".into(),
            ));
        }
        if last.elapsed().as_millis() >= 100 {
            last = std::time::Instant::now();
            let _ = app.emit(
                "module-progress",
                Progress {
                    id: id.clone(),
                    done: data.len() as u64,
                    total: file.size,
                },
            );
        }
    }
    let root = modules_root(&app)?;
    let key = public_key(&app)?;
    let id = info.id.clone();
    let installed = blocking(move || Ok(modules::install(&root, &info, &data, &key)?)).await?;
    // Features waiting for a module listen for this (payload: the id).
    let _ = app.emit("module-installed", id);
    Ok(installed)
}

/// Remove an installed module.
#[tauri::command]
pub async fn module_remove(app: AppHandle, id: String) -> CmdResult<()> {
    let root = modules_root(&app)?;
    blocking(move || Ok(modules::remove(&root, &id)?)).await
}

#[cfg(test)]
mod tests {
    /// Reaches GitHub (run by hand: `cargo test -p krate -- --ignored`):
    /// with no catalogue published yet, the list is empty, not an error.
    #[test]
    #[ignore]
    fn catalogue_downloads_or_is_empty() {
        let conf: serde_json::Value =
            serde_json::from_str(include_str!("../../tauri.conf.json")).unwrap();
        let key = conf["plugins"]["updater"]["pubkey"].as_str().unwrap();
        let catalog = tauri::async_runtime::block_on(super::fetch_catalog_with(key)).unwrap();
        println!("{} modules", catalog.modules.len());
    }
}
