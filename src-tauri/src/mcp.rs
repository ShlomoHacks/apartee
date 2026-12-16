//! Apartee's own MCP server, on the Mac (build plan, card 16.2, part 1).
//!
//! `Apartee.app/Contents/MacOS/apartee --mcp` speaks the Model Context Protocol over
//! stdin/stdout (JSON-RPC 2.0, one message per line), so Claude Desktop (or Claude Code)
//! can ask about the person's own calls: prospects, calls, recaps, the questions asked,
//! follow-ups, the open questions and the "Prepare next call" sheet. Read only.
//!
//! It reads the app's data folder directly, so it works whether Apartee is open or not,
//! and what leaves the Mac is only what Claude itself sends to its AI.
//!
//! Settings → Privacy → "Use your calls in Claude" adds it to Claude Desktop's own
//! configuration (`connect_claude_desktop`).

use crate::store::Store;
use serde_json::{json, Value};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

/// Its name in Claude Desktop's configuration.
const SERVER_NAME: &str = "apartee";
const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_TRANSCRIPT: usize = 30_000;

const INSTRUCTIONS: &str = "Apartee is a sales-call copilot on this Mac. These tools read the user's own calls with prospects, \
read only: prospects, calls with their recaps (summary, pains, needs, next steps, risks, follow-ups, the follow-up email), \
the questions prospects asked and the answers shown, transcripts, open questions the knowledge couldn't answer, follow-ups \
still owed, and a sheet to prepare the next call. Start with list_prospects or search_calls; get_call gives one call in full. \
\"Me\" in transcripts is the user (the salesperson). Quote calls faithfully and say when something isn't in them.";

/// The app's data folder, as Tauri names it for `com.apartee.app`.
pub fn data_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/com.apartee.app")
}

struct Ctx {
    data_dir: PathBuf,
    store: Store,
}

impl Ctx {
    fn knowledge_dir(&self) -> PathBuf {
        self.data_dir.join("knowledge")
    }

    /// A prospect by id, or by name (exact, then contained), case-insensitive.
    fn prospect(&self, wanted: &str) -> Option<(String, String)> {
        let w = wanted.trim().to_lowercase();
        let all: Vec<(String, String)> = self.store.list_projects().into_iter().map(|p| (p.project.id, p.project.name)).collect();
        all.iter()
            .find(|(id, name)| id.to_lowercase() == w || name.to_lowercase() == w)
            .or_else(|| all.iter().find(|(_, name)| !w.is_empty() && name.to_lowercase().contains(&w)))
            .cloned()
    }
}

fn date(ms: u64) -> String {
    let secs = (ms / 1000) as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02} UTC", rem / 3600, rem % 3600 / 60)
}

/// "<project id>/<recording id>": one id for a call across prospects.
fn call_id(project_id: &str, recording_id: &str) -> String {
    format!("{project_id}/{recording_id}")
}

