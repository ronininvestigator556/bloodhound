//! The paid Briefing writer: a Claude model reached over Anthropic's API.
//! Chosen in Settings, never the default: the text of the Articles a
//! Briefing is written from leaves this computer (see `docs/adr/0002`).

use super::{Job, Writer};
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Map, Value, json};
use std::time::Duration;

const URL: &str = "https://api.anthropic.com";
const API_VERSION: &str = "2026-10-21";
/// Lets the service hand a request one model declines to another.
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Room for the model's thinking as well as its answer.
const MAX_TOKENS: u32 = 16_000;
const TIMEOUT: Duration = Duration::from_secs(300);
/// A busy or briefly failing service is asked again this many times.
const RETRIES: u32 = 2;
/// The service takes several requests at once, so Articles are read side by side.
const AT_ONCE: usize = 4;

/// A model the paid writer can use.
pub struct Model {
    pub id: &'static str,
    pub name: &'static str,
    /// Whether the service can pass a declined request to another model.
    fallback: bool,
}

/// The models offered in Settings, the first being the one used unless another is chosen.
pub const MODELS: [Model; 3] = [
    Model { id: "claude-opus-5-5", name: "Claude Opus 5.5", fallback: true },
    Model { id: "claude-sonnet-5-5", name: "Claude Sonnet 5.5", fallback: true },
    Model { id: "claude-haiku-5-5", name: "Claude Haiku 5.5", fallback: false },
];

pub fn model(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|model| model.id == id)
}

pub struct Claude {
    client: reqwest::Client,
    url: String,
    key: String,
    model: &'static Model,
}

impl Claude {
    pub fn new(model: &'static Model, key: String) -> Result<Self> {
        Self::at(URL, model, key)
    }

    fn at(url: &str, model: &'static Model, key: String) -> Result<Self> {
        let client = reqwest::Client::builder().timeout(TIMEOUT).build()?;
        Ok(Self { client, url: url.to_string(), key, model })
    }

    fn request(&self, job: &Job) -> Value {
        let mut request = json!({
            "model": self.model.id,
            "max_tokens": MAX_TOKENS,
            "system": job.instructions,
            "messages": [{ "role": "user", "content": job.material }],
            "output_config": {
                "effort": "medium",
                // The service holds the answer to this JSON shape.
                "format": { "type": "json_schema", "schema": strict(&job.shape) },
            },
        });
        if self.model.fallback {
            request["fallbacks"] = json!("default");
        }
        request
    }

    async fn send(&self, body: &[u8]) -> Result<(u16, Value, Option<u64>)> {
        let mut request = self
            .client
            .post(format!("{}/v1/messages", self.url))
            .header("Content-Type", "application/json")
            .header("x-api-key", &self.key)
            .header("anthropic-version", API_VERSION);
        if self.model.fallback {
            request = request.header("anthropic-beta", FALLBACK_BETA);
        }
        let response = request.body(body.to_vec()).send().await.map_err(|error| {
            if error.is_timeout() {
                anyhow!("{} took too long to answer.", self.model.name)
            } else {
                anyhow!("Could not reach Anthropic. Check the internet connection, then write the Briefing again.")
            }
        })?;
        let status = response.status().as_u16();
        let wait = response.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
        let body = response.bytes().await.context("Anthropic's answer was cut short")?;
        Ok((status, serde_json::from_slice(&body).unwrap_or(Value::Null), wait))
    }
}

/// The shape as Anthropic's API takes it: every object closed and all of
/// its fields required, and no limits on lengths, which it does not accept.
/// What the limits asked for is enforced on the answer in `briefing/mod.rs`.
fn strict(shape: &Value) -> Value {
    match shape {
        Value::Object(fields) => {
            let mut out = Map::new();
            for (name, value) in fields {
                if matches!(name.as_str(), "minItems" | "maxItems" | "minLength" | "maxLength" | "minimum" | "maximum")
                {
                    continue;
                }
                out.insert(name.clone(), strict(value));
            }
            if let Some(Value::Object(properties)) = fields.get("properties") {
                out.insert("required".to_string(), properties.keys().cloned().map(Value::String).collect());
                out.insert("additionalProperties".to_string(), Value::Bool(false));
            }
            Value::Object(out)
        }
        Value::Array(items) => items.iter().map(strict).collect(),
        other => other.clone(),
    }
}

impl Writer for Claude {
    fn name(&self) -> String {
        self.model.name.to_string()
    }

    fn at_once(&self) -> usize {
        AT_ONCE
    }

