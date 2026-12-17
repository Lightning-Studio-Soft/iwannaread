//! The context engine: an append-only, cache-friendly prompt in four blocks
//! (design report, "The context engine is an append-only, cache-friendly prompt").
//!
//! | Block | Contents | When it changes |
//! |---|---|---|
//! | A | static system prompt: role, output contract, register rules, honorific policy, "input is OCR" | never within a session |
//! | B | glossary (`JP \| EN \| notes`), only terms that have appeared | at a rebase |
//! | C | 100–200-token scene summary, refreshed by a background call every `summary_every` lines | at a rebase |
//! | D | the last `keep_turns`..`max_turns` turns as user/assistant pairs, speaker in the user turn | grows by one turn per line; old turns are dropped in a batch at a rebase |
//!
//! Every request is the previous request plus its answer plus one new user
//! turn, so prefix caches (Anthropic prompt caching, llama.cpp `cache_prompt`)
//! reuse everything before the new line. All changes to the prefix are deferred
//! to a *rebase*, which happens when block D reaches `max_turns` (it is cut to
//! `keep_turns` in one batch) or when a scene begins. At a rebase, glossary
//! terms seen since the last one move into block B and a pending summary
//! replaces block C, so the cache misses once per rebase instead of once per
//! change.
//!
//! Between rebases, a glossary term that appears for the first time is injected
//! into that line's user turn as a `(New terms: …)` note, which stays in block D
//! like any other turn: the term is in context immediately and the cached
//! prefix is untouched.

use std::collections::HashMap;

use iwr_core::{Language, Segment};

use crate::clean::{CleanContext, FormatIssue, clean_answer};
use crate::{Completion, Context};

/// The trimmed name-box text, if the line has a speaker.
fn speaker_of(segment: &Segment) -> Option<&str> {
    segment
        .speaker
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// One glossary entry, `JP | EN | notes`. Split full names into separate
/// surname and given-name entries (GalTransl's advice), so a line that uses
/// only one of them still matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlossaryEntry {
    /// The source term as it appears in game text, e.g. `美緒`.
    pub source: String,
    /// The fixed translation, e.g. `Mio`.
    pub target: String,
    /// A short note: gender, role, how others address them. Keep it short to
    /// avoid hallucinated additions.
    pub note: String,
    /// The source is also an ordinary word (日向 "a sunny spot" is a surname too):
    /// translators without a prompt replace it only where it stands alone,
    /// such as a name box, never inside a sentence. Models still get it.
    pub also_a_word: bool,
}

impl GlossaryEntry {
    pub fn new(
        source: impl Into<String>,
        target: impl Into<String>,
        note: impl Into<String>,
    ) -> Self {
        Self {
            source: source.into(),
            target: target.into(),
            note: note.into(),
            also_a_word: false,
        }
    }

    /// Mark the source as also an ordinary word (see [`Self::also_a_word`]).
    pub fn also_a_word(mut self) -> Self {
        self.also_a_word = true;
        self
    }

    fn render(&self) -> String {
        format!("{} | {} | {}", self.source, self.target, self.note)
    }
}

/// One completed line in block D.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    /// The name-box speaker, `None` for narration.
    pub speaker: Option<String>,
    /// The source text of the line.
    pub source: String,
    /// Glossary entries injected into this turn because they first appeared here.
    pub notes: Vec<GlossaryEntry>,
    /// The other text on screen with the line (area mode), sent as a note.
    pub screen: Vec<String>,
    /// The cleaned translation (never with a speaker label or wrapping quotes).
    pub assistant: String,
}

impl Turn {
    /// The user message for this turn, exactly as it was sent.
    pub fn user_message(&self) -> String {
        render_user_turn(
            self.speaker.as_deref(),
            &self.source,
            &self.notes,
            &self.screen,
        )
    }
}

/// How Japanese name suffixes are translated (block A).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HonorificPolicy {
    /// Keep -san, -kun, -chan, -senpai, -sensei, -sama, -dono.
    #[default]
    Keep,
    /// Drop them and convey the relationship in English instead.
    Drop,
}