fn tools() -> Value {
    let ro = json!({ "readOnlyHint": true, "openWorldHint": false });
    json!([
        {
            "name": "list_prospects",
            "title": "List prospects",
            "description": "The user's prospects (companies they have calls with), most recent first, with how many calls each and when the last one was.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": ro,
        },
        {
            "name": "list_calls",
            "title": "List calls",
            "description": "Recorded calls, newest first: id, prospect, title, date, length, whether there's a recap, and how many questions weren't in the knowledge. Optionally for one prospect.",
            "inputSchema": { "type": "object", "properties": {
                "prospect": { "type": "string", "description": "A prospect's name (or part of it) or id. Leave out for all." },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "How many calls, 20 by default." }
            } },
            "annotations": ro,
        },
        {
            "name": "get_call",
            "title": "Get a call",
            "description": "One call in full: its recap (summary, pains, needs, stakeholders, next steps, risks, follow-ups, follow-up email), the prospect's questions with the answers the copilot showed, bookmarks, and optionally the transcript.",
            "inputSchema": { "type": "object", "required": ["call_id"], "properties": {
                "call_id": { "type": "string", "description": "The id from list_calls or search_calls." },
                "include_transcript": { "type": "boolean", "description": "Add the transcript (speaker-labelled). False by default." },
                "max_transcript_chars": { "type": "integer", "minimum": 1000, "maximum": 200000, "description": "Cut the transcript after this many characters (30,000 by default)." }
            } },
            "annotations": ro,
        },
        {
            "name": "search_calls",
            "title": "Search calls",
            "description": "Search every call's transcript, recaps and questions for words; returns the matching lines with their call and time.",
            "inputSchema": { "type": "object", "required": ["query"], "properties": {
                "query": { "type": "string" },
                "limit": { "type": "integer", "minimum": 1, "maximum": 100, "description": "20 by default." }
            } },
            "annotations": ro,
        },
        {
            "name": "list_open_questions",
            "title": "List open questions",
            "description": "Questions prospects asked that the user's knowledge couldn't answer, grouped across calls, with how often and by which prospects, and the answer if one was written since.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": ro,
        },
        {
            "name": "list_follow_ups",
            "title": "List follow-ups",
            "description": "What the user still owes prospects and the agreed next steps, from every recap, with the ones overdue marked. Optionally for one prospect.",
            "inputSchema": { "type": "object", "properties": {
                "prospect": { "type": "string", "description": "A prospect's name or id. Leave out for all." },
                "include_done": { "type": "boolean", "description": "Also the ones ticked off. False by default." }
            } },
            "annotations": ro,
        },
        {
            "name": "prepare_next_call",
            "title": "Prepare the next call",
            "description": "The sheet to read before the next call with a prospect: where the deal stands, who's who, pains, needs, decision process, what's owed, open questions, checklist items not covered, risks and competitors.",
            "inputSchema": { "type": "object", "required": ["prospect"], "properties": {
                "prospect": { "type": "string", "description": "The prospect's name or id." }
            } },
            "annotations": ro,
        },
    ])
}

fn arg_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty())
}

fn arg_usize(args: &Value, key: &str, default: usize, max: usize) -> usize {
    args.get(key).and_then(|v| v.as_u64()).map(|n| (n as usize).clamp(1, max)).unwrap_or(default)
}

