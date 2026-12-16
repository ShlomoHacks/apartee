//! Streaming chat completions over the OpenAI API, which local servers (Ollama, LM Studio,
//! llama.cpp, vLLM) and most hosted services (OpenAI, OpenRouter, Groq, Together…) speak.
//!
//! The app builds Anthropic Messages bodies (`prompt.rs`); `to_chat` turns one into a
//! chat request: the system blocks become one system message, the rest is kept.

use anyhow::{anyhow, Result};
use futures_util::StreamExt;
use serde_json::{json, Value};

use super::anthropic::{drain_events, StreamOutcome};

/// The chat request for a Messages body.
pub fn to_chat(body: &Value, model: &str, url: &str) -> Value {
    let system = match &body["system"] {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n\n"),
        _ => String::new(),
    };
    let mut messages = Vec::new();
    if !system.trim().is_empty() {
        messages.push(json!({ "role": "system", "content": system }));
    }
    for m in body["messages"].as_array().into_iter().flatten() {
        let content = match &m["content"] {
            Value::String(s) => s.clone(),
            Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n"),
            _ => String::new(),
        };
        messages.push(json!({ "role": m["role"].as_str().unwrap_or("user"), "content": content }));
    }
    // Thinking takes room in max_tokens on the Messages API; give it the same room here.
    let max = body["max_tokens"].as_u64().unwrap_or(700);
    let mut chat = json!({ "model": model, "stream": true, "messages": messages });
    // OpenAI's own newer models refuse `max_tokens`.
    if url.contains("api.openai.com") {
        chat["max_completion_tokens"] = json!(max);
    } else {
        chat["max_tokens"] = json!(max);
    }
    chat
}

/// What one chat stream event means for us.
#[derive(Debug, PartialEq)]
enum Event {
    Text(String),
    Finish(String),
    Error(String),
    Other,
}

fn parse(data: &str) -> Event {
    if data.trim() == "[DONE]" {
        return Event::Other;
    }
    let Ok(v) = serde_json::from_str::<Value>(data) else { return Event::Other };
    if let Some(m) = v["error"]["message"].as_str().or(v["error"].as_str()) {
        return Event::Error(m.to_string());
    }
    let choice = &v["choices"][0];
    if let Some(t) = choice["delta"]["content"].as_str().filter(|t| !t.is_empty()) {
        return Event::Text(t.to_string());
    }
    match choice["finish_reason"].as_str() {
        Some(r) => Event::Finish(r.to_string()),
        None => Event::Other,
    }
}

/// Removes `<think>…</think>` that some local models write before their answer, even
/// when it is cut across stream chunks.
#[derive(Default)]
struct ThinkFilter {
    inside: bool,
    held: String,
}

impl ThinkFilter {
    fn push(&mut self, delta: &str) -> String {
        self.held.push_str(delta);
        let mut out = String::new();
        loop {
            if self.inside {
                match self.held.find("</think>") {
                    Some(i) => {
                        self.held.drain(..i + "</think>".len());
                        self.inside = false;
                        // The answer usually starts after a blank line.
                        let trimmed = self.held.trim_start().len();
                        let n = self.held.len() - trimmed;
                        self.held.drain(..n);
                    }
                    None => {
                        // Keep only what could be the start of the closing tag.
                        let keep = self.held.len().saturating_sub("</think>".len());
                        let cut = (keep..=self.held.len()).find(|&k| self.held.is_char_boundary(k)).unwrap_or(self.held.len());
                        self.held.drain(..cut);
                        return out;
                    }
                }
            } else {
                match self.held.find("<think>") {
                    Some(i) => {
                        out.push_str(&self.held[..i]);
                        self.held.drain(..i + "<think>".len());
                        self.inside = true;
                    }
                    None => {
                        // Hold back a tail that could be the start of "<think>".
                        let hold = (1.."<think>".len()).rev().find(|&n| self.held.ends_with(&"<think>"[..n])).unwrap_or(0);
                        let cut = self.held.len() - hold;
                        out.push_str(&self.held[..cut]);
                        self.held.drain(..cut);
                        return out;
                    }
                }
            }
        }
    }

    fn finish(&mut self) -> String {
        if self.inside {
            String::new()
        } else {
            std::mem::take(&mut self.held)
        }
    }
}

