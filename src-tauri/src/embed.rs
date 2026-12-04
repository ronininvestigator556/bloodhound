//! The grouping model: turns an Article's headline and summary into a vector
//! such that Articles about the same event point nearly the same way.
//!
//! The model (bge-small-en-v1.5) ships inside the app and runs on the user's
//! machine. Nothing is downloaded at run time and no other service needs to
//! be running (see `docs/adr/0002`).

use anyhow::{Context, Result, anyhow};
use fastembed::{
    AutoDevicePolicy, InitOptionsUserDefined, Pooling, TextEmbedding, TokenizerFiles, UserDefinedEmbeddingModel,
};
use std::path::Path;

/// Headlines and summaries are short; longer input is cut here, in tokens.
const MAX_TOKENS: usize = 160;
const BATCH: usize = 32;

pub trait Embedder {
    fn embed(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>>;
}

/// The text the model reads for an Article.
pub fn article_text(headline: &str, summary: &str) -> String {
    if summary.is_empty() { headline.to_string() } else { format!("{headline}. {summary}") }
}

pub struct ModelEmbedder {
    model: TextEmbedding,
}

impl ModelEmbedder {
    /// Loads the model from `dir`, which holds the files fetched by
    /// `scripts/fetch-model.sh`.
    pub fn load(dir: &Path) -> Result<Self> {
        let read = |name: &str| {
            std::fs::read(dir.join(name)).with_context(|| {
                format!(
                    "the grouping model file {name} is missing from {}; run scripts/fetch-model.sh",
                    dir.display()
                )
            })
        };
        let tokenizer_files = TokenizerFiles {
            tokenizer_file: read("tokenizer.json")?,
            config_file: read("config.json")?,
            special_tokens_map_file: read("special_tokens_map.json")?,
            tokenizer_config_file: read("tokenizer_config.json")?,
        };
        let model = UserDefinedEmbeddingModel::new(read("model.onnx")?, tokenizer_files).with_pooling(Pooling::Cls);
        // Plain CPU on every platform: the model is small, and the same
        // arithmetic everywhere keeps grouping the same everywhere.
        let options = InitOptionsUserDefined::new().with_max_length(MAX_TOKENS).with_auto_device(AutoDevicePolicy::PreferCPU);
        let model = TextEmbedding::try_new_from_user_defined(model, options)
            .map_err(|error| anyhow!("could not start the grouping model: {error}"))?;
        Ok(Self { model })
    }
}

impl Embedder for ModelEmbedder {
    fn embed(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        self.model.embed(texts, Some(BATCH)).map_err(|error| anyhow!("the grouping model failed: {error}"))
    }
}