/// One tool call: its result as text (JSON), or an error message for the model.
fn call_tool(ctx: &Ctx, name: &str, args: &Value) -> Result<Value, String> {
    let now = crate::store::now_ms();
    match name {
        "list_prospects" => {
            let mut ps = ctx.store.list_projects();
            ps.sort_by_key(|p| std::cmp::Reverse(p.last_recording_at.unwrap_or(p.project.created_at)));
            Ok(json!(ps
                .iter()
                .map(|p| json!({
                    "id": p.project.id,
                    "name": p.project.name,
                    "calls": p.recording_count,
                    "last_call": p.last_recording_at.map(date),
                    "recording_turned_off": p.project.do_not_record,
                }))
                .collect::<Vec<_>>()))
        }
        "list_calls" => {
            let limit = arg_usize(args, "limit", 20, 100);
            let projects: Vec<(String, String)> = match arg_str(args, "prospect") {
                Some(p) => vec![ctx.prospect(p).ok_or_else(|| format!("No prospect matches \"{p}\". Use list_prospects."))?],
                None => ctx.store.list_projects().into_iter().map(|p| (p.project.id, p.project.name)).collect(),
            };
            let mut calls = Vec::new();
            for (pid, pname) in &projects {
                for m in ctx.store.list_recordings(pid).unwrap_or_default() {
                    calls.push((m, pname.clone()));
                }
            }
            calls.sort_by_key(|(m, _)| std::cmp::Reverse(m.started_at));
            calls.truncate(limit);
            Ok(json!(calls
                .iter()
                .map(|(m, pname)| {
                    let detail = ctx.store.get_recording(&m.project_id, &m.id).ok();
                    let open = detail.as_ref().map(|d| crate::recap::open_questions(d).len()).unwrap_or(0);
                    json!({
                        "call_id": call_id(&m.project_id, &m.id),
                        "prospect": pname,
                        "title": m.title,
                        "date": date(m.started_at),
                        "minutes": m.ended_at.map(|e| e.saturating_sub(m.started_at).div_ceil(60_000)),
                        "has_recap": detail.as_ref().is_some_and(|d| d.recap.is_some()),
                        "questions_not_in_knowledge": open,
                    })
                })
                .collect::<Vec<_>>()))
        }
        "get_call" => {
            let id = arg_str(args, "call_id").ok_or("call_id is required")?;
            let (pid, rid) = id.split_once('/').ok_or("A call_id looks like \"<prospect id>/<call id>\": use list_calls.")?;
            let d = ctx.store.get_recording(pid, rid).map_err(|_| format!("No call {id}. Use list_calls."))?;
            let prospect = ctx.store.get_project(pid).map(|p| p.name).unwrap_or_default();
            let questions: Vec<Value> = d
                .suggestions
                .iter()
                .filter(|s| !s.question.trim().is_empty())
                .map(|s| {
                    json!({
                        "question": s.question,
                        "answer_shown": if s.not_in_kb { Value::Null } else { json!(s.bullets) },
                        "in_knowledge": !s.not_in_kb,
                        "source": s.source,
                        "asked_for_help": s.on_demand,
                    })
                })
                .collect();
            let mut out = json!({
                "call_id": id,
                "prospect": prospect,
                "title": d.meta.title,
                "date": date(d.meta.started_at),
                "minutes": d.meta.ended_at.map(|e| e.saturating_sub(d.meta.started_at).div_ceil(60_000)),
                "language": d.meta.language,
                "recap": d.recap.as_ref().map(|r| json!({
                    "summary": r.summary,
                    "pains": r.pains,
                    "needs": r.needs,
                    "stakeholders": r.stakeholders,
                    "tools": r.tools,
                    "competitors": r.competitors,
                    "timeline": r.timeline,
                    "next_steps": r.next_steps,
                    "risks": r.risks,
                    "follow_ups": r.follow_ups,
                    "answers_given_on_the_call": r.call_answers,
                    "follow_up_email": { "subject": r.email_subject, "body": r.email },
                })),
                "questions": questions,
                "bookmarks": d.bookmarks.iter().map(|b| json!({ "at_minute": b.at_ms / 60_000, "note": b.note })).collect::<Vec<_>>(),
            });
            if args.get("include_transcript").and_then(|v| v.as_bool()) == Some(true) {
                let max = arg_usize(args, "max_transcript_chars", MAX_TRANSCRIPT, 200_000);
                let mut t = String::new();
                for l in d.lines.iter().filter(|l| !l.partial) {
                    let who = match (l.speaker, l.voice) {
                        (crate::audio::Speaker::Me, _) => "Me".to_string(),
                        (_, Some(v)) => crate::speakers::prompt_label(v, &d.speakers),
                        _ => "Client".to_string(),
                    };
                    let line = format!("[{}:{:02}] {who}: {}\n", l.start_ms / 60_000, l.start_ms / 1000 % 60, l.text.trim());
                    if t.len() + line.len() > max {
                        t.push_str("[… transcript cut]\n");
                        break;
                    }
                    t.push_str(&line);
                }
                out["transcript"] = json!(t);
            }
            Ok(out)
        }
        "search_calls" => {
            let q = arg_str(args, "query").ok_or("query is required")?;
            let limit = arg_usize(args, "limit", 20, 100);
            Ok(json!(crate::insights::search(&ctx.store, q, limit)
                .iter()
                .map(|h| json!({
                    "call_id": call_id(&h.project_id, &h.recording_id),
                    "prospect": h.project_name,
                    "call": h.recording_title,
                    "date": date(h.started_at),
                    "where": h.kind,
                    "at_minute": h.at_ms / 60_000,
                    "text": h.text,
                }))
                .collect::<Vec<_>>()))
        }
        "list_open_questions" => Ok(json!(crate::insights::questions(&ctx.store, &ctx.knowledge_dir())
            .iter()
            .map(|g| json!({
                "question": g.question,
                "times_asked": g.asked.len(),
                "prospects": g.asked.iter().map(|a| a.project_name.clone()).collect::<std::collections::BTreeSet<_>>(),
                "status": g.status,
                "answer": g.learned.as_ref().map(|l| l.answer.clone()),
            }))
            .collect::<Vec<_>>())),
        "list_follow_ups" => {
            let pid = match arg_str(args, "prospect") {
                Some(p) => Some(ctx.prospect(p).ok_or_else(|| format!("No prospect matches \"{p}\". Use list_prospects."))?.0),
                None => None,
            };
            let all = args.get("include_done").and_then(|v| v.as_bool()) == Some(true);
            Ok(json!(crate::followups::list(&ctx.store, &ctx.data_dir, pid.as_deref(), now)
                .iter()
                .filter(|f| all || f.done_at.is_none())
                .map(|f| json!({
                    "kind": f.kind,
                    "text": f.text,
                    "prospect": f.project_name,
                    "from_call": f.recording_title,
                    "call_date": date(f.call_at),
                    "done": f.done_at.is_some(),
                    "overdue": f.overdue,
                }))
                .collect::<Vec<_>>()))
        }
        "prepare_next_call" => {
            let p = arg_str(args, "prospect").ok_or("prospect is required")?;
            let (pid, _) = ctx.prospect(p).ok_or_else(|| format!("No prospect matches \"{p}\". Use list_prospects."))?;
            let b = crate::prepare::brief(&ctx.store, &ctx.data_dir, &ctx.knowledge_dir(), &pid, now).map_err(|e| format!("{e:#}"))?;
            serde_json::to_value(&b).map_err(|e| e.to_string())
        }
        _ => Err(format!("Unknown tool {name}")),
    }
}