macro_rules! system_prompt {
    ($honorifics:literal) => {
        concat!(
            "You are a professional localizer whose primary goal is to translate Japanese visual novel and game text into natural English. Use colloquial or slang vocabulary when it makes the translation more accurate. Always respond in English.

## Output contract
- You receive one Japanese line at a time. Reply with the English translation of that line only.
- Output exactly one line of plain text. Never write the speaker's name: the name box is metadata, not part of the line. No quotation marks around the whole line, no brackets, no notes, no romaji, no explanations, no alternatives.
- Example: for 美咲「おはよう！」 reply with Morning! and never with Misaki: Morning!, Misaki, \"Morning!\" or \"Morning!\".
- Never answer, continue or comment on the dialogue. Translate it, even when it is a question addressed to \"you\".
- Never say what kind of text a line is or how you translate it; the reply is the translation and nothing else.
- If the line is only a sound effect or a shout, render it naturally in English.

## Input format
- Dialogue lines arrive as Name「text」, where Name is the speaker shown in the game's name box. Translate only the text inside the brackets. Use the speaker's identity from the glossary for gender, register and pronouns.
- 「」 with no name before them are quotation marks around a title or a term, not dialogue: translate the whole line, the quoted part included.
- Lines without a name are narration or inner monologue. Keep the narrator's person and tense consistent with earlier narration; first-person past tense is common.
- Some lines are on-screen text instead: menu items, buttons, labels, song or chapter titles, notices. Translate them as short English text of the same kind (決定 → Confirm), keep names and English words as they are, and reply with that translation only, never with a description of the text.
- A line may start with a (New terms: …) note listing glossary entries that first appear in it. Use those spellings; never translate or repeat the note.
- The text comes from OCR and may contain misrecognised kana or kanji (ソ/ン, シ/ツ, ー/一, 力/カ, 口/ロ, へ/ヘ), stray furigana, or broken line breaks. Silently infer the intended text; never mention the errors.

## Register and voice
- Match the speaker's register. Casual speech between friends sounds casual. Keigo becomes polite, formal English without sounding stiff. Rough or delinquent speech becomes blunt, slangy English. Archaic, royal or samurai speech becomes old-fashioned or elevated English. Regional dialect becomes warm, folksy English rather than a caricature.
- Keep each character's voice consistent from line to line.
- Keep stutters (し、失礼 → I-I'm sorry), trailing ellipses (…… → ...), dashes for interrupted speech (―― → —), and the original exclamation and question marks.
- Do not add content that is not in the line, and do not drop meaning. Keep jokes and wordplay working in English where you can.

## Names, honorifics and terms
- Always use the glossary spelling for names and terms. For names not in the glossary, use standard Hepburn romanisation without macrons.
",
            $honorifics,
            "
- Translate titles and kinship terms used on their own (会長 → President, 陛下 → Your Majesty, 母さん → Mom).

## Context
- The glossary, the scene summary and the earlier turns are context only. Use them to work out who is speaking to whom, omitted subjects, gender and running jokes, and to keep terminology consistent. Translate only the newest line."
        )
    };
}

/// Block A with the default honorific policy ([`HonorificPolicy::Keep`]).
/// It holds no eval-set names, so it doesn't leak references.
pub const SYSTEM_PROMPT: &str = system_prompt!(
    "- Honorific policy: KEEP. Keep Japanese name suffixes in romanised form after names: -san, -kun, -chan, -senpai, -sensei, -sama, -dono (for example Tanaka-san, Yuki-chan). 先輩 and 先生 used alone as a form of address become Senpai and Sensei. お兄ちゃん and お姉ちゃん used as a form of address become Onii-chan and Onee-chan.
- Never add an honorific that is not in the Japanese line."
);

const SYSTEM_PROMPT_DROP_HONORIFICS: &str = system_prompt!(
    "- Honorific policy: DROP. Do not keep Japanese name suffixes (-san, -kun, -chan, -senpai, -sensei, -sama, -dono); convey politeness, closeness or rank through English word choice, or use Mr./Ms./Sir/Lady where English would. 先輩 used alone becomes the person's name or a natural English address; 先生 used alone becomes Teacher, Doctor or the person's name as fits. お兄ちゃん and お姉ちゃん used as a form of address become big brother and big sister, or the person's name."
);

/// Block A for a given honorific policy.
pub fn system_prompt(policy: HonorificPolicy) -> &'static str {
    match policy {
        HonorificPolicy::Keep => SYSTEM_PROMPT,
        HonorificPolicy::Drop => SYSTEM_PROMPT_DROP_HONORIFICS,
    }
}

/// Blocks B and C as one text block (empty when both are empty).
pub fn render_scene_block(glossary: &[GlossaryEntry], summary: Option<&str>) -> String {
    let mut s = String::new();
    if !glossary.is_empty() {
        s.push_str("## Glossary (JP | EN | notes)\n");
        for g in glossary {
            s.push_str(&g.render());
            s.push('\n');
        }
    }
    if let Some(summary) = summary.map(str::trim).filter(|s| !s.is_empty()) {
        if !s.is_empty() {
            s.push('\n');
        }
        s.push_str("## Scene summary\n");
        s.push_str(summary);
    }
    s.trim_end().to_string()
}

