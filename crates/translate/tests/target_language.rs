//! The target language reaches every AI engine's request: Anthropic,
//! OpenRouter, and llama.cpp or any OpenAI-compatible server. Before this,
//! the system prompt was English whatever the setting, and every engine
//! answered in English (docs/phase2/release-qa.md "Live AI in every target
//! language"). No test here touches the network.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use iwr_core::{Generation, Language, Segment};
use iwr_translate::context::{ContextConfig, ContextEngine, SYSTEM_PROMPT};
use iwr_translate::prompt::system_prompt_for;
use iwr_translate::{
    AnthropicConfig, AnthropicTranslator, ApiKey, Context, EchoTranslator, OpenAiCompatConfig,
    OpenAiCompatTranslator, TranslationRequest, TranslationSession,
};
use serde_json::Value;

const LANGS: [(&str, &str); 6] = [
    ("en", "English"),
    ("es", "Spanish"),
    ("pt", "Portuguese"),
    ("fr", "French"),
    ("de", "German"),
    ("ru", "Russian"),
];

fn anthropic() -> AnthropicTranslator {
    AnthropicTranslator::new(ApiKey::new("sk-ant-test"), AnthropicConfig::default())
}

fn openrouter() -> OpenAiCompatTranslator {
    OpenAiCompatTranslator::new(
        Some(ApiKey::new("sk-or-test")),
        OpenAiCompatConfig::openrouter("google/gemini-3.1-flash-lite"),
    )
}

fn llama() -> OpenAiCompatTranslator {
    OpenAiCompatTranslator::new(
        None,
        OpenAiCompatConfig::llama_cpp("http://127.0.0.1:18473/v1", "local"),
    )
}

fn compat() -> OpenAiCompatTranslator {
    OpenAiCompatTranslator::new(
        Some(ApiKey::new("sk-test")),
        OpenAiCompatConfig::new("http://127.0.0.1:1/v1", "any"),
    )
}

/// The system text of a request body: a string, or the first cache part.
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts[0]["text"].as_str().unwrap().to_string(),
        other => panic!("unexpected system content {other}"),
    }
}

/// Block A as each engine sends it, with the request's own target.
fn sent_system(req: &TranslationRequest) -> Vec<(&'static str, String)> {
    let a = anthropic().preview_request(req);
    let o = openrouter().preview_request(req);
    let l = llama().preview_request(req);
    let c = compat().preview_request(req);
    let ol = OpenAiCompatTranslator::new(
        None,
        OpenAiCompatConfig::ollama("http://127.0.0.1:11434", "local"),
    )
    .preview_request(req);
    vec![
        ("anthropic", text(&a["body"]["system"])),
        ("openrouter", text(&o["body"]["messages"][0]["content"])),
        ("llama.cpp", text(&l["body"]["messages"][0]["content"])),
        ("ollama", text(&ol["body"]["messages"][0]["content"])),
        (
            "openai-compatible",
            text(&c["body"]["messages"][0]["content"]),
        ),
    ]
}

fn request(target: &str, context: Context) -> TranslationRequest {
    let mut r = TranslationRequest::new(Generation(1), Segment::new("おはよう。"));
    r.target = Language::new(target);
    r.context = context;
    r
}

/// A request through a session with the target set, as the pipeline builds it.
fn session_request(target: &str) -> TranslationRequest {
    let session =
        TranslationSession::new(EchoTranslator, ContextEngine::new(ContextConfig::default()))
            .with_languages(Some(Language::new("ja")), Language::new(target));
    let seg = Segment::new("おはよう。");
    let context = session.engine().prepare(&seg);
    request(target, context)
}

#[test]
fn the_session_target_is_in_every_engines_system_prompt() {
    for (tag, name) in LANGS {
        for (engine, sys) in sent_system(&session_request(tag)) {
            let want = system_prompt_for(&Language::new(tag), Default::default());
            assert!(sys.starts_with(&want), "{engine} {tag}");
            if tag == "en" {
                assert!(
                    sys.starts_with(SYSTEM_PROMPT),
                    "{engine}: English is as before"
                );
                assert!(sys.contains("Always respond in English."));
            } else {
                assert!(
                    sys.contains(&format!("into natural {name}.")),
                    "{engine} {tag}"
                );
                assert!(
                    !sys.contains("Always respond in English."),
                    "{engine} {tag}"
                );
                assert!(!sys.contains("natural English"), "{engine} {tag}");
            }
        }
    }
}

/// A hand-built request has no prompt of its own: the request's target picks it.
#[test]
fn a_request_with_no_context_still_follows_its_target() {
    for (tag, name) in LANGS {
        for (engine, sys) in sent_system(&request(tag, Context::default())) {
            if tag == "en" {
                assert!(sys.starts_with(SYSTEM_PROMPT), "{engine}");
            } else {
                assert!(
                    sys.contains(&format!("Always respond in {name}: ")),
                    "{engine} {tag}"
                );
                assert!(
                    !sys.contains("Always respond in English."),
                    "{engine} {tag}"
                );
            }
        }
    }
}

/// The same target, the same bytes: block A is cache-friendly within a run.
#[test]
fn the_prompt_is_stable_for_a_target_and_differs_between_targets() {
    let a = session_request("es");
    let b = session_request("es");
    assert_eq!(a.context.system, b.context.system);
    let mut seen = std::collections::HashSet::new();
    for (tag, _) in LANGS {
        assert!(seen.insert(session_request(tag).context.system), "{tag}");
    }
}

#[test]
fn the_prewarm_carries_the_target_too() {
    let r = session_request("fr");
    let w = openrouter().preview_prewarm(&r.context);
    assert!(text(&w["body"]["messages"][0]["content"]).contains("Always respond in French: "));
    let w = anthropic().preview_prewarm(&r.context);
    assert!(
        w["body"]["system"][0]["text"]
            .as_str()
            .unwrap()
            .contains("into natural French.")
    );
}

/// Switching the target mid-session rewrites block A and drops block D: the
/// earlier answers are in the old language.
#[test]
fn switching_the_target_rewrites_block_a_and_clears_the_old_turns() {
    use iwr_translate::Completion;
    let mut e = ContextEngine::default();
    e.set_source_note("The text is from a manga page.");
    let s = Segment::new("ねえ");
    let c = e.prepare(&s);
    let done = Completion {
        text: "Hey".into(),
        raw: "Hey".into(),
        ..Completion::default()
    };
    assert!(e.record(&s, &c, &done));
    assert_eq!(e.turns().len(), 1);
    e.set_target(Language::new("de"));
    assert!(e.turns().is_empty());
    let sys = e.prepare(&s).system;
    assert!(sys.starts_with(&system_prompt_for(&Language::new("de"), Default::default())));
    assert!(
        sys.ends_with("\n\nThe text is from a manga page."),
        "the note stays"
    );
    e.set_target(Language::new("en"));
    assert!(e.prepare(&s).system.starts_with(SYSTEM_PROMPT));
}
