//! The default Briefing writer: a model run by Ollama on the user's own
//! computer. Nothing leaves the machine (see `docs/adr/0002`).

use super::{Job, Writer};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::time::Duration;

const URL: &str = "http://localhost:11434";
/// Small enough to leave a computer with 16 GB of memory room to work.
/// `gemma4:12b` writes fuller and better-cited Briefings in about the same
/// time (compared on 2026-12-06 over the same three Stories), but holds
/// about 9 GB while it writes and for ten minutes after: on the owner's
/// Mac that left 9% of memory free and 14 GB in swap, against 72% free
/// with no model loaded. It is offered in Settings, not made the default.
pub const DEFAULT_MODEL: &str = "qwen2.5:7b";
/// Room for a dozen Articles' notes. Kept the same for every job, because
/// Ollama loads the model afresh when this changes.
const CONTEXT_TOKENS: u32 = 8192;
/// An answer longer than this has run away.
const MAX_ANSWER_TOKENS: u32 = 1500;
/// A small model on a laptop can take minutes over one job.
const TIMEOUT: Duration = Duration::from_secs(300);

pub struct Ollama {
    client: reqwest::Client,
    url: String,
    model: String,
}

impl Ollama {
    /// The model Ollama runs on this computer.
    pub fn local(model: &str) -> Result<Self> {
        // Never through a proxy: the model is on this machine.
        let client = reqwest::Client::builder().timeout(TIMEOUT).no_proxy().build()?;
        Ok(Self { client, url: URL.to_string(), model: model.to_string() })
    }
}

/// A model Ollama has on this computer.
#[derive(Debug, Clone, serde::Serialize)]
pub struct LocalModel {
    pub name: String,
    /// The size of the model's file, which is about the memory it holds while it writes.
    pub gigabytes: f32,
}

/// The models Ollama has on this computer, by name. An error means Ollama
/// is not running.
pub async fn models() -> Result<Vec<LocalModel>> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(3)).no_proxy().build()?;
    let body = client.get(format!("{URL}/api/tags")).send().await?.bytes().await?;
    let answer: Value = serde_json::from_slice(&body)?;
    let mut models: Vec<LocalModel> = answer["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let gigabytes = model["size"].as_f64().unwrap_or(0.0) / 1e9;
            Some(LocalModel { name: model["name"].as_str()?.to_string(), gigabytes: gigabytes as f32 })
        })
        .collect();
    models.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(models)
}

impl Writer for Ollama {
    fn name(&self) -> String {
        format!("{} on this computer", self.model)
    }

    async fn answer(&self, job: &Job) -> Result<Value> {
        let request = json!({
            "model": self.model,
            "stream": false,
            // A model that can think aloud first would spend minutes and
            // most of its answer on it. Models that cannot ignore this.
            "think": false,
            // Ollama holds the answer to this JSON shape.
            "format": job.shape,
            "keep_alive": "10m",
            "options": { "num_ctx": CONTEXT_TOKENS, "num_predict": MAX_ANSWER_TOKENS, "temperature": 0 },
            "messages": [
                { "role": "system", "content": job.instructions },
                { "role": "user", "content": job.material },
            ],
        });
        let response = self
            .client
            .post(format!("{}/api/chat", self.url))
            .header("Content-Type", "application/json")
            .body(serde_json::to_vec(&request)?)
            .send()
            .await
            .map_err(|error| {
                if error.is_connect() {
                    anyhow!("Ollama is not running on this computer. Start Ollama, then write the Briefing again.")
                } else if error.is_timeout() {
                    anyhow!("The model took too long to answer.")
                } else {
                    anyhow!("Could not reach Ollama: {error}")
                }
            })?;
        let status = response.status();
        let body = response.bytes().await.context("Ollama's answer was cut short")?;
        let answer: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
        if !status.is_success() {
            let reason = answer["error"].as_str().unwrap_or("no reason given");
            if status.as_u16() == 404 || reason.contains("not found") {
                bail!(
                    "Ollama has no model named {model}. Run \"ollama pull {model}\" in a terminal, then write the Briefing again.",
                    model = self.model
                );
            }
            bail!("Ollama answered {status}: {reason}");
        }
        let content = answer["message"]["content"].as_str().context("Ollama's answer held no text")?;
        serde_json::from_str(content).context("The model's answer was cut short. Write the Briefing again.")
    }
}
