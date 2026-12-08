//! System keyring entries for the signed-in session and saved accounts.
//! Legacy publishing-key entries remain accessible for older clients.

use crate::{Error, Result};

/// The keyring's error type (keyring-core's on every platform).
pub(crate) type KeyringError = keyring::Error;

/// Android and iOS: the `keyring` crate has no store here (its `Entry::new` answers
/// NoDefaultStore), so entries go through keyring-core with
/// android-native-keyring-store: secrets in a SharedPreferences file of the
/// app's own, encrypted with a key the Android Keystore holds. The store is
/// installed as keyring-core's default on first use; it needs the
/// application context ndk-context carries, which android-activity sets
/// before `android_main`.
#[cfg(any(target_os = "android", target_os = "ios"))]
mod keyring {
    pub use keyring_core::Error;

    #[cfg(target_os = "android")]
    pub struct Entry(keyring_core::Entry);
    #[cfg(target_os = "ios")]
    pub struct Entry {
        inner: Option<keyring_core::Entry>,
        file: std::path::PathBuf,
    }

    fn init() -> keyring_core::Result<()> {
        static STORE: std::sync::OnceLock<std::result::Result<(), String>> = std::sync::OnceLock::new();
        let r = STORE.get_or_init(|| {
            #[cfg(target_os = "android")]
            let store = android_native_keyring_store::Store::new();
            // iOS: the data-protection keychain (the only Apple store iOS
            // has), under the app's own access group.
            #[cfg(target_os = "ios")]
            let store = apple_native_keyring_store::protected::Store::new();
            store
                .map(|store| keyring_core::set_default_store(store))
                .map_err(|e| e.to_string())
        });
        match r {
            Ok(()) => Ok(()),
            Err(e) => Err(Error::Invalid(if cfg!(target_os = "ios") { "iOS keychain" } else { "Android keystore" }.to_string(), e.clone())),
        }
    }

    #[cfg(target_os = "android")]
    impl Entry {
        pub fn new(service: &str, user: &str) -> keyring_core::Result<Self> {
            init()?;
            keyring_core::Entry::new(service, user).map(Self)
        }

        pub fn get_secret(&self) -> keyring_core::Result<Vec<u8>> {
            self.0.get_secret()
        }

        pub fn set_secret(&self, secret: &[u8]) -> keyring_core::Result<()> {
            self.0.set_secret(secret)
        }

        pub fn get_password(&self) -> keyring_core::Result<String> {
            self.0.get_password()
        }

        pub fn set_password(&self, password: &str) -> keyring_core::Result<()> {
            self.0.set_password(password)
        }

        pub fn delete_credential(&self) -> keyring_core::Result<()> {
            self.0.delete_credential()
        }
    }

    /// iOS: the keychain, and a file in the app's own sandbox when the
    /// keychain refuses. A sideloaded app is often signed without the
    /// keychain entitlement (errSecMissingEntitlement), which left the
    /// sign-in with nowhere to keep the session. The file is readable only
    /// by this app (iOS sandbox, data protection while locked).
    #[cfg(target_os = "ios")]
    impl Entry {
        pub fn new(service: &str, user: &str) -> keyring_core::Result<Self> {
            let file = file_path(service, user);
            let inner = init().and_then(|_| keyring_core::Entry::new(service, user)).ok();
            Ok(Self { inner, file })
        }

        pub fn get_secret(&self) -> keyring_core::Result<Vec<u8>> {
            match self.inner.as_ref().map(|e| e.get_secret()) {
                Some(Ok(v)) => Ok(v),
                _ => std::fs::read(&self.file).map_err(|_| Error::NoEntry),
            }
        }

        pub fn set_secret(&self, secret: &[u8]) -> keyring_core::Result<()> {
            if let Some(Ok(())) = self.inner.as_ref().map(|e| e.set_secret(secret)) {
                let _ = std::fs::remove_file(&self.file);
                return Ok(());
            }
            if let Some(dir) = self.file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            std::fs::write(&self.file, secret).map_err(|e| Error::PlatformFailure(Box::new(e)))?;
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&self.file, std::fs::Permissions::from_mode(0o600));
            Ok(())
        }