/// What the `<screen>` note says about itself. It explains itself, so the
/// system prompt, tuned for dialogue, stays as it was.
const SCREEN_NOTE: &str = "the rest of this screen, for context only: use it to tell what a short label means here, and translate only the line after </screen>";

/// A user turn: an optional `(New terms: …)` note, an optional
/// `<screen>…</screen>` block with the other text shown with the line, then
/// `Name「text」` for dialogue or the bare text for narration.
pub fn render_user_turn(
    speaker: Option<&str>,
    text: &str,
    notes: &[GlossaryEntry],
    screen: &[String],
) -> String {
    let mut s = String::new();
    if !notes.is_empty() {
        let terms: Vec<String> = notes
            .iter()
            .map(|n| {
                if n.note.trim().is_empty() {
                    format!("{} = {}", n.source, n.target)
                } else {
                    format!("{} = {} ({})", n.source, n.target, n.note)
                }
            })
            .collect();
        s.push_str(&format!("(New terms: {})\n", terms.join("; ")));
    }
    let shown: Vec<String> = screen
        .iter()
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|t| !t.is_empty())
        .collect();
    if !shown.is_empty() {
        s.push_str(&format!(
            "<screen note=\"{SCREEN_NOTE}\">\n{}\n</screen>\n",
            shown.join("\n")
        ));
    }
    match speaker.map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => s.push_str(&format!("{name}「{}」", text.trim())),
        None => s.push_str(text.trim()),
    }
    s
}

impl Context {
    /// Blocks B and C rendered as one text block.
    pub fn scene_block(&self) -> String {
        render_scene_block(&self.glossary, self.scene_summary.as_deref())
    }
}

/// Context engine settings.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextConfig {
    /// Block D grows to this many turns before a batch drop (design: 10–20).
    pub max_turns: usize,
    /// A batch drop keeps this many of the newest turns.
    pub keep_turns: usize,
    /// Ask for a new scene summary after this many lines (design: 40–60).
    pub summary_every: usize,
    /// At most this many entries stay in block B; the oldest go first.
    pub max_glossary: usize,
    pub honorifics: HonorificPolicy,
    /// The language the model translates into: block A is written for it
    /// ([`crate::prompt::system_prompt_for`]).
    pub target: Language,
}

impl Default for ContextConfig {
    fn default() -> Self {
        Self {
            max_turns: 20,
            keep_turns: 10,
            summary_every: 50,
            max_glossary: 64,
            honorifics: HonorificPolicy::Keep,
            target: Language::new("en"),
        }
    }
}

/// Counters for evidence and debugging.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EngineStats {
    pub lines_recorded: u64,
    pub rebases: u64,
    pub batch_drops: u64,
    pub summaries_applied: u64,
}

/// Input for a scene-summary refresh (block C).
#[derive(Debug, Clone, PartialEq)]
pub struct SummaryRequest {
    pub previous: Option<String>,
    pub glossary: Vec<GlossaryEntry>,
    /// The lines since the previous summary, oldest first.
    pub lines: Vec<Turn>,
}

/// System prompt for the background summary call.
pub const SUMMARY_PROMPT: &str = "You keep a running summary of a Japanese visual novel scene for the translator who is translating it line by line. Write 60 to 120 words of plain English prose, with no lists, headings or quotation of whole lines: where the scene takes place, who is present (use the English spellings given), what has happened so far, how the characters relate and talk to each other, and any open questions. Keep facts from the previous summary that still matter and drop ones that no longer do. Reply with the summary only.";

impl SummaryRequest {
    /// The user message for the summary call.
    pub fn user_message(&self) -> String {
        let mut s = String::new();
        s.push_str("Previous summary:\n");
        s.push_str(self.previous.as_deref().unwrap_or("(none yet)"));
        if !self.glossary.is_empty() {
            s.push_str("\n\nNames and terms (JP = EN):\n");
            for g in &self.glossary {
                s.push_str(&format!("{} = {}\n", g.source, g.target));
            }
        }
        s.push_str("\n\nNew lines (source → translation):\n");
        for t in &self.lines {
            let src = match &t.speaker {
                Some(n) => format!("{n}「{}」", t.source),
                None => t.source.clone(),
            };
            s.push_str(&format!("{src} → {}\n", t.assistant));
        }
        s.trim_end().to_string()
    }
}