/// One JSON-RPC message in, maybe one out (notifications get none).
fn handle(ctx: &Ctx, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let asked = params.get("protocolVersion").and_then(|v| v.as_str()).unwrap_or("");
            let version = if PROTOCOLS.contains(&asked) { asked } else { PROTOCOLS[0] };
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": SERVER_NAME, "title": "Apartee", "version": env!("CARGO_PKG_VERSION") },
                "instructions": INSTRUCTIONS,
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools() })),
        "tools/call" => {
            let name = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            Ok(match call_tool(ctx, name, &args) {
                Ok(v) => json!({ "content": [{ "type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default() }], "isError": false }),
                Err(e) => json!({ "content": [{ "type": "text", "text": e }], "isError": true }),
            })
        }
        m if m.starts_with("notifications/") => return None,
        _ => Err(json!({ "code": -32601, "message": format!("Method not found: {method}") })),
    };
    let id = id?;
    Some(match result {
        Ok(r) => json!({ "jsonrpc": "2.0", "id": id, "result": r }),
        Err(e) => json!({ "jsonrpc": "2.0", "id": id, "error": e }),
    })
}

/// Serve until stdin closes (Claude quits or disconnects).
pub fn serve_stdio() {
    let data_dir = data_dir();
    // The same encrypted files as the app, read with the same key; never makes one.
    crate::vault::set_root(&data_dir);
    crate::vault::read_only();
    let store = Store::new(data_dir.clone());
    let ctx = Ctx { store, data_dir };
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&ctx, &msg),
            Err(_) => Some(json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error" } })),
        };
        if let Some(r) = reply {
            if writeln!(out, "{r}").and_then(|_| out.flush()).is_err() {
                break;
            }
        }
    }
}

// ---------------------------------------------------------------- Claude Desktop

/// Claude Desktop's own configuration file on this Mac.
pub fn claude_config_path() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join("Library/Application Support/Claude/claude_desktop_config.json")
}

#[derive(Debug, Clone, serde::Serialize, PartialEq)]
pub struct ClaudeStatus {
    /// Claude Desktop is installed (its settings folder exists).
    pub installed: bool,
    /// Apartee is in its configuration, pointing at this app.
    pub connected: bool,
    /// The command to add it to Claude Code instead.
    pub claude_code_command: String,
}

fn exe() -> String {
    std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| "/Applications/Apartee.app/Contents/MacOS/apartee".into())
}

pub fn claude_status(config: &Path) -> ClaudeStatus {
    let installed = config.parent().is_some_and(|d| d.exists());
    let connected = std::fs::read(config) // vault: plain (Claude Desktop's config)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.pointer(&format!("/mcpServers/{SERVER_NAME}/command")).and_then(|c| c.as_str()).map(|c| c == exe()))
        .unwrap_or(false);
    ClaudeStatus { installed, connected, claude_code_command: format!("claude mcp add {SERVER_NAME} -- \"{}\" --mcp", exe()) }
}

/// The configuration with Apartee added (or removed), everything else kept as it was.
pub fn with_apartee(existing: Option<&str>, add: bool, command: &str) -> Result<String, String> {
    let mut v: Value = match existing.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => serde_json::from_str(s).map_err(|_| "Claude's configuration file isn't valid JSON, so Apartee left it alone. Fix it in Claude → Settings → Developer, then try again.".to_string())?,
        None => json!({}),
    };
    let Some(obj) = v.as_object_mut() else { return Err("Claude's configuration file isn't what Apartee expected, so it was left alone.".into()) };
    let servers = obj.entry("mcpServers").or_insert_with(|| json!({}));
    let Some(servers) = servers.as_object_mut() else { return Err("Claude's configuration file isn't what Apartee expected, so it was left alone.".into()) };
    if add {
        servers.insert(SERVER_NAME.into(), json!({ "command": command, "args": ["--mcp"] }));
    } else {
        servers.remove(SERVER_NAME);
    }
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