    async fn answer(&self, job: &Job) -> Result<Value> {
        let body = serde_json::to_vec(&self.request(job))?;
        let mut tries = 0;
        let (status, answer) = loop {
            let (status, answer, wait) = self.send(&body).await?;
            let busy = status == 429 || status >= 500;
            if !busy || tries == RETRIES {
                break (status, answer);
            }
            tries += 1;
            tokio::time::sleep(Duration::from_secs(wait.unwrap_or(2 * u64::from(tries)).min(30))).await;
        };

        if status != 200 {
            let reason = answer["error"]["message"].as_str().unwrap_or("no reason given");
            match status {
                401 => bail!("Anthropic did not accept the API key. Enter it again in Settings."),
                402 => bail!("Anthropic's billing refused the request: {reason}"),
                403 => bail!("This API key is not allowed to use {}: {reason}", self.model.name),
                404 => bail!("{} is not available to this API key. Choose another model in Settings.", self.model.name),
                429 => bail!("Anthropic is limiting requests from this API key. Wait a minute, then write the Briefing again."),
                500.. => bail!("Anthropic's service is having trouble. Write the Briefing again in a minute."),
                _ => bail!("Anthropic answered {status}: {reason}"),
            }
        }
        match answer["stop_reason"].as_str() {
            Some("refusal") => bail!("{} declined to write about this Story.", self.model.name),
            Some("max_tokens") => bail!("The model's answer was cut short. Write the Briefing again."),
            _ => {}
        }
        let text = answer["content"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|block| block["type"] == "text")
            .and_then(|block| block["text"].as_str())
            .context("Anthropic's answer held no text")?;
        serde_json::from_str(text).context("The model's answer was not in the shape asked for. Write the Briefing again.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// A stand-in for the service: answers each request in turn with the
    /// next of `answers` and keeps what it was sent.
    async fn service(answers: Vec<(u16, Value)>) -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = seen.clone();
        tokio::spawn(async move {
            for (status, answer) in answers {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut received = Vec::new();
                let (head, body) = loop {
                    let mut chunk = [0u8; 4096];
                    let count = socket.read(&mut chunk).await.unwrap();
                    received.extend_from_slice(&chunk[..count]);
                    let text = String::from_utf8_lossy(&received).to_string();
                    let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                    let head = head.to_lowercase();
                    let length: usize = head
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .map_or(0, |length| length.trim().parse().unwrap());
                    if body.len() >= length {
                        break (head, body.to_string());
                    }
                };
                kept.lock().unwrap().push((head, serde_json::from_str(&body).unwrap()));
                let body = answer.to_string();
                let reply = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nRetry-After: 0\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(reply.as_bytes()).await.unwrap();
            }
        });
        (url, seen)
    }

    fn job() -> Job {
        Job {
            instructions: "Note what the Article reports.",
            material: "Headline: A thing happened".to_string(),
            shape: json!({
                "type": "object",
                "required": ["points"],
                "properties": {
                    "points": { "type": "array", "minItems": 1, "maxItems": 6, "items": {
                        "type": "object",
                        "properties": { "text": { "type": "string" }, "articles": { "type": "array", "items": { "type": "integer" } } },
                    }},
                },
            }),
        }
    }

    fn said(text: &str) -> Value {
        json!({ "stop_reason": "end_turn", "content": [{ "type": "thinking", "thinking": "" }, { "type": "text", "text": text }] })
    }

    #[tokio::test]
    async fn a_job_is_sent_with_the_key_and_a_closed_shape_and_the_answer_is_read() {
        let (url, seen) = service(vec![(200, said(r#"{"points":[{"text":"It happened.","articles":[1]}]}"#))]).await;
        let writer = Claude::at(&url, &MODELS[0], "a-test-key".to_string()).unwrap();
        let answer = writer.answer(&job()).await.unwrap();
        assert_eq!(answer["points"][0]["text"], "It happened.");

        let seen = seen.lock().unwrap();
        let (head, body) = &seen[0];
        assert!(head.contains("x-api-key: a-test-key"));
        assert!(head.contains("anthropic-version: 2026-10-21"));
        assert_eq!(body["model"], "claude-opus-5-5");
        assert_eq!(body["system"], "Note what the Article reports.");
        assert_eq!(body["messages"][0]["content"], "Headline: A thing happened");
        assert!(body.get("temperature").is_none(), "this API version refuses sampling settings");
        let shape = &body["output_config"]["format"]["schema"];
        assert_eq!(shape["additionalProperties"], false);
        let point = &shape["properties"]["points"]["items"];
        assert_eq!(point["additionalProperties"], false);
        assert_eq!(point["required"], json!(["text", "articles"]));
        assert!(shape["properties"]["points"].get("maxItems").is_none());
        // The words still come before the Articles they rest on.
        let fields: Vec<&String> = point["properties"].as_object().unwrap().keys().collect();
        assert_eq!(fields, ["text", "articles"]);
    }

    #[tokio::test]
    async fn a_busy_service_is_asked_again() {
        let busy = json!({ "type": "error", "error": { "type": "overloaded_error", "message": "Overloaded" } });
        let (url, seen) = service(vec![(529, busy), (200, said(r#"{"points":[]}"#))]).await;
        let writer = Claude::at(&url, &MODELS[2], "a-test-key".to_string()).unwrap();
        let answer = writer.answer(&job()).await.unwrap();
        assert_eq!(answer["points"], json!([]));
        assert_eq!(seen.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_refused_key_is_reported_in_plain_words() {
        let refused = json!({ "type": "error", "error": { "type": "authentication_error", "message": "invalid x-api-key" } });
        let (url, _) = service(vec![(401, refused)]).await;
        let writer = Claude::at(&url, &MODELS[0], "a-test-key".to_string()).unwrap();
        let error = writer.answer(&job()).await.unwrap_err().to_string();
        assert_eq!(error, "Anthropic did not accept the API key. Enter it again in Settings.");
    }

    #[tokio::test]
    async fn a_declined_story_is_not_mistaken_for_an_answer() {
        let declined = json!({ "stop_reason": "refusal", "content": [] });
        let (url, _) = service(vec![(200, declined)]).await;
        let writer = Claude::at(&url, &MODELS[0], "a-test-key".to_string()).unwrap();
        let error = writer.answer(&job()).await.unwrap_err().to_string();
        assert_eq!(error, "Claude Opus 5.5 declined to write about this Story.");
    }
}
