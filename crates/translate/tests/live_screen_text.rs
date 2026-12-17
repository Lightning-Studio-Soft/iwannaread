//! Live check: on-screen game text (menus, buttons, titles, notices) through
//! Claude Haiku 5.5 on OpenRouter, the way area mode sends it: one block at a
//! time, no speaker. On Fedora KDE, Claude answered some such blocks with
//! commentary ("This is on-screen text, a product tagline. Translate it as…",
//! "Please send the Japanese line…") instead of a translation
//! (docs/phase2/fedora.md). Ignored by default; run with
//!
//! ```sh
//! set -a; . ./.env; set +a
//! IWR_LIVE_OUT=.cache/live-screen nix develop -c cargo test -p iwr-translate \
//!   --test live_screen_text -- --ignored --nocapture
//! ```
//!
//! Writes `<IWR_LIVE_OUT>.jsonl`: each text, the shown answer, the raw
//! answer and the cleaner's issues. `IWR_LIVE_ROUNDS` repeats the set (2).

// Test helpers outside #[test] functions unwrap freely, like the tests themselves.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;

use futures::StreamExt;
use iwr_core::{Generation, Segment};
use iwr_translate::context::{ContextConfig, ContextEngine};
use iwr_translate::{
    ApiKey, Delta, GlossaryEntry, OpenAiCompatConfig, OpenAiCompatTranslator, TranslationSession,
};
use serde_json::json;

/// Japanese menu text in the shapes OCR reads from a game's screens
/// (run-together labels, a stray bracket, a misread first character):
/// generic menu words, with names and titles made up for this test.
const SCREEN_TEXT: [&str; 20] = [
    "「星降る庭-MidnightBloom-」オリジナルのストーリーを楽しめます",
    "選択R表示切替メニューログ表示決定",
    "ーヘルプ",
    "ストーリー",
    "コレクション",
    "ムーンダッシュ!!",
    "スターショット",
    "+オプション",
    "俺が一葉（Garden remix)",
    "Night Owls!!! 桜井一葉（CV.テスト）",
    "ステージ選択選択パネル選択フリープレイ記録確認決定戻る",
    "※画面は開発中のものです。実際の製品とは異なる場合があります。",
    "【港町でも人助[け】",
    "楽ャレンジ 0/13 2詳細",
    "スキンアルバム",
    "進化前",
    "進化後",
    "解放",
    "残り時間",
    "到達ポイント",
];

/// An answer that talks about the text or the task instead of translating it.
/// The OpenRouter model under test: `IWR_OPENROUTER_MODEL`, Claude Haiku 5.5
/// by default.
fn model() -> String {
    std::env::var("IWR_OPENROUTER_MODEL")
        .unwrap_or_else(|_| iwr_translate::OPENROUTER_HAIKU.to_owned())
}

/// A local `llama-server` at `IWR_LIVE_LLAMA_URL` (its model named by
/// `IWR_OPENROUTER_MODEL`, for the record), with the app's local preset; else
/// the OpenRouter model.
fn config() -> OpenAiCompatConfig {
    match std::env::var("IWR_LIVE_LLAMA_URL") {
        Ok(url) => OpenAiCompatConfig::llama_cpp(url, model()),
        Err(_) => OpenAiCompatConfig::openrouter(&model()),
    }
}

