//! Credentials in the OS keyring. `Memory` exists for tests and the UI bridge.
use anyhow::{Context, Result};
use std::{collections::HashMap, sync::Mutex};

pub enum Secrets {
    Keyring(Mutex<HashMap<String, Option<String>>>),
    Memory(Mutex<HashMap<String, String>>),
}

impl Secrets {
    pub fn keyring() -> Self {
        Self::Keyring(Default::default())
    }
    pub fn memory() -> Self {
        Self::Memory(Default::default())
    }
    pub fn get(&self, name: &str) -> Result<Option<String>> {
        match self {
            Self::Memory(m) => Ok(m.lock().unwrap().get(name).cloned()),
            Self::Keyring(cache) => {
                if let Some(v) = cache.lock().unwrap().get(name) {
                    return Ok(v.clone());
                }
                let v = match entry(name)?.get_password() {
                    Ok(v) => Some(v),
                    Err(keyring::Error::NoEntry) => None,
                    Err(e) => return Err(e).context("reading the system keyring"),
                };
                cache.lock().unwrap().insert(name.into(), v.clone());
                Ok(v)
            }
        }
    }
    pub fn require(&self, name: &str) -> Result<String> {
        self.get(name)?.with_context(|| format!("no credential stored for {name}; add it in Settings"))
    }
    /// An empty value removes the credential.
    pub fn set(&self, name: &str, value: &str) -> Result<()> {
        match self {
            Self::Memory(m) => {
                if value.is_empty() {
                    m.lock().unwrap().remove(name);
                } else {
                    m.lock().unwrap().insert(name.into(), value.into());
                }
            }
            Self::Keyring(cache) => {
                if value.is_empty() {
                    match entry(name)?.delete_credential() {
                        Ok(()) | Err(keyring::Error::NoEntry) => {}
                        Err(e) => return Err(e).context("removing from the system keyring"),
                    }
                } else {
                    entry(name)?.set_password(value).context("writing to the system keyring")?;
                }
                cache.lock().unwrap().insert(name.into(), (!value.is_empty()).then(|| value.into()));
            }
        }
        Ok(())
    }
}

fn entry(name: &str) -> Result<keyring::Entry> {
    keyring::Entry::new("velatura", name).context("opening the system keyring")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes one dummy entry to the real keyring and removes it again. The system may ask to unlock it.
    #[test]
    #[ignore]
    fn system_keyring() {
        Secrets::keyring().set("selftest", "dummy").unwrap();
        assert_eq!(Secrets::keyring().get("selftest").unwrap().as_deref(), Some("dummy"));
        Secrets::keyring().set("selftest", "").unwrap();
        assert_eq!(Secrets::keyring().get("selftest").unwrap(), None);
    }
}
