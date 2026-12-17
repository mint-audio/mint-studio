use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::permissions::{PermissionDenied, Permissions};

const SERVICE: &str = "mint-studio";

#[derive(Debug, thiserror::Error)]
pub enum KeychainError {
    #[error("the OS keychain failed: {0}")]
    Store(String),
    #[error(transparent)]
    Denied(#[from] PermissionDenied),
}

/// Secret storage addressed by plugin id and slot name.
pub trait KeychainStore: Send + Sync {
    fn get(&self, plugin_id: &str, slot: &str) -> Result<Option<String>, KeychainError>;
    fn set(&self, plugin_id: &str, slot: &str, secret: &str) -> Result<(), KeychainError>;
    fn delete(&self, plugin_id: &str, slot: &str) -> Result<(), KeychainError>;
}

/// Windows Credential Manager, macOS Keychain or the Linux Secret Service.
#[derive(Debug, Default)]
pub struct OsKeychain;

impl OsKeychain {
    fn entry(plugin_id: &str, slot: &str) -> Result<keyring::Entry, KeychainError> {
        keyring::Entry::new(SERVICE, &format!("{plugin_id}/{slot}")).map_err(|e| KeychainError::Store(e.to_string()))
    }
}

impl KeychainStore for OsKeychain {
    fn get(&self, plugin_id: &str, slot: &str) -> Result<Option<String>, KeychainError> {
        match Self::entry(plugin_id, slot)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(KeychainError::Store(e.to_string())),
        }
    }

    fn set(&self, plugin_id: &str, slot: &str, secret: &str) -> Result<(), KeychainError> {
        Self::entry(plugin_id, slot)?.set_password(secret).map_err(|e| KeychainError::Store(e.to_string()))
    }

    fn delete(&self, plugin_id: &str, slot: &str) -> Result<(), KeychainError> {
        match Self::entry(plugin_id, slot)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(KeychainError::Store(e.to_string())),
        }
    }
}

/// Keeps secrets in process memory only; for tests and hosts without a keychain.
#[derive(Debug, Default)]
pub struct MemoryKeychain {
    secrets: Mutex<HashMap<(String, String), String>>,
}

impl KeychainStore for MemoryKeychain {
    fn get(&self, plugin_id: &str, slot: &str) -> Result<Option<String>, KeychainError> {
        Ok(self.secrets.lock().expect("keychain lock").get(&(plugin_id.to_owned(), slot.to_owned())).cloned())
    }

    fn set(&self, plugin_id: &str, slot: &str, secret: &str) -> Result<(), KeychainError> {
        self.secrets.lock().expect("keychain lock").insert((plugin_id.to_owned(), slot.to_owned()), secret.to_owned());
        Ok(())
    }

    fn delete(&self, plugin_id: &str, slot: &str) -> Result<(), KeychainError> {
        self.secrets.lock().expect("keychain lock").remove(&(plugin_id.to_owned(), slot.to_owned()));
        Ok(())
    }
}

/// One plugin's view of the keychain: only slots its manifest declares.
#[derive(Clone)]
pub struct PluginKeychain {
    store: Arc<dyn KeychainStore>,
    plugin_id: String,
    permissions: Arc<Permissions>,
}

impl PluginKeychain {
    pub fn new(store: Arc<dyn KeychainStore>, plugin_id: String, permissions: Arc<Permissions>) -> Self {
        PluginKeychain { store, plugin_id, permissions }
    }

    async fn run<T: Send + 'static>(&self, slot: &str, op: impl FnOnce(&dyn KeychainStore, &str, &str) -> Result<T, KeychainError> + Send + 'static) -> Result<T, KeychainError> {
        self.permissions.check_keychain_slot(slot)?;
        let (store, plugin_id, slot) = (self.store.clone(), self.plugin_id.clone(), slot.to_owned());
        tokio::task::spawn_blocking(move || op(store.as_ref(), &plugin_id, &slot))
            .await
            .map_err(|e| KeychainError::Store(e.to_string()))?
    }

    pub async fn get(&self, slot: &str) -> Result<Option<String>, KeychainError> {
        self.run(slot, |s, p, slot| s.get(p, slot)).await
    }

    pub async fn set(&self, slot: &str, secret: String) -> Result<(), KeychainError> {
        self.run(slot, move |s, p, slot| s.set(p, slot, &secret)).await
    }

    pub async fn delete(&self, slot: &str) -> Result<(), KeychainError> {
        self.run(slot, |s, p, slot| s.delete(p, slot)).await
    }
}
