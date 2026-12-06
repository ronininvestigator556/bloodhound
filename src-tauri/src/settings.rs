//! What the owner chooses in Settings: which writer writes Briefings, and
//! which model each writer uses.

use crate::briefing::{anthropic, ollama};
use crate::store::Store;
use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

const WRITER: &str = "briefing_writer";
const LOCAL_MODEL: &str = "local_model";
const PAID_MODEL: &str = "paid_model";
const PAID_KEY_KEPT: &str = "paid_key_kept";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WriterChoice {
    /// A model Ollama runs on this computer. The default: nothing leaves the machine.
    Local,
    /// A Claude model over Anthropic's API.
    Paid,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub writer: WriterChoice,
    pub local_model: String,
    pub paid_model: String,
    /// Whether an API key is in the keychain. Kept here so that showing
    /// Settings does not have to open the keychain to find out.
    pub paid_key_kept: bool,
}

impl Settings {
    pub fn load(store: &Store) -> Result<Self> {
        let paid_model = store.setting(PAID_MODEL)?.filter(|id| anthropic::model(id).is_some());
        let paid_key_kept = store.setting(PAID_KEY_KEPT)?.as_deref() == Some("yes");
        let wants_paid = store.setting(WRITER)?.as_deref() == Some("paid");
        Ok(Self {
            // Without a key the paid writer cannot write, whatever was chosen.
            writer: if wants_paid && paid_key_kept { WriterChoice::Paid } else { WriterChoice::Local },
            local_model: store.setting(LOCAL_MODEL)?.unwrap_or_else(|| ollama::DEFAULT_MODEL.to_string()),
            paid_model: paid_model.unwrap_or_else(|| anthropic::MODELS[0].id.to_string()),
            paid_key_kept,
        })
    }
}

/// Records the choice of writer and models.
pub fn choose(store: &Store, writer: WriterChoice, local_model: &str, paid_model: &str) -> Result<()> {
    let local_model = local_model.trim();
    if local_model.is_empty() {
        bail!("name the model Ollama should use");
    }
    if anthropic::model(paid_model).is_none() {
        bail!("{paid_model} is not a model the paid writer can use");
    }
    if writer == WriterChoice::Paid && !Settings::load(store)?.paid_key_kept {
        bail!("the paid writer needs an API key first");
    }
    store.set_setting(WRITER, if writer == WriterChoice::Paid { "paid" } else { "local" })?;
    store.set_setting(LOCAL_MODEL, local_model)?;
    store.set_setting(PAID_MODEL, paid_model)
}

/// Records whether the keychain holds an API key. Forgetting the key puts
/// the local writer back in charge.
pub fn set_key_kept(store: &Store, kept: bool) -> Result<()> {
    store.set_setting(PAID_KEY_KEPT, if kept { "yes" } else { "no" })?;
    if !kept {
        store.set_setting(WRITER, "local")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn briefings_are_written_on_this_computer_until_the_owner_chooses_otherwise() {
        let store = Store::in_memory().unwrap();
        let settings = Settings::load(&store).unwrap();
        assert_eq!(settings.writer, WriterChoice::Local);
        assert_eq!(settings.local_model, ollama::DEFAULT_MODEL);
        assert!(!settings.paid_key_kept);
    }

    #[test]
    fn the_paid_writer_cannot_be_chosen_without_a_key() {
        let store = Store::in_memory().unwrap();
        let paid = anthropic::MODELS[1].id;
        assert!(choose(&store, WriterChoice::Paid, "qwen2.5:7b", paid).is_err());

        set_key_kept(&store, true).unwrap();
        choose(&store, WriterChoice::Paid, "gemma4:12b", paid).unwrap();
        let settings = Settings::load(&store).unwrap();
        assert_eq!(settings.writer, WriterChoice::Paid);
        assert_eq!(settings.local_model, "gemma4:12b");
        assert_eq!(settings.paid_model, paid);
    }

    #[test]
    fn forgetting_the_key_goes_back_to_the_local_writer() {
        let store = Store::in_memory().unwrap();
        set_key_kept(&store, true).unwrap();
        choose(&store, WriterChoice::Paid, "qwen2.5:7b", anthropic::MODELS[0].id).unwrap();
        set_key_kept(&store, false).unwrap();
        assert_eq!(Settings::load(&store).unwrap().writer, WriterChoice::Local);
    }

    #[test]
    fn a_model_the_paid_writer_does_not_know_is_refused() {
        let store = Store::in_memory().unwrap();
        assert!(choose(&store, WriterChoice::Local, "qwen2.5:7b", "some-other-model").is_err());
        assert!(choose(&store, WriterChoice::Local, "  ", anthropic::MODELS[0].id).is_err());
    }
}