/// Add Apartee to Claude Desktop, or take it out. The first change keeps a copy of the file.
pub fn connect_claude_desktop(add: bool) -> Result<ClaudeStatus, String> {
    let path = claude_config_path();
    let existing = std::fs::read_to_string(&path).ok(); // vault: plain (Claude Desktop's config)
    let updated = with_apartee(existing.as_deref(), add, &exe())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    if let Some(old) = &existing {
        let backup = path.with_extension("json.before-apartee");
        if !backup.exists() {
            let _ = std::fs::write(&backup, old); // vault: plain (Claude Desktop's config)
        }
    }
    std::fs::write(&path, updated).map_err(|e| e.to_string())?; // vault: plain (Claude Desktop's config)
    Ok(claude_status(&path))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Its own folder per test: tests run in parallel, and two could start in the same millisecond.
    fn ctx(test: &str) -> (Ctx, PathBuf) {
        let dir = std::env::temp_dir().join(format!("apartee-mcp-{}-{test}-{}", std::process::id(), crate::store::now_ms()));
        std::fs::create_dir_all(&dir).unwrap();
        (Ctx { store: Store::new(dir.clone()), data_dir: dir.clone() }, dir)
    }

    #[test]
    fn speaks_mcp() {
        let (c, dir) = ctx("speaks");
        let init = handle(&c, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } } })).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(init["result"]["serverInfo"]["name"], "apartee");
        assert!(handle(&c, &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).is_none());
        let list = handle(&c, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })).unwrap();
        let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["list_prospects", "list_calls", "get_call", "search_calls", "list_open_questions", "list_follow_ups", "prepare_next_call"]);
        assert!(list["result"]["tools"].as_array().unwrap().iter().all(|t| t["annotations"]["readOnlyHint"] == true));
        let unknown = handle(&c, &json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" })).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_prospects_and_calls() {
        let (c, dir) = ctx("reads");
        let p = c.store.create_project("Acme").unwrap();
        let call = |name: &str, args: Value| handle(&c, &json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": name, "arguments": args } })).unwrap();
        let r = call("list_prospects", json!({}));
        assert_eq!(r["result"]["isError"], false);
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("\"Acme\"") && text.contains(&p.id));
        let r = call("list_calls", json!({ "prospect": "acm" }));
        assert_eq!(r["result"]["isError"], false, "a name part finds the prospect");
        let r = call("list_calls", json!({ "prospect": "Globex" }));
        assert_eq!(r["result"]["isError"], true);
        let r = call("get_call", json!({ "call_id": "nope" }));
        assert_eq!(r["result"]["isError"], true);
        let r = call("delete_everything", json!({}));
        assert_eq!(r["result"]["isError"], true);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn claude_desktop_configuration_is_merged_not_replaced() {
        let before = r#"{ "mcpServers": { "other": { "command": "x" } }, "theme": "dark" }"#;
        let added: Value = serde_json::from_str(&with_apartee(Some(before), true, "/A/apartee").unwrap()).unwrap();
        assert_eq!(added["mcpServers"]["other"]["command"], "x");
        assert_eq!(added["theme"], "dark");
        assert_eq!(added["mcpServers"]["apartee"]["args"][0], "--mcp");
        let removed: Value = serde_json::from_str(&with_apartee(Some(&added.to_string()), false, "/A/apartee").unwrap()).unwrap();
        assert!(removed["mcpServers"].get("apartee").is_none());
        assert_eq!(removed["mcpServers"]["other"]["command"], "x");
        assert!(with_apartee(Some("{ not json"), true, "/A/apartee").is_err(), "a broken file is left alone");
        let fresh: Value = serde_json::from_str(&with_apartee(None, true, "/A/apartee").unwrap()).unwrap();
        assert_eq!(fresh["mcpServers"]["apartee"]["command"], "/A/apartee");
    }

    #[test]
    fn dates_read_well() {
        assert_eq!(date(0), "1970-01-01 00:00 UTC");
        assert_eq!(date(1_794_480_727_016), "2026-11-12 10:52 UTC");
    }
}
