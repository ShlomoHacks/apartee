//! Minimal Messages client over raw HTTP, with server-sent-event streaming.
//! Used with the person's own Anthropic key; `openai.rs` speaks to everything else.

use std::time::Duration;

use anyhow::{anyhow, Result};
use futures_util::StreamExt;
use serde_json::Value;

pub const API_URL: &str = "https://api.anthropic.com/v1/messages";
pub const API_VERSION: &str = "2026-10-21";
pub const MODEL: &str = "claude-haiku-5-5";
/// The same model on OpenRouter, and its Messages endpoint (tests only: the eval).
#[cfg(test)]
pub const OPENROUTER_MODEL: &str = "anthropic/claude-haiku-5.5";
#[cfg(test)]
const OPENROUTER_URL: &str = "https://openrouter.ai/api/v1/messages";

/// For one-off requests nobody waits on live (a company profile, a checklist):
/// more time to connect and to write the answer than during a call.
/// Both clients are made once and shared (audit C.7): connections and their secure sessions
/// are reused, so an answer during a call doesn't open a new one each time.
pub fn patient_client() -> reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(15))
                .timeout(Duration::from_secs(120))
                .user_agent(concat!("Apartee/", env!("CARGO_PKG_VERSION")))
                .build()
                .expect("http client")
        })
        .clone()
}

pub fn http_client() -> reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT
        .get_or_init(|| {
            reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(30))
                .user_agent(concat!("Apartee/", env!("CARGO_PKG_VERSION")))
                .build()
                .expect("http client")
        })
        .clone()
}

/// The token usage the API reports is not read.
#[derive(Debug, Default)]
pub struct StreamOutcome {
    pub stop_reason: Option<String>,
    /// True when the caller stopped reading early.
    pub cancelled: bool,
}

/// What one SSE event means for us.
#[derive(Debug, PartialEq)]
pub enum SseEvent {
    Text(String),
    Delta { stop_reason: Option<String> },
    Error(String),
    Other,
}

/// Parse the `data:` payload of one SSE event.
pub fn parse_event(data: &str) -> SseEvent {
    let Ok(v) = serde_json::from_str::<Value>(data) else { return SseEvent::Other };
    match v.get("type").and_then(Value::as_str) {
        Some("content_block_delta") => {
            let d = &v["delta"];
            if d.get("type").and_then(Value::as_str) == Some("text_delta") {
                SseEvent::Text(d["text"].as_str().unwrap_or_default().to_string())
            } else {
                SseEvent::Other
            }
        }
        Some("message_delta") => SseEvent::Delta { stop_reason: v["delta"]["stop_reason"].as_str().map(String::from) },
        Some("error") => SseEvent::Error(
            v["error"]["message"].as_str().unwrap_or("unknown API error").to_string(),
        ),
        _ => SseEvent::Other,
    }
}

/// Split a growing SSE buffer into complete events' `data:` payloads.
/// Returns the payloads and leaves any incomplete tail in `buf`.
pub fn drain_events(buf: &mut String) -> Vec<String> {
    let mut out = Vec::new();
    while let Some(pos) = buf.find("\n\n") {
        let event: String = buf.drain(..pos + 2).collect();
        let data: Vec<&str> = event
            .lines()
            .filter_map(|l| l.strip_prefix("data:").map(str::trim_start))
            .collect();
        if !data.is_empty() {
            out.push(data.join("\n"));
        }
    }
    out
}

