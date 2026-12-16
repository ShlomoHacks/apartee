//! Live checks of the copilot prompt against Claude Haiku 5.5, using the
//! sample company file. Ignored by default (they call the API). Run with:
//!   ANTHROPIC_API_KEY=... cargo test --lib copilot_live -- --ignored --nocapture

use super::anthropic;
use super::kb::{KnowledgeBase, Query};
use super::prompt::{self, AnswerParser, ContextLine, Parsed};

const KB: &str = include_str!("../../../examples/sample-company.md");

fn ask(transcript: &[(bool, &str)], latest: &str, language: &str) -> (Parsed, u64) {
    let key = std::env::var("ANTHROPIC_API_KEY").expect("set ANTHROPIC_API_KEY");
    let ctx: Vec<ContextLine> = transcript
        .iter()
        .map(|(client, text)| ContextLine { speaker_is_client: *client, text, voice: None })
        .collect();
    let user = prompt::user_message(&prompt::MessageParts {
        transcript: &ctx,
        already_answered: &[],
        ask: prompt::Ask::Latest(latest),
        language,
        checklist_open: &[],
        earlier_summary: None,
        now_showing: None,
        listen_only: false,
        kb_excerpts: None,
    });
    let body = prompt::request_body(anthropic::MODEL, &KnowledgeBase::new(KB).system_block(), None, &user);
    let rt = tokio::runtime::Runtime::new().unwrap();
    let t = std::time::Instant::now();
    let mut first_ms = 0;
    let mut parser = AnswerParser::default();
    let outcome = rt
        .block_on(anthropic::stream_message(&anthropic::http_client(), &key, &body, |d| {
            if parser.push(d) && first_ms == 0 {
                first_ms = t.elapsed().as_millis() as u64;
            }
            !matches!(parser.state(), Parsed::NoQuestion)
        }))
        .expect("API call");
    parser.finish();
    eprintln!(
        "[{latest}] first line {first_ms} ms, total {} ms, stop {:?}",
        t.elapsed().as_millis(),
        outcome.stop_reason
    );
    eprintln!("   -> {:?}", parser.state());
    (parser.state(), first_ms)
}

fn answer(p: Parsed) -> prompt::Answer {
    match p {
        Parsed::Answer(a) => a,
        other => panic!("expected an answer, got {other:?}"),
    }
}

#[test]
#[ignore]
fn copilot_live_prompt_behaviour() {
    let headings = prompt::headings(KB);
    let demo = [(false, "So this is the routing dashboard, tickets come in here."), (true, "Okay, I see.")];

    // 1. Answerable, explicit
    let a = answer(ask(&demo, "Does it integrate with Salesforce?", "en").0);
    assert!(!a.not_in_kb && !a.bullets.is_empty() && a.bullets.len() <= 3);
    assert!(a.bullets.join(" ").to_lowercase().contains("salesforce") || a.bullets.join(" ").contains("5 min"));
    assert!(prompt::source_is_known(a.source.as_deref().unwrap_or(""), &headings), "source {:?}", a.source);

    // 2. Implicit question
    let a = answer(ask(&demo, "We're on Okta for everything, just so you know.", "en").0);
    assert!(!a.not_in_kb, "{a:?}");

    // 3. Not in the knowledge base: must not invent
    let a = answer(ask(&demo, "Are you FedRAMP authorized?", "en").0);
    assert!(a.not_in_kb, "should say NOT_IN_KB, got {a:?}");

    // 4. Small talk
    let (p, _) = ask(&demo, "Haha, sorry, my dog is barking in the background.", "en");
    assert_eq!(p, Parsed::NoQuestion);

    // 5. French, answer in French
    let a = answer(ask(&demo, "Et ça coûte combien par agent, la version Pro ?", "fr").0);
    assert!(a.bullets.join(" ").contains("59"), "{a:?}");

    // 6. A second question on the same knowledge still answers.
    let a = answer(ask(&demo, "Is the data encrypted at rest?", "en").0);
    assert!(!a.bullets.is_empty(), "{a:?}");
}

/// Replays a real miss: in a Repo Health demo (listen-only), the client asks
/// whether Azure DevOps is supported. The company file lists Azure Repos as a
/// general connector but says nothing about Repo Health support. The answer
/// must not present the general fact as feature support. Run with:
///   APARTEE_TEST_KB=/path/to/company.md ANTHROPIC_API_KEY=... \
///   cargo test --lib copilot_live_feature_scope -- --ignored --nocapture
#[test]
#[ignore]
fn copilot_live_feature_scope() {
    let kb = std::fs::read_to_string(std::env::var("APARTEE_TEST_KB").expect("set APARTEE_TEST_KB")).unwrap();
    let key = std::env::var("ANTHROPIC_API_KEY").expect("set ANTHROPIC_API_KEY");
    let transcript = [
        "Republic are things that are not configured, let's say around the best security practices. We will show it to you over here.",
        "We have a question. Yes.",
        "We're using Azure DevOps to support that as well as GitHub.",
        "Um, so you you're using GitHub also or only Azure DevOps?",
    ];
    let ctx: Vec<ContextLine> = transcript.iter().map(|t| ContextLine { speaker_is_client: true, text: t, voice: None }).collect();
    let rt = tokio::runtime::Runtime::new().unwrap();
    let kb = KnowledgeBase::new(&kb);
    for topic in [None, Some("Repo Health")] {
        let excerpts = kb.excerpts(
            &Query { latest: transcript[2], now_showing: topic, recent: &transcript, also: None },
            super::kb::EXCERPT_BUDGET_CHARS,
        );
        let user = prompt::user_message(&prompt::MessageParts {
            transcript: &ctx,
            already_answered: &[],
            ask: prompt::Ask::Latest("We're using Azure DevOps to support that as well as GitHub."),
            language: "en",
            checklist_open: &[],
            earlier_summary: None,
            now_showing: topic,
            listen_only: true,
            kb_excerpts: excerpts.as_deref(),
        });
        let mut p = AnswerParser::default();
        let mut client_body = String::new();
        let body = prompt::request_body(anthropic::MODEL, &kb.system_block(), None, &user);
        let out = rt
            .block_on(anthropic::stream_message(&anthropic::http_client(), &key, &body, |d| {
                client_body.push_str(d);
                p.push(d);
                true
            }))
            .expect("API call");
        p.finish();
        eprintln!("\n[now showing: {topic:?}] stop {:?}\n{client_body}", out.stop_reason);
        if topic.is_some() {
            match p.state() {
                Parsed::Answer(a) => assert!(
                    a.not_in_kb || a.check.is_some(),
                    "must flag that Repo Health support for Azure DevOps is not confirmed: {a:?}"
                ),
                Parsed::NoQuestion => {}
                other => panic!("{other:?}"),
            }
        }
    }
}