/// Builds each line's [`Context`] and records finished lines. Not thread-safe
/// by itself; [`crate::TranslationSession`] wraps it in a mutex.
#[derive(Debug, Clone)]
pub struct ContextEngine {
    config: ContextConfig,
    system: String,
    /// A preset's note after the system prompt (empty: none).
    source_note: String,
    /// Every known entry for the current game, in the order added.
    dictionary: Vec<GlossaryEntry>,
    /// Block B: indices into `dictionary`, in the order they entered block B.
    block_b: Vec<usize>,
    /// Entries introduced through user-turn notes since the last rebase.
    introduced: Vec<usize>,
    summary: Option<String>,
    pending_summary: Option<String>,
    turns: Vec<Turn>,
    since_summary: Vec<Turn>,
    summary_in_flight: bool,
    /// Name-box text -> labels the model has echoed for that speaker.
    learned_labels: HashMap<String, Vec<String>>,
    stats: EngineStats,
}

impl Default for ContextEngine {
    fn default() -> Self {
        Self::new(ContextConfig::default())
    }
}

impl ContextEngine {
    pub fn new(config: ContextConfig) -> Self {
        let config = ContextConfig {
            keep_turns: config.keep_turns.min(config.max_turns),
            ..config
        };
        Self {
            system: crate::prompt::system_prompt_for(&config.target, config.honorifics),
            source_note: String::new(),
            config,
            dictionary: Vec::new(),
            block_b: Vec::new(),
            introduced: Vec::new(),
            summary: None,
            pending_summary: None,
            turns: Vec::new(),
            since_summary: Vec::new(),
            summary_in_flight: false,
            learned_labels: HashMap::new(),
            stats: EngineStats::default(),
        }
    }

    pub fn config(&self) -> &ContextConfig {
        &self.config
    }

    pub fn stats(&self) -> EngineStats {
        self.stats
    }

    /// Block D as it stands.
    pub fn turns(&self) -> &[Turn] {
        &self.turns
    }

    /// Block C as it stands (a refreshed summary waits for the next rebase).
    pub fn summary(&self) -> Option<&str> {
        self.summary.as_deref()
    }

    /// Block B as it stands.
    pub fn block_b(&self) -> Vec<GlossaryEntry> {
        self.block_b
            .iter()
            .map(|&i| self.dictionary[i].clone())
            .collect()
    }

    /// Say what kind of text this is (a preset's note, e.g. a manga page),
    /// after the system prompt. The prompt is written for visual novels and
    /// games; a note says when the text is something else. Empty: nothing.
    pub fn set_source_note(&mut self, note: &str) {
        self.source_note = note.trim().to_string();
        self.rebuild_system();
    }

    /// Translate into `target` from now on: block A is rewritten for it
    /// (with the source note after it). The cache misses once, at the next
    /// request; glossary entries and block D are kept.
    pub fn set_target(&mut self, target: Language) {
        if self.config.target != target {
            self.config.target = target;
            // Earlier answers are in the old language: shown to the model
            // under the new prompt they would pull it back.
            self.turns.clear();
            self.rebuild_system();
        }
    }

    /// The language the model translates into.
    pub fn target(&self) -> &Language {
        &self.config.target
    }

    fn rebuild_system(&mut self) {
        self.system = crate::prompt::system_prompt_for(&self.config.target, self.config.honorifics);
        if !self.source_note.is_empty() {
            self.system.push_str("\n\n");
            self.system.push_str(&self.source_note);
        }
    }

    /// Add glossary entries for the game (e.g. seeded from VNDB character
    /// names). Entries are appended; an entry whose source is already known is
    /// ignored. They enter the prompt only when they appear in a line.
    pub fn add_glossary(&mut self, entries: impl IntoIterator<Item = GlossaryEntry>) {
        for e in entries {
            if e.source.trim().is_empty() || self.dictionary.iter().any(|d| d.source == e.source) {
                continue;
            }
            self.dictionary.push(e);
        }
    }

    /// Start a scene: block D is cleared, block C becomes `summary`, and terms
    /// seen so far fold into block B. Pre-warm the cache with
    /// [`prewarm_context`](Self::prewarm_context) right after.
    pub fn begin_scene(&mut self, summary: Option<String>) {
        self.turns.clear();
        self.since_summary.clear();
        self.pending_summary = None;
        self.summary = summary
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.fold_terms();
        self.stats.rebases += 1;
    }

    /// The context to pre-warm: blocks A to C, no turns.
    pub fn prewarm_context(&self) -> Context {
        Context {
            system: self.system.clone(),
            glossary: self.block_b(),
            scene_summary: self.summary.clone(),
            turns: Vec::new(),
            new_terms: Vec::new(),
            speaker_labels: Vec::new(),
            line_terms: Vec::new(),
        }
    }