/// Send a streaming chat request to `{base_url}/chat/completions`. `on_text` gets each
/// text delta and returns `false` to stop reading.
pub async fn stream<F>(client: &reqwest::Client, base_url: &str, api_key: Option<&str>, chat: &Value, mut on_text: F) -> Result<StreamOutcome>
where
    F: FnMut(&str) -> bool,
{
    let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));
    let mut req = client.post(&url).header("content-type", "application/json").header("x-title", "Apartee");
    if let Some(k) = api_key {
        req = req.bearer_auth(k);
    }
    let resp = req.body(chat.to_string()).send().await.map_err(|e| {
        if e.is_connect() {
            anyhow!("ai_service: nothing answers at {base_url}. Is the server running?")
        } else {
            anyhow!("network: {e}")
        }
    })?;
    let status = resp.status();
    if !status.is_success() {
        let text = resp.text().await.unwrap_or_default();
        let msg = serde_json::from_str::<Value>(&text)
            .ok()
            .and_then(|v| v["error"]["message"].as_str().or(v["error"].as_str()).map(String::from))
            .unwrap_or_else(|| format!("HTTP {status}"));
        return Err(match status.as_u16() {
            401 | 403 => anyhow!("not allowed: {msg}"),
            _ => anyhow!("ai_service: {msg}"),
        });
    }

    let mut outcome = StreamOutcome::default();
    let mut filter = ThinkFilter::default();
    let mut buf = String::new();
    let mut bytes = resp.bytes_stream();
    while let Some(chunk) = bytes.next().await {
        let chunk = chunk.map_err(|e| anyhow!("stream interrupted: {e}"))?;
        buf.push_str(&String::from_utf8_lossy(&chunk));
        for data in drain_events(&mut buf) {
            match parse(&data) {
                Event::Text(t) => {
                    let t = filter.push(&t);
                    if !t.is_empty() && !on_text(&t) {
                        outcome.cancelled = true;
                        return Ok(outcome);
                    }
                }
                Event::Finish(r) => {
                    outcome.stop_reason = Some(if r == "length" { "max_tokens".into() } else { "end_turn".into() });
                }
                Event::Error(m) => return Err(anyhow!("ai_service: {m}")),
                Event::Other => {}
            }
        }
    }
    let rest = filter.finish();
    if !rest.is_empty() && !on_text(&rest) {
        outcome.cancelled = true;
    }
    Ok(outcome)
}