        pub fn get_password(&self) -> keyring_core::Result<String> {
            let v = self.get_secret()?;
            String::from_utf8(v).map_err(|e| Error::BadEncoding(e.into_bytes()))
        }

        pub fn set_password(&self, password: &str) -> keyring_core::Result<()> {
            self.set_secret(password.as_bytes())
        }

        pub fn delete_credential(&self) -> keyring_core::Result<()> {
            let k = self.inner.as_ref().map(|e| e.delete_credential());
            let f = std::fs::remove_file(&self.file);
            match (k, f) {
                (Some(Ok(())), _) | (_, Ok(())) => Ok(()),
                _ => Err(Error::NoEntry),
            }
        }
    }

    #[cfg(target_os = "ios")]
    fn file_path(service: &str, user: &str) -> std::path::PathBuf {
        let safe = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect::<String>();
        dirs::config_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("rustudio")
            .join("secrets")
            .join(format!("{}-{}", safe(service), safe(user)))
    }
}

const SERVICE: &str = "rustudio";
const API_KEY_USER: &str = "roblox-open-cloud-api-key";
/// Left behind by OAuth sign-in before the cookie session; removed on sight.
const OLD_OAUTH_USER: &str = "roblox-oauth-tokens";

fn entry(user: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, user)
        .map_err(|e| Error(format!("system keyring unavailable: {e}")))
}

/// The secret stored for `user` under service `rustudio`, if any. Raw
/// bytes, so Windows (which stores a password as UTF-16) fits twice as much.
#[cfg(not(test))]
pub(crate) fn load(user: &str) -> Result<Option<Vec<u8>>> {
    match entry(user)?.get_secret() {
        Ok(v) => Ok(Some(v)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[cfg(not(test))]
pub(crate) fn save(user: &str, secret: &[u8]) -> Result<()> {
    entry(user)?.set_secret(secret)?;
    Ok(())
}

#[cfg(not(test))]
pub(crate) fn delete(user: &str) -> Result<()> {
    match entry(user)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
thread_local! {
    /// Tests keep the entries in memory (per test thread) instead of the
    /// person's keyring.
    static MEMORY: std::cell::RefCell<std::collections::HashMap<String, Vec<u8>>> =
        Default::default();
}

#[cfg(test)]
pub(crate) fn load(user: &str) -> Result<Option<Vec<u8>>> {
    Ok(MEMORY.with(|m| m.borrow().get(user).cloned()))
}

#[cfg(test)]
pub(crate) fn save(user: &str, secret: &[u8]) -> Result<()> {
    MEMORY.with(|m| m.borrow_mut().insert(user.to_string(), secret.to_vec()));
    Ok(())
}

#[cfg(test)]
pub(crate) fn delete(user: &str) -> Result<()> {
    MEMORY.with(|m| m.borrow_mut().remove(user));
    Ok(())
}

pub struct PublishKeyStore;

impl PublishKeyStore {
    fn entry(user: &str) -> Result<keyring::Entry> {
        entry(user)
    }

    pub fn save(key: &str) -> Result<()> {
        Self::entry(API_KEY_USER)?.set_password(key.trim())?;
        Ok(())
    }

    /// The saved publishing key, if any.
    pub fn load() -> Result<Option<String>> {
        match Self::entry(API_KEY_USER)?.get_password() {
            Ok(s) => Ok(Some(s).filter(|k| !k.trim().is_empty())),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn clear() -> Result<()> {
        match Self::entry(API_KEY_USER)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    /// Deletes the OAuth tokens an older rustudio saved.
    pub fn forget_oauth_tokens() {
        if let Ok(e) = Self::entry(OLD_OAUTH_USER) {
            let _ = e.delete_credential();
        }
    }
}