    /// Build the context for the next line. When block D is full this first
    /// rebases: drops old turns in one batch, folds new terms into block B and
    /// applies a pending summary.
    pub fn prepare(&mut self, segment: &Segment) -> Context {
        if self.turns.len() >= self.config.max_turns {
            self.rebase();
        }
        let new_terms = self
            .new_terms_in(segment)
            .into_iter()
            .map(|i| self.dictionary[i].clone())
            .collect();
        let speaker_labels = speaker_of(segment)
            .and_then(|s| self.learned_labels.get(s))
            .cloned()
            .unwrap_or_default();
        let speaker = segment.speaker.as_deref().unwrap_or("").trim();
        let line_terms = self
            .dictionary
            .iter()
            .filter(|e| {
                let src = e.source.trim();
                !src.is_empty() && (segment.text.contains(src) || speaker == src)
            })
            .cloned()
            .collect();
        Context {
            system: self.system.clone(),
            glossary: self.block_b(),
            scene_summary: self.summary.clone(),
            turns: self.turns.clone(),
            new_terms,
            speaker_labels,
            line_terms,
        }
    }

    /// Labels the model has echoed for `speaker` so far.
    pub fn learned_labels(&self, speaker: &str) -> &[String] {
        self.learned_labels
            .get(speaker)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }

    /// Record a finished line. `context` is the one [`prepare`](Self::prepare)
    /// returned for it. The assistant turn is the completion's history text
    /// cleaned once more (idempotent for this crate's backends, and a safety
    /// net for other [`crate::Translator`]s), so block D never holds a speaker
    /// label, wrapping quotes or a second line. An empty answer, or one cut
    /// off at the output limit ([`Completion::truncated`]), is not recorded.
    /// Returns whether a turn was added.
    pub fn record(
        &mut self,
        segment: &Segment,
        context: &Context,
        completion: &Completion,
    ) -> bool {
        // A cut-off answer would teach the model to stop mid-sentence.
        if completion.truncated() {
            return false;
        }
        let cleaned = clean_answer(
            completion.history_text(),
            &CleanContext::for_line(segment, context),
        );
        let answer = cleaned.text.trim();
        if answer.is_empty() {
            return false;
        }
        // Learn the labels the model echoes for this speaker, so later lines
        // can hold for them while streaming instead of showing them.
        if let Some(speaker) = speaker_of(segment) {
            for issue in completion.issues.iter().chain(&cleaned.issues) {
                if let FormatIssue::SpeakerLabelRemoved(l) = issue
                    && l != speaker
                {
                    let v = self.learned_labels.entry(speaker.to_string()).or_default();
                    if !v.iter().any(|x| x.eq_ignore_ascii_case(l)) {
                        v.push(l.clone());
                    }
                }
            }
        }
        for term in &context.new_terms {
            if let Some(i) = self.dictionary.iter().position(|d| d.source == term.source)
                && !self.block_b.contains(&i)
                && !self.introduced.contains(&i)
            {
                self.introduced.push(i);
            }
        }
        let turn = Turn {
            speaker: segment.speaker.clone().filter(|s| !s.trim().is_empty()),
            source: segment.text.trim().to_string(),
            notes: context.new_terms.clone(),
            screen: segment.screen.clone(),
            assistant: answer.to_string(),
        };
        self.since_summary.push(turn.clone());
        self.turns.push(turn);
        self.stats.lines_recorded += 1;
        true
    }

    /// True when enough lines have passed for a background summary refresh.
    pub fn summary_due(&self) -> bool {
        !self.summary_in_flight && self.since_summary.len() >= self.config.summary_every
    }

    /// When a refresh is due, take its request (marks it in flight).
    pub fn take_summary_request(&mut self) -> Option<SummaryRequest> {
        if !self.summary_due() {
            return None;
        }
        self.summary_in_flight = true;
        let mut glossary = self.block_b();
        glossary.extend(self.introduced.iter().map(|&i| self.dictionary[i].clone()));
        Some(SummaryRequest {
            previous: self
                .pending_summary
                .clone()
                .or_else(|| self.summary.clone()),
            glossary,
            lines: std::mem::take(&mut self.since_summary),
        })
    }

    /// A refreshed summary arrived. It replaces block C at the next rebase.
    pub fn apply_summary(&mut self, summary: String) {
        self.summary_in_flight = false;
        let s = summary.trim();
        if !s.is_empty() {
            self.pending_summary = Some(s.to_string());
        }
    }

    /// The summary call failed; a later line may ask again.
    pub fn summary_failed(&mut self) {
        self.summary_in_flight = false;
    }

