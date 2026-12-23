#![allow(dead_code)]
//! Secure credential storage for the AI Teacher.
//!
//! On macOS the OpenCode Go API key lives in the user's login Keychain as a
//! generic password (`service = com.theorybox.teacher`,
//! `account = opencode-api-key`). It is never written to the teacher profile
//! JSON or logs. The `OPENCODE_API_KEY` environment variable remains a
//! supported fallback for development/CI, but a key saved in-app takes
//! precedence.

use std::collections::HashMap;
use std::sync::Mutex;

pub const SERVICE: &str = "com.theorybox.teacher";
pub const ACCOUNT_OPENCODE: &str = "opencode-api-key";
pub const ENV_OPENCODE_API_KEY: &str = "OPENCODE_API_KEY";

/// Abstract Secret Storage backend, injectable for tests.
pub trait SecretBackend {
    fn get(&self, service: &str, account: &str) -> Result<Option<String>, String>;
    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), String>;
    fn delete(&self, service: &str, account: &str) -> Result<(), String>;
}

/// macOS login Keychain backend (`Security.framework` generic passwords).
#[derive(Debug, Default, Clone, Copy)]
pub struct KeychainBackend;

#[cfg(target_os = "macos")]
mod macos {
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };

    // errSecItemNotFound from Security/SecBase.h; security-framework exposes
    // the numeric code on its Error type.
    const ERR_SEC_ITEM_NOT_FOUND: i32 = -25300;

    fn describe(err: security_framework::base::Error) -> String {
        let code = err.code();
        match err.message() {
            Some(message) if !message.is_empty() => format!("{message} (OSStatus {code})"),
            _ => format!("OSStatus {code}"),
        }
    }

    pub fn get(service: &str, account: &str) -> Result<Option<String>, String> {
        match get_generic_password(service, account) {
            Ok(bytes) => String::from_utf8(bytes)
                .map(Some)
                .map_err(|_| "stored credential is not valid UTF-8".to_string()),
            Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(None),
            Err(err) => Err(describe(err)),
        }
    }

    pub fn set(service: &str, account: &str, secret: &str) -> Result<(), String> {
        set_generic_password(service, account, secret.as_bytes()).map_err(describe)
    }

    pub fn delete(service: &str, account: &str) -> Result<(), String> {
        match delete_generic_password(service, account) {
            Ok(()) => Ok(()),
            // Deleting a missing item is a successful "no stored key" state.
            Err(err) if err.code() == ERR_SEC_ITEM_NOT_FOUND => Ok(()),
            Err(err) => Err(describe(err)),
        }
    }
}

impl SecretBackend for KeychainBackend {
    fn get(&self, service: &str, account: &str) -> Result<Option<String>, String> {
        #[cfg(target_os = "macos")]
        {
            macos::get(service, account)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (service, account);
            Err("macOS Keychain is unavailable on this platform".into())
        }
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            macos::set(service, account, secret)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (service, account, secret);
            Err("macOS Keychain is unavailable on this platform".into())
        }
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        #[cfg(target_os = "macos")]
        {
            macos::delete(service, account)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (service, account);
            Err("macOS Keychain is unavailable on this platform".into())
        }
    }
}

/// In-memory backend for tests (never touches the real Keychain).
#[derive(Debug, Default)]
pub struct MemoryBackend {
    entries: Mutex<HashMap<(String, String), String>>,
}

impl SecretBackend for MemoryBackend {
    fn get(&self, service: &str, account: &str) -> Result<Option<String>, String> {
        Ok(self
            .entries
            .lock()
            .unwrap()
            .get(&(service.to_string(), account.to_string()))
            .cloned())
    }

    fn set(&self, service: &str, account: &str, secret: &str) -> Result<(), String> {
        self.entries.lock().unwrap().insert(
            (service.to_string(), account.to_string()),
            secret.to_string(),
        );
        Ok(())
    }

    fn delete(&self, service: &str, account: &str) -> Result<(), String> {
        self.entries
            .lock()
            .unwrap()
            .remove(&(service.to_string(), account.to_string()));
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CredentialSource {
    Keychain,
    Environment,
    None,
}

impl CredentialSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::Keychain => "macOS Keychain",
            Self::Environment => "OPENCODE_API_KEY environment variable",
            Self::None => "Not configured",
        }
    }
}

/// Trim and validate an API key before it is stored or used.
pub fn normalize_api_key(input: &str) -> Result<String, String> {
    let key = input.trim();
    if key.is_empty() {
        return Err("Enter an API key first.".into());
    }
    if key.len() > 512 {
        return Err("That API key is unexpectedly long (max 512 characters).".into());
    }
    if key.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("An API key cannot contain spaces, line breaks or control characters.".into());
    }
    Ok(key.to_string())
}

