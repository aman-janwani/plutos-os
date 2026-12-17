//! Where API keys live. Keys never come from config files.

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, thiserror::Error)]
#[error("I couldn't save that securely: {0}")]
pub struct SecretError(pub String);

pub trait SecretStore: Send + Sync {
    fn get(&self, name: &str) -> Option<String>;
    fn set(&self, name: &str, value: &str) -> Result<(), SecretError>;
    /// Whether there is a secret, and it isn't blank. A store that can tell
    /// without reading the secret does so; that one can't see a blank secret
    /// (see `KeychainService`).
    fn has(&self, name: &str) -> bool {
        self.get(name).is_some_and(|v| !v.trim().is_empty())
    }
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

/// The login Keychain on macOS: one service name, account = the secret's name.
#[cfg(target_os = "macos")]
pub struct KeychainService(String);

#[cfg(target_os = "macos")]
impl KeychainService {
    /// A service name of its own keeps a practice copy away from the real key.
    pub fn new(service: impl Into<String>) -> KeychainService {
        KeychainService(service.into())
    }

    /// Removes a stored secret. A missing one is fine.
    pub fn delete(&self, name: &str) {
        let _ = security_framework::passwords::delete_generic_password(&self.0, name);
    }
}

#[cfg(target_os = "macos")]
impl SecretStore for KeychainService {
    fn get(&self, name: &str) -> Option<String> {
        let bytes = security_framework::passwords::get_generic_password(&self.0, name).ok()?;
        String::from_utf8(bytes).ok()
    }

    fn set(&self, name: &str, value: &str) -> Result<(), SecretError> {
        security_framework::passwords::set_generic_password(&self.0, name, value.as_bytes())
            .map_err(|e| SecretError(e.to_string()))
    }

    /// Looks at the item's attributes only. macOS asks for permission when a
    /// program wants the secret itself, so this never makes it ask. A blank
    /// secret counts as one here; Plutos never saves a blank key.
    fn has(&self, name: &str) -> bool {
        use security_framework::item::{ItemClass, ItemSearchOptions};
        ItemSearchOptions::new()
            .class(ItemClass::generic_password())
            .service(&self.0)
            .account(name)
            .load_attributes(true)
            .search()
            .is_ok_and(|found| !found.is_empty())
    }
}

/// The real key's place in the login Keychain: the service `pikko`.
#[cfg(target_os = "macos")]
pub struct MacKeychainStore;

#[cfg(target_os = "macos")]
impl MacKeychainStore {
    fn service() -> KeychainService {
        KeychainService::new("pikko")
    }

    /// Removes a stored secret. A missing one is fine.
    pub fn delete(name: &str) {
        Self::service().delete(name);
    }
}

#[cfg(target_os = "macos")]
impl SecretStore for MacKeychainStore {
    fn get(&self, name: &str) -> Option<String> {
        Self::service().get(name)
    }

    fn set(&self, name: &str, value: &str) -> Result<(), SecretError> {
        Self::service().set(name, value)
    }

    fn has(&self, name: &str) -> bool {
        Self::service().has(name)
    }
}