fn commentary(answer: &str) -> bool {
    let a = answer.to_lowercase();
    [
        "japanese",
        "translat",
        "on-screen",
        "this is ",
        "i'm sorry",
        "please send",
        "narration",
        "tagline",
        "ui text",
        "the text",
        "the line",
    ]
    .iter()
    .any(|m| a.contains(m))
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs OPENROUTER_API_KEY and the network; costs well under $0.01"]
async fn screen_text_is_translated_not_described() {
    let key = std::env::var("OPENROUTER_API_KEY").expect("OPENROUTER_API_KEY");
    let out = std::env::var("IWR_LIVE_OUT")
        .unwrap_or_else(|_| format!("{}/../../target/live-screen", env!("CARGO_MANIFEST_DIR")));
    let rounds: usize = std::env::var("IWR_LIVE_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2);
    let translator = OpenAiCompatTranslator::new(Some(ApiKey::new(&key)), config());
    let mut f = std::io::BufWriter::new(std::fs::File::create(format!("{out}.jsonl")).unwrap());
    let mut bad = Vec::new();
    let mut g = 0u64;
    for round in 0..rounds {
        // A fresh session per round, as after a restart of the app.
        let session = TranslationSession::new(
            translator.clone(),
            ContextEngine::new(ContextConfig::default()),
        );
        session.engine().add_glossary(vec![
            GlossaryEntry::new(
                "桜井一葉",
                "Kazuha Sakurai",
                "Night Owls!!!, eldest brother",
            ),
            GlossaryEntry::new("一葉", "Kazuha", "Kazuha Sakurai"),
        ]);
        for text in SCREEN_TEXT {
            g += 1;
            let mut s = session.translate(Generation(g), Segment::new(text));
            let (mut shown, mut raw, mut issues, mut error) =
                (String::new(), String::new(), Vec::new(), None);
            while let Some(item) = s.next().await {
                match item {
                    Ok(Delta::Text(t)) => shown.push_str(&t),
                    Ok(Delta::Done(c)) => {
                        raw = c.raw.clone();
                        issues = c.issues.iter().map(|i| format!("{i:?}")).collect();
                    }
                    Err(e) => error = Some(e.to_string()),
                }
            }
            let is_commentary = commentary(&shown);
            if is_commentary || error.is_some() {
                bad.push(format!("{text} → {shown} ({error:?})"));
            }
            eprintln!("{}{text} → {shown}", if is_commentary { "!! " } else { "" });
            let r = json!({"round": round, "text": text, "shown": shown, "raw": raw,
                           "issues": issues, "commentary": is_commentary, "error": error});
            writeln!(f, "{r}").unwrap();
        }
    }
    f.flush().unwrap();
    assert!(
        bad.is_empty(),
        "{} answers were not translations: {bad:#?}",
        bad.len()
    );
}

/// The blocks OCR read from a rhythm game's pause dialog on the console,
/// through a USB capture card, in the order the pipeline sent them
///.
const PAUSE_DIALOG: [&str; 6] = [
    "一時停止",
    "ゲームを中断しますか？ ※セーブしていない進行は失われます",
    "中断",
    "再開",
    "-ヘルプ",
    "選択決定",
];

/// Area mode sends a short label after the rest of its screen, between
/// `<screen>` tags that explain themselves. Sent alone, 中断 came back as
/// "Interruption" and 選択決定 as "Choice Confirmed". A `(On screen: a / b)`
/// note explained in the system prompt instead turned the heading 一時停止
/// into "Quit" and got "-ヘルプ" answered with the note. Run like the test above, with
/// `--test live_screen_text screen_labels -- --ignored`.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "live: needs OPENROUTER_API_KEY and the network; costs well under $0.01"]
async fn screen_labels_are_read_with_the_rest_of_the_screen() {
    let key = std::env::var("OPENROUTER_API_KEY").expect("OPENROUTER_API_KEY");
    let out = std::env::var("IWR_LIVE_OUT").unwrap_or_else(|_| {
        format!(
            "{}/../../target/live-screen-labels",
            env!("CARGO_MANIFEST_DIR")
        )
    });
    let rounds: usize = std::env::var("IWR_LIVE_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(2);
    let translator = OpenAiCompatTranslator::new(Some(ApiKey::new(&key)), config());
    let mut f = std::io::BufWriter::new(std::fs::File::create(format!("{out}.jsonl")).unwrap());
    let mut bad = Vec::new();
    let mut g = 0u64;
    for round in 0..rounds {
        // The pipeline sends a screen's blocks side by side, so none sees
        // another's answer: a fresh session for each block does the same.
        for (i, text) in PAUSE_DIALOG.iter().enumerate() {
            let session = TranslationSession::new(
                translator.clone(),
                ContextEngine::new(ContextConfig::default()),
            );
            let mut seg = Segment::new(*text);
            // As the pipeline does: only a label of 12 characters or fewer
            // gets the rest of the screen (`rest_of_screen`).
            if text.chars().filter(|c| !c.is_whitespace()).count() <= 12 {
                seg.screen = PAUSE_DIALOG
                    .iter()
                    .enumerate()
                    .filter(|&(j, _)| j != i)
                    .map(|(_, t)| t.to_string())
                    .collect();
            }
            g += 1;
            let mut s = session.translate(Generation(g), seg);
            let (mut shown, mut raw, mut error) = (String::new(), String::new(), None);
            while let Some(item) = s.next().await {
                match item {
                    Ok(Delta::Text(t)) => shown.push_str(&t),
                    Ok(Delta::Done(c)) => raw = c.raw.clone(),
                    Err(e) => error = Some(e.to_string()),
                }
            }
            let a = shown.to_lowercase();
            let expected: &[&str] = match *text {
                // The heading keeps its own meaning: once it came back as
                // "Quit", the question's.
                "一時停止" => &["pause"],
                "中断" => &["quit", "stop", "end", "abort", "exit", "suspend", "leave"],
                "再開" => &["resume", "continue"],
                "-ヘルプ" => &["help"],
                "選択決定" => &["select", "confirm"],
                _ => &[],
            };
            let wrong = commentary(&shown)
                || a.contains("on screen")
                || a.contains("screen>")
                || a.contains(" / ")
                || (!expected.is_empty() && !expected.iter().any(|e| a.contains(e)));
            if wrong || error.is_some() {
                bad.push(format!("{text} → {shown} ({error:?})"));
            }
            eprintln!("{}{text} → {shown}", if wrong { "!! " } else { "" });
            let r = json!({"round": round, "text": text, "shown": shown, "raw": raw,
                           "wrong": wrong, "error": error});
            writeln!(f, "{r}").unwrap();
        }
    }
    f.flush().unwrap();
    assert!(bad.is_empty(), "{} labels were wrong: {bad:#?}", bad.len());
}
