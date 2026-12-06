//! The paid Briefing writer's API key. It is kept in the operating
//! system's keychain and nowhere else: not in the database, not in a file,
//! and never handed back to the interface.

use anyhow::{Context, Result};
use keyring::{Entry, Error};

/// The app's identifier, so the keychain shows whose key this is.
const SERVICE: &str = "app.bloodhound.desktop";
const NAME: &str = "Anthropic API key";

fn entry() -> Result<Entry> {
    Entry::new(SERVICE, NAME).context("could not reach this computer's keychain")
}

/// Keeps the key, in place of any kept before.
pub fn keep(key: &str) -> Result<()> {
    entry()?.set_password(key).context("the keychain would not keep the key")
}

/// The key, if one is kept. The operating system may ask the user first.
pub fn kept() -> Result<Option<String>> {
    match entry()?.get_password() {
        Ok(key) => Ok(Some(key)),
        Err(Error::NoEntry) => Ok(None),
        Err(error) => Err(error).context("the keychain would not give the key"),
    }
}

pub fn forget() -> Result<()> {
    match entry()?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(error) => Err(error).context("the keychain would not forget the key"),
    }
}