/// The models a server offers (`GET {base_url}/models`), sorted.
pub async fn list_models(client: &reqwest::Client, base_url: &str, api_key: Option<&str>) -> Result<Vec<String>> {
    let url = format!("{}/models", base_url.trim_end_matches('/'));
    let mut req = client.get(&url);
    if let Some(k) = api_key {
        req = req.bearer_auth(k);
    }
    let resp = req.send().await.map_err(|e| {
        if e.is_connect() {
            anyhow!("nothing answers at {base_url}. Is the server running?")
        } else {
            anyhow!("network: {e}")
        }
    })?;
    if !resp.status().is_success() {
        return Err(anyhow!("{} answered {}", base_url, resp.status()));
    }
    let v: Value = serde_json::from_slice(&resp.bytes().await?)?;
    let mut ids: Vec<String> = v["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(String::from)).collect();
    // Embedding models can't answer.
    ids.retain(|id| !id.contains("embed"));
    ids.sort();
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_body_becomes_chat() {
        let body = json!({
            "model": "x", "max_tokens": 300, "stream": true,
            "thinking": { "type": "disabled" },
            "system": [{ "type": "text", "text": "Rules" }, { "type": "text", "text": "Knowledge", "cache_control": {} }],
            "messages": [{ "role": "user", "content": "Hi" }]
        });
        let chat = to_chat(&body, "llama", "http://localhost:11434/v1");
        assert_eq!(chat["model"], "llama");
        assert_eq!(chat["max_tokens"], 300);
        assert_eq!(chat["messages"][0], json!({ "role": "system", "content": "Rules\n\nKnowledge" }));
        assert_eq!(chat["messages"][1], json!({ "role": "user", "content": "Hi" }));
        assert!(chat.get("thinking").is_none());
        let openai = to_chat(&body, "gpt", "https://api.openai.com/v1");
        assert_eq!(openai["max_completion_tokens"], 300);
        assert!(openai.get("max_tokens").is_none());
    }

    #[test]
    fn parses_chat_events() {
        assert_eq!(parse(r#"{"choices":[{"delta":{"content":"Q: Hi"}}]}"#), Event::Text("Q: Hi".into()));
        assert_eq!(parse(r#"{"choices":[{"delta":{},"finish_reason":"length"}]}"#), Event::Finish("length".into()));
        assert_eq!(parse(r#"{"error":{"message":"bad model"}}"#), Event::Error("bad model".into()));
        assert_eq!(parse("[DONE]"), Event::Other);
    }

    #[test]
    fn removes_thinking_across_chunks() {
        let mut f = ThinkFilter::default();
        let mut out = String::new();
        for c in ["<thi", "nk>let me", " see</th", "ink>\n\nQ: Price", "? <", "b>"] {
            out.push_str(&f.push(c));
        }
        out.push_str(&f.finish());
        assert_eq!(out, "Q: Price? <b>");
        let mut plain = ThinkFilter::default();
        assert_eq!(plain.push("Hello"), "Hello");
    }

    /// A fake local server on a free port: answers one chat request with `events` as a
    /// stream, and hands back the request it got.
    fn fake_server(events: Vec<String>) -> (String, std::sync::mpsc::Receiver<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut req = Vec::new();
            let mut buf = [0u8; 8192];
            // Headers, then the body by its Content-Length.
            loop {
                let n = sock.read(&mut buf).unwrap();
                req.extend_from_slice(&buf[..n]);
                let text = String::from_utf8_lossy(&req).to_string();
                if let Some(end) = text.find("\r\n\r\n") {
                    let len = text.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap())).unwrap_or(0);
                    if req.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            tx.send(String::from_utf8_lossy(&req).to_string()).unwrap();
            let body: String = events.iter().map(|e| format!("data: {e}\n\n")).collect();
            let resp = format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
            sock.write_all(resp.as_bytes()).unwrap();
        });
        (url, rx)
    }

    #[tokio::test]
    async fn a_local_model_answers_with_the_tasks_instructions_first() {
        let (url, got) = fake_server(vec![
            r#"{"choices":[{"delta":{"content":"<think>hmm</think>"}}]}"#.into(),
            r#"{"choices":[{"delta":{"content":"Yes, SAML."}}]}"#.into(),
            r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#.into(),
            "[DONE]".into(),
        ]);
        let p = crate::copilot::Provider::OpenAi { base_url: url, api_key: None, model: "llama3.2".into(), local: true };
        let reply = p.complete(&crate::copilot::anthropic::http_client(), crate::prompts::Task::Ask, "Do you support SSO?", 100).await.unwrap();
        assert_eq!(reply, "Yes, SAML.");
        let req = got.recv().unwrap();
        assert!(req.starts_with("POST /v1/chat/completions"), "{req}");
        assert!(!req.to_lowercase().contains("authorization:"), "no key for a local server");
        let body: Value = serde_json::from_str(&req[req.find("\r\n\r\n").unwrap() + 4..]).unwrap();
        assert_eq!(body["model"], "llama3.2");
        let system = body["messages"][0]["content"].as_str().unwrap();
        assert!(system.starts_with(&crate::prompts::instructions(crate::prompts::Task::Ask)[..80]));
        assert_eq!(body["messages"][1]["content"], "Do you support SSO?");
    }

    #[tokio::test]
    async fn a_service_gets_the_key_and_its_refusal_is_said() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut buf = [0u8; 16384];
            let n = sock.read(&mut buf).unwrap();
            tx.send(String::from_utf8_lossy(&buf[..n]).to_string()).unwrap();
            let body = r#"{"error":{"message":"Incorrect API key provided"}}"#;
            let _ = sock.write_all(format!("HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes());
        });
        let p = crate::copilot::Provider::OpenAi { base_url: url, api_key: Some("sk-test".into()), model: "gpt-x".into(), local: false };
        let e = p.complete(&crate::copilot::anthropic::http_client(), crate::prompts::Task::Ask, "Hi", 50).await.unwrap_err();
        assert!(format!("{e:#}").contains("not allowed: Incorrect API key"), "{e:#}");
        assert!(rx.recv().unwrap().to_lowercase().contains("authorization: bearer sk-test"));
    }

    #[tokio::test]
    async fn nothing_running_is_said_plainly() {
        // A port nobody listens on.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let url = format!("http://127.0.0.1:{port}/v1");
        let e = list_models(&crate::copilot::anthropic::http_client(), &url, None).await.unwrap_err();
        assert!(format!("{e:#}").contains("Is the server running?"), "{e:#}");
    }
}
