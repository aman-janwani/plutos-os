//! Where API keys live. Keys never come from config files.

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, thiserror::Error)]
#[error("I couldn't save that securely: {0}")]
pub struct SecretError(pub String);

/// What [`SecretStore::read`] gives for a record that isn't text: this, then
/// the record's bytes in hex. It is kept as it is, and fails any parse.
pub const NOT_TEXT: &str = "not-text:";

/// A record's bytes as text: itself when it is UTF-8, else [`NOT_TEXT`] and
/// its bytes in hex, so nothing about it is lost.
pub fn text_or_hex(bytes: Vec<u8>) -> String {
    match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(e) => {
            let hex: String = e.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
            format!("{NOT_TEXT}{hex}")
        }
    }
}

pub trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> Option<String>;
    /// Like `get`, but tells "nothing is saved under that name" (`Ok(None)`)
    /// from "I couldn't ask the keyring" (`Err`), so a caller that would
    /// start afresh on `None` doesn't do it just because the keyring didn't
    /// answer. A record that isn't text comes back as [`NOT_TEXT`] and its
    /// bytes in hex, not as an error, so it can be kept and replaced. A store that can't tell the two apart reports `get`'s answer.
    fn read(&self, name: &str) -> Result<Option<String>, SecretError> {
        Ok(self.get(name))
    }
    fn set(&self, name: &str, value: &str) -> Result<(), SecretError>;
}

/// Keeps secrets in memory only. For tests.
#[derive(Default)]
pub struct MemoryStore {
    items: Mutex<HashMap<String, String>>,
}

impl SecretStore for MemoryStore {
    fn get(&self, name: &str) -> Option<String> {
        self.items.lock().unwrap().get(name).cloned()
    }
    fn set(&self, name: &str, value: &str) -> Result<(), SecretError> {
        self.items
            .lock()
            .unwrap()
            .insert(name.to_string(), value.to_string());
        Ok(())
    }
}

/// The system keyring, through the Secret Service on D-Bus.
#[cfg(target_os = "linux")]
pub struct KeyringStore;

#[cfg(target_os = "linux")]
impl KeyringStore {
    fn attrs(name: &str) -> std::collections::HashMap<&str, &str> {
        std::collections::HashMap::from([("application", "pikko"), ("name", name)])
    }
}

#[cfg(target_os = "linux")]
impl SecretStore for KeyringStore {
    fn read(&self, name: &str) -> Result<Option<String>, SecretError> {
        use secret_service::{EncryptionType, blocking::SecretService};
        let err = |e: secret_service::Error| SecretError(e.to_string());
        let ss = SecretService::connect(EncryptionType::Dh).map_err(err)?;
        let found = ss.search_items(Self::attrs(name)).map_err(err)?;
        let Some(item) = found.unlocked.first().or(found.locked.first()) else {
            return Ok(None);
        };
        if item.is_locked().map_err(err)? {
            item.unlock().map_err(err)?;
        }
        let bytes = item.get_secret().map_err(err)?;
        Ok(Some(text_or_hex(bytes)))
    }

    fn get(&self, name: &str) -> Option<String> {
        use secret_service::{EncryptionType, blocking::SecretService};
        let ss = SecretService::connect(EncryptionType::Dh).ok()?;
        let found = ss.search_items(Self::attrs(name)).ok()?;
        let item = found.unlocked.first().or(found.locked.first())?;
        if item.is_locked().ok()? {
            item.unlock().ok()?;
        }
        String::from_utf8(item.get_secret().ok()?).ok()
    }

    fn set(&self, name: &str, value: &str) -> Result<(), SecretError> {
        use secret_service::{EncryptionType, blocking::SecretService};
        let err = |e: secret_service::Error| SecretError(e.to_string());
        let ss = SecretService::connect(EncryptionType::Dh).map_err(err)?;
        let collection = ss.get_default_collection().map_err(err)?;
        collection.unlock().map_err(err)?;
        collection
            .create_item(
                &format!("Pikko: {name}"),
                Self::attrs(name),
                value.as_bytes(),
                true,
                "text/plain",
            )
            .map_err(err)?;
        Ok(())
    }
}

/// The login Keychain on macOS: service `pikko`, account = the secret's name.
#[cfg(target_os = "macos")]
pub struct MacKeychainStore;

#[cfg(target_os = "macos")]
const KEYCHAIN_SERVICE: &str = "pikko";

#[cfg(target_os = "macos")]
impl MacKeychainStore {
    /// Removes a stored secret. A missing one is fine.
    pub fn delete(name: &str) {
        let _ = security_framework::passwords::delete_generic_password(KEYCHAIN_SERVICE, name);
    }
}

#[cfg(target_os = "macos")]
impl SecretStore for MacKeychainStore {
    fn read(&self, name: &str) -> Result<Option<String>, SecretError> {
        /// errSecItemNotFound: nothing is saved under that name.
        const NOT_FOUND: i32 = -25300;
        match security_framework::passwords::get_generic_password(KEYCHAIN_SERVICE, name) {
            Ok(bytes) => Ok(Some(text_or_hex(bytes))),
            Err(e) if e.code() == NOT_FOUND => Ok(None),
            Err(e) => Err(SecretError(e.to_string())),
        }
    }

    fn get(&self, name: &str) -> Option<String> {
        let bytes =
            security_framework::passwords::get_generic_password(KEYCHAIN_SERVICE, name).ok()?;
        String::from_utf8(bytes).ok()
    }

    fn set(&self, name: &str, value: &str) -> Result<(), SecretError> {
        security_framework::passwords::set_generic_password(
            KEYCHAIN_SERVICE,
            name,
            value.as_bytes(),
        )
        .map_err(|e| SecretError(e.to_string()))
    }
}