#[derive(Debug)]
pub enum ApiError {
    /// Refused (a wrong or revoked key): retrying won't help.
    Auth(String),
    /// Rate limit, overload, server error or network: worth one retry.
    Transient(String),
    Other(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Auth(m) => write!(f, "not allowed: {m}"),
            ApiError::Transient(m) | ApiError::Other(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for ApiError {}

/// Where a Messages request goes. `OpenRouter` is for the developer evals only.
#[derive(Clone, Copy)]
pub enum Target<'a> {
    ApiKey(&'a str),
    #[cfg(test)]
    OpenRouter(&'a str),
}

async fn open_stream(client: &reqwest::Client, target: Target<'_>, body: &Value) -> Result<reqwest::Response, ApiError> {
    let req = match target {
        Target::ApiKey(api_key) => client.post(API_URL).header("x-api-key", api_key),
        #[cfg(test)]
        Target::OpenRouter(key) => client.post(OPENROUTER_URL).bearer_auth(key).header("x-title", "Apartee eval"),
    };
    let resp = req
        .header("anthropic-version", API_VERSION)
        .header("content-type", "application/json")
        .body(body.to_string())
        .send()
        .await
        .map_err(|e| ApiError::Transient(format!("network: {e}")))?;
    let status = resp.status();
    if status.is_success() {
        return Ok(resp);
    }
    let text = resp.text().await.unwrap_or_default();
    let msg = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(String::from))
        .unwrap_or_else(|| format!("HTTP {status}"));
    Err(match status.as_u16() {
        401 | 403 => ApiError::Auth(msg),
        408 | 429 | 500..=599 => ApiError::Transient(msg),
        _ => ApiError::Other(msg),
    })
}

/// A plain request for one task (`Provider` puts the task's instructions first).
pub fn simple_body(model: &str, user: &str, max_tokens: u32) -> Value {
    serde_json::json!({
        "model": model,
        "max_tokens": max_tokens,
        "stream": true,
        "thinking": { "type": "disabled" },
        "output_config": { "effort": "low" },
        "messages": [{ "role": "user", "content": user }]
    })
}

/// A streaming request on an API key.
pub async fn stream_message<F>(
    client: &reqwest::Client,
    api_key: &str,
    body: &Value,
    on_text: F,
) -> Result<StreamOutcome>
where
    F: FnMut(&str) -> bool,
{
    stream_to(client, Target::ApiKey(api_key), body, on_text).await
}

/// Send a streaming request. `on_text` gets each text delta and returns
/// `false` to stop reading (the connection is dropped). One retry on a
/// transient failure, only before any text was received.
pub async fn stream_to<F>(client: &reqwest::Client, target: Target<'_>, body: &Value, mut on_text: F) -> Result<StreamOutcome>
where
    F: FnMut(&str) -> bool,
{
    let resp = match open_stream(client, target, body).await {
        Ok(r) => r,
        Err(ApiError::Transient(m)) => {
            log::warn!("Claude API transient error, retrying once: {m}");
            tokio::time::sleep(Duration::from_millis(400)).await;
            open_stream(client, target, body).await?
        }
        Err(e) => return Err(e.into()),
    };

    let mut outcome = StreamOutcome::default();
    let mut buf = String::new();
    let mut bytes = resp.bytes_stream();
    while let Some(chunk) = bytes.next().await {
        let chunk = chunk.map_err(|e| anyhow!("stream interrupted: {e}"))?;
        buf.push_str(&String::from_utf8_lossy(&chunk));
        for data in drain_events(&mut buf) {
            match parse_event(&data) {
                SseEvent::Text(t) => {
                    if !on_text(&t) {
                        outcome.cancelled = true;
                        return Ok(outcome);
                    }
                }
                SseEvent::Delta { stop_reason } => outcome.stop_reason = stop_reason,
                // No vendor name on screen: the interface words "ai_service" (audit E.3).
                SseEvent::Error(m) => return Err(anyhow!("ai_service: {m}")),
                SseEvent::Other => {}
            }
        }
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_events_and_keeps_partial_tail() {
        let mut buf = String::from(
            "event: message_start\ndata: {\"a\":1}\n\nevent: ping\ndata: {\"type\":\"ping\"}\n\nevent: content_block_delta\ndata: {\"partial",
        );
        let events = drain_events(&mut buf);
        assert_eq!(events, vec!["{\"a\":1}", "{\"type\":\"ping\"}"]);
        assert_eq!(buf, "event: content_block_delta\ndata: {\"partial");
    }

    #[test]
    fn parses_text_stop_and_errors() {
        assert_eq!(
            parse_event(r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Q: Hi"}}"#),
            SseEvent::Text("Q: Hi".into())
        );
        // The usage a message starts with is not read.
        assert_eq!(
            parse_event(r#"{"type":"message_start","message":{"usage":{"input_tokens":12,"output_tokens":1}}}"#),
            SseEvent::Other
        );
        assert_eq!(
            parse_event(r#"{"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":40}}"#),
            SseEvent::Delta { stop_reason: Some("end_turn".into()) }
        );
        assert_eq!(
            parse_event(r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#),
            SseEvent::Error("Overloaded".into())
        );
        // Thinking deltas and unknown events are ignored, never shown as text.
        assert_eq!(
            parse_event(r#"{"type":"content_block_delta","delta":{"type":"thinking_delta","thinking":"x"}}"#),
            SseEvent::Other
        );
        assert_eq!(parse_event("not json"), SseEvent::Other);
    }
}
