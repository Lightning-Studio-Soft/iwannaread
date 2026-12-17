//! The context engine's prompt shape (report: "The context engine is an
//! append-only, cache-friendly prompt").
//!
//! | Block | Contents                                   | Caching                              |
//! |-------|--------------------------------------------|--------------------------------------|
//! | A     | static system prompt                       | breakpoint 1, never changes          |
//! | B     | per-game glossary, `JP \| EN \| notes`     | breakpoint 2 (with C)                |
//! | C     | scene summary                              | breakpoint 2 (with B)                |
//! | D     | recent turns as user/assistant pairs       | grows append-only; dropped in batches|
//!
//! The newest line goes last, so every request is the previous request plus
//! the previous answer plus one new user turn: a pure append, which is what
//! prefix caches (Anthropic prompt caching, llama.cpp `cache_prompt`) reuse.

use crate::eval::{Line, Scene};

/// Block A. Kept free of eval-set names so it doesn't leak references.
pub const SYSTEM_PROMPT: &str = "\
You are a professional localizer whose primary goal is to translate Japanese visual novel and game text into natural English. Use colloquial or slang vocabulary when it makes the translation more accurate. Always respond in English.

## Output contract
- You receive one Japanese line at a time. Reply with the English translation of that line only.
- Output exactly one line of plain text: no speaker name, no quotation marks around the whole line, no brackets, no notes, no romaji, no explanations, no alternatives.
- Never answer, continue or comment on the dialogue. Translate it, even when it is a question addressed to \"you\".
- If the line is only a sound effect or a shout, render it naturally in English.

## Input format
- Dialogue lines arrive as Name「text」, where Name is the speaker shown in the game's name box. Translate only the text inside the brackets. Use the speaker's identity from the glossary for gender, register and pronouns.
- Lines without a name are narration or inner monologue. Keep the narrator's person and tense consistent with earlier narration; first-person past tense is common.
- The text may come from OCR and may contain misrecognised kana or kanji (ソ/ン, シ/ツ, ー/一, 力/カ, 口/ロ, へ/ヘ), stray furigana, or broken line breaks. Silently infer the intended text; never mention the errors.

## Register and voice
- Match the speaker's register. Casual speech between friends sounds casual. Keigo becomes polite, formal English without sounding stiff. Rough or delinquent speech becomes blunt, slangy English. Archaic, royal or samurai speech becomes old-fashioned or elevated English. Regional dialect becomes warm, folksy English rather than a caricature.
- Keep each character's voice consistent from line to line.
- Keep stutters (し、失礼 → I-I'm sorry), trailing ellipses (…… → ...), dashes for interrupted speech (―― → —), and the original exclamation and question marks.
- Do not add content that is not in the line, and do not drop meaning. Keep jokes and wordplay working in English where you can.

## Names, honorifics and terms
- Always use the glossary spelling for names and terms. For names not in the glossary, use standard Hepburn romanisation without macrons.
- Honorific policy: KEEP. Keep Japanese name suffixes in romanised form after names: -san, -kun, -chan, -senpai, -sensei, -sama, -dono (for example Tanaka-san, Yuki-chan). 先輩 and 先生 used alone as a form of address become Senpai and Sensei. お兄ちゃん and お姉ちゃん used as a form of address become Onii-chan and Onee-chan.
- Translate titles and kinship terms used on their own (会長 → President, 陛下 → Your Majesty, 母さん → Mom).
- Never add an honorific that is not in the Japanese line.

## Context
- The glossary, the scene summary and the earlier turns are context only. Use them to work out who is speaking to whom, omitted subjects, gender and running jokes, and to keep terminology consistent. Translate only the newest line.";

/// Render a source line the way a text hooker or OCR + name box presents it.
pub fn render_source(line: &Line) -> String {
    if line.is_narration() {
        line.ja.clone()
    } else {
        format!("{}「{}」", line.speaker, line.ja)
    }
}

/// Blocks B and C for a scene.
pub fn scene_block(scene: &Scene) -> String {
    let mut s = String::from("## Glossary (JP | EN | notes)\n");
    for g in &scene.glossary {
        s.push_str(&format!("{} | {} | {}\n", g.ja, g.en, g.notes));
    }
    s.push_str("\n## Scene summary\n");
    s.push_str(&scene.summary);
    s
}

/// One completed turn of block D.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    pub user: String,
    pub assistant: String,
}

/// A fully assembled request, independent of the backend's wire format.
#[derive(Clone, Debug)]
pub struct Prompt {
    /// Block A (optionally prefixed by a cache-busting nonce in cold mode).
    pub system: String,
    /// Blocks B + C.
    pub scene: String,
    /// Block D.
    pub turns: Vec<Turn>,
    /// The line to translate, rendered.
    pub current: String,
    /// Extra fields some backends need (DeepL builds its own context).
    pub current_line: Line,
    pub previous_lines: Vec<Line>,
    pub scene_summary: String,
}

/// Block D's window: keep at most `max_turns` turns; when that is exceeded,
/// drop old turns in one batch down to `drop_to`, so the cache misses once
/// per batch instead of on every line.
#[derive(Clone, Copy, Debug)]
pub struct Window {
    pub max_turns: usize,
    pub drop_to: usize,
}

impl Window {
    /// Given `n` available turns and the current window start, return the new start.
    pub fn start(&self, n: usize, start: usize) -> usize {
        if n - start > self.max_turns {
            n - self.drop_to
        } else {
            start
        }
    }
}

/// Text used to mark cold-mode requests: a unique prefix defeats every prefix cache.
pub fn nonce_prefix(nonce: &str) -> String {
    format!("[request {nonce}]\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_drops_in_batches() {
        let w = Window {
            max_turns: 10,
            drop_to: 5,
        };
        let mut start = 0;
        let mut starts = Vec::new();
        for n in 0..=22 {
            start = w.start(n, start);
            starts.push(start);
            assert!(n - start <= 10);
        }
        // Grows to 10 turns, drops to 5 at n = 11, grows again, drops at n = 16 + 1.
        assert_eq!(starts[10], 0);
        assert_eq!(starts[11], 6);
        assert_eq!(starts[16], 6);
        assert_eq!(starts[17], 12);
    }

    #[test]
    fn system_prompt_has_no_eval_names() {
        for name in ["Haruto", "Mio", "Kaede", "Koharu", "Liese", "MINERVA"] {
            assert!(!SYSTEM_PROMPT.contains(name), "{name}");
        }
    }
}
