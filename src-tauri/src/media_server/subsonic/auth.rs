//! OpenSubsonic authentication: token+salt (`t` = md5(password + salt)) and `apiKey`.
//! Passwords are never logged.

use std::collections::HashMap;

use md5::{Digest, Md5};

use super::super::users::{self, User};

pub fn md5_hex(s: &str) -> String {
    let mut h = Md5::new();
    h.update(s.as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub fn token_ok(password: &str, salt: &str, token: &str) -> bool {
    let expect = md5_hex(&format!("{password}{salt}"));
    crate::api::same_secret(&expect, &token.to_ascii_lowercase())
}

/// Authenticate a Subsonic request. Returns the username on success.
pub fn authenticate(
    dir: &std::path::Path,
    q: &HashMap<String, String>,
    headers: &HashMap<String, String>,
) -> Result<String, (i32, String)> {
    let users = users::load(dir);
    if let Some(key) = q
        .get("apiKey")
        .cloned()
        .or_else(|| headers.get("x-api-key").cloned())
        .filter(|s| !s.is_empty())
        && let Some(u) = users::find_api_key(&users, &key)
    {
        return Ok(u.username.clone());
    }
    let username = q.get("u").cloned().unwrap_or_default();
    if username.is_empty() {
        return Err((10, "missing username".into()));
    }
    let Some(user) = users::find_user(&users, &username) else {
        return Err((40, "wrong username or password".into()));
    };
    if let (Some(token), Some(salt)) = (q.get("t"), q.get("s")) {
        if token_ok(&user.password, salt, token) {
            return Ok(user.username.clone());
        }
        return Err((40, "wrong username or password".into()));
    }
    if let Some(p) = q.get("p") {
        let plain = decode_password(p);
        if crate::api::same_secret(&plain, &user.password) {
            return Ok(user.username.clone());
        }
        return Err((40, "wrong username or password".into()));
    }
    Err((40, "missing authentication".into()))
}

fn decode_password(p: &str) -> String {
    if let Some(hex) = p.strip_prefix("enc:") {
        let bytes: Vec<u8> = (0..hex.len())
            .step_by(2)
            .filter_map(|i| u8::from_str_radix(hex.get(i..i + 2).unwrap_or(""), 16).ok())
            .collect();
        String::from_utf8_lossy(&bytes).into_owned()
    } else {
        p.to_string()
    }
}

#[allow(dead_code)]
fn _user_ty(_: &User) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_salt_matches_subsonic_md5() {
        // md5("sesame" + "c19b2d") from the Subsonic API docs example family.
        let salt = "c19b2d";
        let token = md5_hex(&format!("sesame{salt}"));
        assert!(token_ok("sesame", salt, &token));
        assert!(!token_ok(
            "sesame",
            salt,
            "00000000000000000000000000000000"
        ));
        assert_eq!(md5_hex("").len(), 32);
    }
}
