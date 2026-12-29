//! OpenSubsonic user accounts.
//!
//! Passwords are stored the same way Suno credentials are: a JSON file in the app data
//! directory (`media-server-users.json`, mode 0600 on Unix). Token+salt authentication
//! needs the original password (`md5(password + salt)`), so the password cannot be hashed
//! away. The file is never logged and never served over the media server.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::api::new_token;

/// One Subsonic account. `password` is required for token+salt; `api_key` is the
/// OpenSubsonic apiKey extension.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub username: String,
    pub password: String,
    pub api_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct File {
    users: Vec<User>,
}

fn path(dir: &Path) -> PathBuf {
    dir.join("media-server-users.json")
}

pub fn load(dir: &Path) -> Vec<User> {
    fs::read_to_string(path(dir))
        .ok()
        .and_then(|s| serde_json::from_str::<File>(&s).ok())
        .map(|f| f.users)
        .unwrap_or_default()
}

pub fn save(dir: &Path, users: &[User]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(&File {
        users: users.to_vec(),
    })
    .map_err(|e| e.to_string())?;
    let p = path(dir);
    fs::write(&p, json).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/// Public listing: usernames and whether an API key exists. Never returns secrets.
pub fn public_list(dir: &Path) -> Vec<serde_json::Value> {
    load(dir)
        .into_iter()
        .map(|u| {
            serde_json::json!({
                "username": u.username,
                "hasApiKey": !u.api_key.is_empty(),
            })
        })
        .collect()
}

pub fn upsert(dir: &Path, username: &str, password: &str) -> Result<User, String> {
    let username = username.trim();
    if username.is_empty() {
        return Err("username is required".into());
    }
    if password.is_empty() {
        return Err("password is required".into());
    }
    let mut users = load(dir);
    if let Some(existing) = users.iter_mut().find(|u| u.username == username) {
        existing.password = password.into();
        let user = existing.clone();
        save(dir, &users)?;
        return Ok(user);
    }
    let user = User {
        username: username.into(),
        password: password.into(),
        api_key: new_token()?,
    };
    users.push(user.clone());
    save(dir, &users)?;
    Ok(user)
}

pub fn remove(dir: &Path, username: &str) -> Result<(), String> {
    let mut users = load(dir);
    let before = users.len();
    users.retain(|u| u.username != username);
    if users.len() == before {
        return Err("unknown user".into());
    }
    if users.is_empty() {
        return Err("at least one Subsonic user is required".into());
    }
    save(dir, &users)
}

/// Makes sure at least one user exists. Returns the generated password when a user was created.
pub fn ensure_default(dir: &Path) -> Result<Option<(String, String)>, String> {
    if !load(dir).is_empty() {
        return Ok(None);
    }
    let password = new_token()?[..16].to_string();
    upsert(dir, "tunecraft", &password)?;
    Ok(Some(("tunecraft".into(), password)))
}

pub fn find_user<'a>(users: &'a [User], username: &str) -> Option<&'a User> {
    users.iter().find(|u| u.username == username)
}

pub fn find_api_key<'a>(users: &'a [User], key: &str) -> Option<&'a User> {
    if key.is_empty() {
        return None;
    }
    users
        .iter()
        .find(|u| crate::api::same_secret(&u.api_key, key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_round_trip_without_touching_a_real_library() {
        let dir = std::env::temp_dir().join(format!("tunecraft-ms-users-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let created = ensure_default(&dir).unwrap();
        assert!(created.is_some());
        assert_eq!(load(&dir).len(), 1);
        upsert(&dir, "phone", "secret-pass").unwrap();
        assert_eq!(load(&dir).len(), 2);
        let listed = public_list(&dir);
        assert!(listed.iter().all(|u| u.get("password").is_none()));
        remove(&dir, "phone").unwrap();
        assert!(remove(&dir, "tunecraft").is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
