use crate::error::GoogleError;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub const KEYRING_SERVICE: &str = "dev.rustymail.desktop";

pub trait TokenStore: Send + Sync {
    fn get_refresh_token(&self, email: &str) -> Result<Option<String>, GoogleError>;
    fn set_refresh_token(&self, email: &str, refresh_token: &str) -> Result<(), GoogleError>;
    fn delete_refresh_token(&self, email: &str) -> Result<(), GoogleError>;
}

/// OS credential store implementation (Secret Service / libsecret on Linux, Keychain on macOS,
/// Credential Manager on Windows).
#[derive(Debug, Default, Clone)]
pub struct KeyringTokenStore;

impl KeyringTokenStore {
    fn entry(email: &str) -> Result<keyring::Entry, GoogleError> {
        let key = format!("gmail:{}", email.trim().to_lowercase());
        keyring::Entry::new(KEYRING_SERVICE, &key)
            .map_err(|e| GoogleError::TokenStore(e.to_string()))
    }
}

impl TokenStore for KeyringTokenStore {
    fn get_refresh_token(&self, email: &str) -> Result<Option<String>, GoogleError> {
        let entry = Self::entry(email)?;
        match entry.get_password() {
            Ok(token) if !token.trim().is_empty() => Ok(Some(token)),
            Ok(_) => Ok(None),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(GoogleError::TokenStore(e.to_string())),
        }
    }

    fn set_refresh_token(&self, email: &str, refresh_token: &str) -> Result<(), GoogleError> {
        let entry = Self::entry(email)?;
        entry
            .set_password(refresh_token)
            .map_err(|e| GoogleError::TokenStore(e.to_string()))
    }

    fn delete_refresh_token(&self, email: &str) -> Result<(), GoogleError> {
        let entry = Self::entry(email)?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(GoogleError::TokenStore(e.to_string())),
        }
    }
}

/// In-memory token store intended exclusively for automated tests.
#[derive(Debug, Default, Clone)]
pub struct InMemoryTokenStore {
    tokens: Arc<Mutex<HashMap<String, String>>>,
}

impl InMemoryTokenStore {
    pub fn new() -> Self {
        Self::default()
    }
}

impl TokenStore for InMemoryTokenStore {
    fn get_refresh_token(&self, email: &str) -> Result<Option<String>, GoogleError> {
        let map = self
            .tokens
            .lock()
            .map_err(|_| GoogleError::TokenStore("lock poisoned".into()))?;
        Ok(map.get(&email.trim().to_lowercase()).cloned())
    }

    fn set_refresh_token(&self, email: &str, refresh_token: &str) -> Result<(), GoogleError> {
        let mut map = self
            .tokens
            .lock()
            .map_err(|_| GoogleError::TokenStore("lock poisoned".into()))?;
        map.insert(email.trim().to_lowercase(), refresh_token.to_string());
        Ok(())
    }

    fn delete_refresh_token(&self, email: &str) -> Result<(), GoogleError> {
        let mut map = self
            .tokens
            .lock()
            .map_err(|_| GoogleError::TokenStore("lock poisoned".into()))?;
        map.remove(&email.trim().to_lowercase());
        Ok(())
    }
}