pub fn env_api_key() -> Option<String> {
    std::env::var(ENV_OPENCODE_API_KEY)
        .ok()
        .and_then(|value| normalize_api_key(&value).ok())
}

/// Validate and store the key in the macOS Keychain.
pub fn save_api_key(key: &str) -> Result<(), String> {
    save_api_key_with(&KeychainBackend, key)
}

pub fn save_api_key_with(backend: &dyn SecretBackend, key: &str) -> Result<(), String> {
    let key = normalize_api_key(key)?;
    backend.set(SERVICE, ACCOUNT_OPENCODE, &key)
}

/// Read the key stored by this app from the macOS Keychain.
pub fn stored_api_key() -> Result<Option<String>, String> {
    stored_api_key_with(&KeychainBackend)
}

pub fn stored_api_key_with(backend: &dyn SecretBackend) -> Result<Option<String>, String> {
    match backend.get(SERVICE, ACCOUNT_OPENCODE)? {
        Some(raw) => match normalize_api_key(&raw) {
            Ok(key) => Ok(Some(key)),
            Err(_) => Ok(None),
        },
        None => Ok(None),
    }
}

/// Remove the app-stored key from the macOS Keychain.
pub fn delete_api_key() -> Result<(), String> {
    delete_api_key_with(&KeychainBackend)
}

pub fn delete_api_key_with(backend: &dyn SecretBackend) -> Result<(), String> {
    backend.delete(SERVICE, ACCOUNT_OPENCODE)
}

/// Which source will supply the runtime's credential (Keychain wins over env).
pub fn credential_source_with(
    backend: &dyn SecretBackend,
    env: Option<&str>,
) -> Result<CredentialSource, String> {
    if stored_api_key_with(backend)?.is_some() {
        return Ok(CredentialSource::Keychain);
    }
    if env
        .and_then(|value| normalize_api_key(value).ok())
        .is_some()
    {
        return Ok(CredentialSource::Environment);
    }
    Ok(CredentialSource::None)
}

pub fn credential_source() -> Result<CredentialSource, String> {
    let env = std::env::var(ENV_OPENCODE_API_KEY).ok();
    credential_source_with(&KeychainBackend, env.as_deref())
}

/// Resolve the key for the live runtime. Keychain takes precedence; an
/// unreadable Keychain falls back to the environment variable.
pub fn api_key_for_runtime() -> Option<String> {
    api_key_for_runtime_with(&KeychainBackend, env_api_key())
}

pub fn api_key_for_runtime_with(
    backend: &dyn SecretBackend,
    env: Option<String>,
) -> Option<String> {
    match stored_api_key_with(backend) {
        Ok(Some(key)) => Some(key),
        _ => env.and_then(|value| normalize_api_key(&value).ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_keys_without_accepting_whitespace() {
        assert_eq!(normalize_api_key("  sk-abc123  ").unwrap(), "sk-abc123");
        assert!(normalize_api_key("").is_err());
        assert!(normalize_api_key("   ").is_err());
        assert!(normalize_api_key("sk bad").is_err());
        assert!(normalize_api_key("sk\nbad").is_err());
        assert!(normalize_api_key(&"x".repeat(513)).is_err());
    }

    #[test]
    fn memory_backend_round_trips_and_keychain_takes_precedence() {
        let backend = MemoryBackend::default();
        assert_eq!(stored_api_key_with(&backend).unwrap(), None);
        save_api_key_with(&backend, "  sk-keychain-123  ").unwrap();
        assert_eq!(
            stored_api_key_with(&backend).unwrap().as_deref(),
            Some("sk-keychain-123")
        );
        assert_eq!(
            credential_source_with(&backend, Some("sk-env")).unwrap(),
            CredentialSource::Keychain
        );
        assert_eq!(
            api_key_for_runtime_with(&backend, Some("sk-env".into())).as_deref(),
            Some("sk-keychain-123")
        );
        delete_api_key_with(&backend).unwrap();
        assert_eq!(stored_api_key_with(&backend).unwrap(), None);
        assert_eq!(
            credential_source_with(&backend, Some("sk-env")).unwrap(),
            CredentialSource::Environment
        );
        assert_eq!(
            api_key_for_runtime_with(&backend, Some("sk-env".into())).as_deref(),
            Some("sk-env")
        );
        // Deleting a missing key is idempotent.
        delete_api_key_with(&backend).unwrap();
    }

    #[test]
    fn no_credential_resolves_to_none() {
        let backend = MemoryBackend::default();
        assert_eq!(
            credential_source_with(&backend, None).unwrap(),
            CredentialSource::None
        );
        assert_eq!(api_key_for_runtime_with(&backend, None), None);
    }
}