    /// Batch-drop old turns and apply deferred prefix changes.
    pub fn rebase(&mut self) {
        let n = self.turns.len();
        if n > self.config.keep_turns {
            self.turns.drain(..n - self.config.keep_turns);
            self.stats.batch_drops += 1;
        }
        self.fold_terms();
        if let Some(s) = self.pending_summary.take() {
            self.summary = Some(s);
            self.stats.summaries_applied += 1;
        }
        self.stats.rebases += 1;
    }

    fn fold_terms(&mut self) {
        for i in std::mem::take(&mut self.introduced) {
            if !self.block_b.contains(&i) {
                self.block_b.push(i);
            }
        }
        let n = self.block_b.len();
        if n > self.config.max_glossary {
            self.block_b.drain(..n - self.config.max_glossary);
        }
    }

    /// Dictionary entries that appear in this line (text or speaker) and are
    /// in neither block B nor an earlier note.
    fn new_terms_in(&self, segment: &Segment) -> Vec<usize> {
        let speaker = segment.speaker.as_deref().unwrap_or("").trim();
        self.dictionary
            .iter()
            .enumerate()
            .filter(|(i, e)| {
                let src = e.source.trim();
                let appears = segment.text.contains(src)
                    || (!speaker.is_empty()
                        && (speaker == src || speaker.contains(src) || src.contains(speaker)));
                appears && !self.block_b.contains(i) && !self.introduced.contains(i)
            })
            .map(|(i, _)| i)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(speaker: Option<&str>, text: &str) -> Segment {
        let mut s = Segment::new(text);
        s.speaker = speaker.map(str::to_string);
        s
    }

    fn done(text: &str) -> Completion {
        Completion {
            text: text.into(),
            raw: text.into(),
            ..Completion::default()
        }
    }

    fn engine(max: usize, keep: usize) -> ContextEngine {
        let mut e = ContextEngine::new(ContextConfig {
            max_turns: max,
            keep_turns: keep,
            summary_every: 4,
            ..ContextConfig::default()
        });
        e.add_glossary([
            GlossaryEntry::new("美緒", "Mio", "childhood friend, female"),
            GlossaryEntry::new("遥斗", "Haruto", "protagonist, male"),
            GlossaryEntry::new("委員長", "class rep", "Akane Hoshino"),
        ]);
        e
    }

    /// Run one line through prepare + record and return its context.
    fn line(e: &mut ContextEngine, speaker: Option<&str>, text: &str, answer: &str) -> Context {
        let s = seg(speaker, text);
        let c = e.prepare(&s);
        assert!(e.record(&s, &c, &done(answer)));
        c
    }

    #[test]
    fn system_prompt_has_no_eval_names() {
        for p in [SYSTEM_PROMPT, SYSTEM_PROMPT_DROP_HONORIFICS] {
            for name in [
                "Haruto", "Mio", "Kaede", "Koharu", "Liese", "MINERVA", "美緒", "遥斗",
            ] {
                assert!(!p.contains(name), "{name}");
            }
            assert!(p.contains("OCR"), "block A must carry the OCR note");
            assert!(p.contains("Output contract"));
        }
        assert!(SYSTEM_PROMPT.contains("Honorific policy: KEEP"));
        assert!(SYSTEM_PROMPT_DROP_HONORIFICS.contains("Honorific policy: DROP"));
    }

    #[test]
    fn requests_are_pure_appends_between_rebases() {
        let mut e = engine(6, 3);
        let mut prev: Option<Context> = None;
        for k in 0..6 {
            let c = line(
                &mut e,
                Some("美緒"),
                &format!("台詞{k}"),
                &format!("Line {k}"),
            );
            if let Some(p) = &prev {
                // Same A, B, C; D extends the previous D by exactly one turn.
                assert_eq!(c.system, p.system);
                assert_eq!(c.glossary, p.glossary);
                assert_eq!(c.scene_summary, p.scene_summary);
                assert_eq!(&c.turns[..p.turns.len()], &p.turns[..]);
                assert_eq!(c.turns.len(), p.turns.len() + 1);
            }
            prev = Some(c);
        }
    }

    #[test]
    fn block_d_drops_in_batches() {
        let mut e = engine(6, 3);
        let mut sizes = Vec::new();
        for k in 0..14 {
            let c = line(
                &mut e,
                None,
                &format!("地の文{k}"),
                &format!("Narration {k}"),
            );
            sizes.push(c.turns.len());
        }
        // Grows 0..=5, then the 7th request drops to 3, grows to 5, drops again...
        assert_eq!(sizes, [0, 1, 2, 3, 4, 5, 3, 4, 5, 3, 4, 5, 3, 4]);
        assert_eq!(e.stats().batch_drops, 3);
        // The kept turns are the newest ones, in order.
        let c = e.prepare(&seg(None, "x"));
        let kept: Vec<&str> = c.turns.iter().map(|t| t.assistant.as_str()).collect();
        assert_eq!(
            kept,
            [
                "Narration 9",
                "Narration 10",
                "Narration 11",
                "Narration 12",
                "Narration 13"
            ]
        );
        // The next one is a drop again: exactly the 3 newest survive.
        e.record(&seg(None, "x"), &c, &done("Narration 14"));
        let c = e.prepare(&seg(None, "y"));
        let kept: Vec<&str> = c.turns.iter().map(|t| t.assistant.as_str()).collect();
        assert_eq!(kept, ["Narration 12", "Narration 13", "Narration 14"]);
    }

    #[test]
    fn glossary_terms_are_injected_only_when_they_appear() {
        let mut e = engine(6, 3);
        let c = line(&mut e, None, "風が強かった。", "The wind was strong.");
        assert!(
            c.new_terms.is_empty() && c.glossary.is_empty(),
            "no term appears yet"
        );
        // The speaker's entry appears through the name box; 遥斗 through the text.
        let c = line(
            &mut e,
            Some("美緒"),
            "遥斗、またパンだけ？",
            "Haruto, just bread again?",
        );
        let names: Vec<&str> = c.new_terms.iter().map(|t| t.target.as_str()).collect();
        assert_eq!(names, ["Mio", "Haruto"]);
        assert!(
            c.glossary.is_empty(),
            "block B is untouched until the rebase"
        );
        let user = c.turns.first().map(Turn::user_message);
        assert_eq!(user.as_deref(), Some("風が強かった。"));
        // The note is part of the recorded user turn.
        let c = line(&mut e, Some("遥斗"), "うるさいな。", "Quit nagging.");
        assert!(c.new_terms.is_empty(), "already introduced through a note");
        assert_eq!(
            c.turns[1].user_message(),
            "(New terms: 美緒 = Mio (childhood friend, female); 遥斗 = Haruto (protagonist, male))\n美緒「遥斗、またパンだけ？」"
        );
        // Fill block D to force a rebase; the terms move into block B then.
        for k in 0..3 {
            line(&mut e, None, &format!("地の文{k}"), "x");
        }
        let c = e.prepare(&seg(None, "委員長が来た。"));
        let b: Vec<&str> = c.glossary.iter().map(|t| t.target.as_str()).collect();
        assert_eq!(b, ["Mio", "Haruto"]);
        assert_eq!(c.new_terms.len(), 1, "委員長 appears for the first time");
        assert!(c.scene_block().starts_with(
            "## Glossary (JP | EN | notes)\n美緒 | Mio | childhood friend, female\n遥斗 | Haruto |"
        ));
    }

    #[test]
    fn echoed_labels_are_learned_per_speaker() {
        let mut e = engine(6, 3);
        let s = seg(Some("竜二"), "おい。");
        let c = e.prepare(&s);
        assert!(c.speaker_labels.is_empty());
        // The display may have shown the label (unknown speaker); block D never does.
        assert!(e.record(&s, &c, &done("Ryuji: Oi.")));
        assert_eq!(e.turns()[0].assistant, "Oi.");
        assert_eq!(e.learned_labels("竜二"), ["Ryuji"]);
        assert_eq!(e.prepare(&s).speaker_labels, ["Ryuji"]);
        assert!(
            e.prepare(&seg(Some("美緒"), "ねえ"))
                .speaker_labels
                .is_empty()
        );
    }

    #[test]
    fn a_cancelled_line_does_not_introduce_its_terms() {
        let mut e = engine(6, 3);
        let s = seg(Some("美緒"), "ねえ");
        let c = e.prepare(&s);
        assert_eq!(c.new_terms.len(), 1);
        // Not recorded (superseded): the next line still gets the note.
        let c2 = e.prepare(&s);
        assert_eq!(c2.new_terms.len(), 1);
    }

    #[test]
    fn summary_refresh_is_deferred_to_the_next_rebase() {
        let mut e = engine(6, 3);
        e.begin_scene(Some("Lunch on the roof.".into()));
        for k in 0..4 {
            line(
                &mut e,
                Some("美緒"),
                &format!("台詞{k}"),
                &format!("Line {k}"),
            );
        }
        assert!(e.summary_due());
        let req = e.take_summary_request().unwrap();
        assert!(!e.summary_due(), "in flight");
        assert_eq!(req.previous.as_deref(), Some("Lunch on the roof."));
        assert_eq!(req.lines.len(), 4);
        assert!(req.user_message().contains("美緒「台詞0」 → Line 0"));
        e.apply_summary("Mio and Haruto argue about lunch.".into());
        let c = line(&mut e, None, "x", "y");
        assert_eq!(
            c.scene_summary.as_deref(),
            Some("Lunch on the roof."),
            "not before the rebase"
        );
        line(&mut e, None, "x", "y");
        let c = e.prepare(&seg(None, "z"));
        assert_eq!(
            c.scene_summary.as_deref(),
            Some("Mio and Haruto argue about lunch.")
        );
        assert_eq!(e.stats().summaries_applied, 1);
    }

    #[test]
    fn empty_answers_are_not_recorded_and_history_is_clean() {
        let mut e = engine(6, 3);
        let s = seg(Some("美緒"), "……");
        let c = e.prepare(&s);
        assert!(!e.record(&s, &c, &done("  ")));
        assert!(e.turns().is_empty());
    }

    #[test]
    fn begin_scene_resets_turns_and_sets_summary() {
        let mut e = engine(6, 3);
        line(&mut e, Some("美緒"), "ねえ", "Hey");
        e.begin_scene(Some("New scene.".into()));
        let p = e.prewarm_context();
        assert!(p.turns.is_empty());
        assert_eq!(p.scene_summary.as_deref(), Some("New scene."));
        assert_eq!(p.glossary.len(), 1, "Mio folded into block B");
        let c = e.prepare(&seg(Some("美緒"), "おはよう"));
        assert_eq!(
            (c.glossary.clone(), c.scene_summary.clone()),
            (p.glossary, p.scene_summary)
        );
    }

    /// An answer cut off at the output limit stays out of block D: the next
    /// requests would show the model half sentences as its own answers.
    #[test]
    fn a_source_note_follows_the_system_prompt_and_can_be_cleared() {
        let mut e = engine(6, 3);
        let s = seg(None, "ねえ");
        let plain = e.prepare(&s).system;
        e.set_source_note("The text is from a manga page.");
        let noted = e.prepare(&s).system;
        assert!(noted.starts_with(&plain));
        assert!(noted.ends_with("\n\nThe text is from a manga page."));
        e.set_source_note("  ");
        assert_eq!(e.prepare(&s).system, plain);
    }

    #[test]
    fn a_truncated_answer_is_not_recorded() {
        let mut e = engine(6, 3);
        let s = seg(Some("美緒"), "ねえハル、またパンだけ？");
        let c = e.prepare(&s);
        let mut cut = done("Hey Haru, bread");
        cut.issues.push(FormatIssue::Truncated {
            stop_reason: "max_tokens".into(),
        });
        assert!(!e.record(&s, &c, &cut));
        assert!(e.turns().is_empty());
        assert!(e.record(&s, &c, &done("Hey Haru, bread again?")));
        assert_eq!(e.turns().len(), 1);
    }

    #[test]
    fn scene_block_rendering() {
        assert_eq!(render_scene_block(&[], None), "");
        assert_eq!(render_scene_block(&[], Some("S.")), "## Scene summary\nS.");
        let g = [GlossaryEntry::new("美緒", "Mio", "friend")];
        assert_eq!(
            render_scene_block(&g, Some("S.")),
            "## Glossary (JP | EN | notes)\n美緒 | Mio | friend\n\n## Scene summary\nS."
        );
        assert_eq!(
            render_user_turn(Some("美緒"), " ねえ ", &[], &[]),
            "美緒「ねえ」"
        );
        assert_eq!(render_user_turn(None, "風。", &[], &[]), "風。");
    }

    /// Area mode: the rest of the screen goes in a note before the line, one
    /// line per block whatever line breaks the blocks had, and is kept in
    /// block D exactly as sent.
    #[test]
    fn the_rest_of_the_screen_is_a_note_before_the_line() {
        let screen = vec![
            "ゲームを中断しますか？\n※セーブしていない進行は失われます".to_string(),
            " ".to_string(),
            "再開".to_string(),
        ];
        let g = [GlossaryEntry::new("一葉", "Kazuha", "")];
        assert_eq!(
            render_user_turn(None, "中断", &g, &screen),
            format!(
                "(New terms: 一葉 = Kazuha)\n<screen note=\"{SCREEN_NOTE}\">\nゲームを中断しますか？ ※セーブしていない進行は失われます\n再開\n</screen>\n中断"
            )
        );
        let mut e = ContextEngine::default();
        let mut s = seg(None, "中断");
        s.screen = screen;
        let c = e.prepare(&s);
        assert!(e.record(&s, &c, &done("Quit")));
        let c2 = e.prepare(&seg(None, "再開"));
        assert_eq!(
            c2.turns[0].user_message(),
            render_user_turn(None, "中断", &[], &s.screen)
        );
    }
}
