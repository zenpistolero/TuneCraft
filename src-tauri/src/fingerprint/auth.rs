//! AcoustID keys: application (client) key and optional user key.
//!
//! Secrets live in the app data directory (`acoustid-credentials.json`, mode 0600), never in
//! the repo, never in settings.json, and never in logs.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Credentials {
    /// AcoustID application API key (`client`).
    pub client_key: String,
    /// AcoustID user key. Lookups require this from 1 January 2027.
    pub user_key: String,
}

impl Credentials {
    pub fn connected(&self) -> bool {
        !self.client_key.is_empty()
    }
}

fn cred_path(dir: &Path) -> PathBuf {
    dir.join("acoustid-credentials.json")
}

pub fn load(dir: &Path) -> Credentials {
    fs::read_to_string(cred_path(dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(dir: &Path, creds: &Credentials) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = cred_path(dir);
    let json = serde_json::to_string_pretty(creds).map_err(|e| e.to_string())?;
    fs::write(&path, json).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

pub fn clear(dir: &Path) -> Result<(), String> {
    let path = cred_path(dir);
    if path.exists() {
        fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Store keys the user pasted. Values are not logged.
pub fn connect(dir: &Path, client_key: &str, user_key: &str) -> Result<Credentials, String> {
    let client_key = client_key.trim();
    if client_key.is_empty() {
        return Err("paste an AcoustID application API key".into());
    }
    let creds = Credentials {
        client_key: client_key.to_string(),
        user_key: user_key.trim().to_string(),
    };
    save(dir, &creds)?;
    Ok(creds)
}

/// Status for the UI and API. Never includes the key values.
pub fn status_json(dir: &Path) -> serde_json::Value {
    let c = load(dir);
    serde_json::json!({
        "connected": c.connected(),
        "hasUserKey": !c.user_key.is_empty(),
        "getKeyUrl": "https://acoustid.org/new-application",
        "userKeyUrl": "https://acoustid.org/api-key",
    })
}
