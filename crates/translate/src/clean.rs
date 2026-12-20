//! Answer cleaning and format validation.
//!
//! Spike S3 found that LLMs echo the speaker (`Kaede, "…"`, `Mio: "…"`) and
//! wrap lines in quotes, and that once an echoed answer enters block D the model
//! copies the habit for the rest of the scene. So every answer goes through a
//! [`StreamCleaner`] *while it streams*: nothing reaches the caller, or block D,
//! before the cleaner has decided whether the start of the answer is a label.
//!
//! The rules, in order:
//! 1. Leading whitespace is dropped.
//! 2. A speaker label at the very start is dropped: `Name:`, `Name：`, `[Name]`,
//!    `Name, "…`, `Name「…`. A label is either a known name (the name-box text,
//!    its glossary translation or a part of it, or `Narration`), or, on dialogue
//!    lines only, a short capitalised name (at most four words). Generic labels
//!    are not stripped when the source itself has a colon (or, for the comma
//!    form, quotes), where an `X: …` answer may be a real translation.
//! 3. One opening quote (`"`, `“`, `「`, `『`) is dropped unless the source line
//!    itself starts with a quote; its closer is held back and dropped if it ends
//!    the answer.
//!    A closing quote with no opening quote in the answer (a model that imitates
//!    the source's `「…」` and opens nothing) is dropped from the end too.
//! 4. Only the first line is shown. Anything after a line break is kept out of
//!    the display and reported (models sometimes "correct themselves" there).
//! 5. Trailing whitespace is dropped.
//! 6. A full stop after a short on-screen label (a menu entry: `Help.`) is
//!    dropped, when the source is a short line with no punctuation of its own
//!    and has no speaker.
//!
//! The cleaner holds back at most the first few words (while a label is still
//! possible) and trailing whitespace or closing quotes, so time to first token
//! barely moves. Everything it shows is final: deltas stay append-only.

use iwr_core::Segment;

use crate::{Completion, Context, TranslationRequest};

/// A fix the cleaner applied, or a problem left in the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatIssue {
    /// Fixed: a speaker label was removed from the start (the label text).
    SpeakerLabelRemoved(String),
    /// Fixed: an opening quote and its matching closing quote were removed.
    WrappingQuotesRemoved,
    /// Fixed: a closing quote at the end with no opening quote was removed.
    StrayQuoteRemoved,
    /// Fixed: the full stop after a short on-screen label was removed.
    LabelStopRemoved,
    /// Problem: an opening quote was removed but the answer did not end with
    /// its closer, so the display may lack a quote mark.
    UnbalancedQuote,
    /// Problem: the answer had text after a line break. Only the first line was
    /// shown; `meta` is true when the extra text comments on the task (a
    /// self-correction such as "Wait, the output contract says…").
    ExtraLines { text: String, meta: bool },
    /// Problem: the shown line comments on the task instead of translating it.
    MetaCommentary,
    /// Problem: nothing is left after cleaning.
    Empty,
    /// Problem: the shown line is still mostly Japanese.
    Untranslated,
    /// Problem: the model stopped at its output limit (`stop_reason` as the
    /// backend reported it: Anthropic's `max_tokens`, OpenAI-compatible
    /// `length`), so the answer may end mid-sentence. Fit to show, never to
    /// keep: not remembered, not added to the prompt history.
    Truncated { stop_reason: String },
}

impl FormatIssue {
    /// True for problems that are still visible in the cleaned text (as
    /// opposed to fixes the cleaner applied).
    pub fn is_problem(&self) -> bool {
        !matches!(
            self,
            Self::SpeakerLabelRemoved(_)
                | Self::WrappingQuotesRemoved
                | Self::StrayQuoteRemoved
                | Self::LabelStopRemoved
        )
    }
}

/// What the cleaner knows about the line being translated.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CleanContext {
    /// Labels the model may echo, compared case-insensitively: the name-box
    /// text, its glossary translations and their words, and narration labels.
    pub labels: Vec<String>,
    /// The line has a speaker, so a short generic `Name:` label may be stripped.
    pub dialogue: bool,
    /// The source line starts with a quote mark, so a leading quote is real.
    pub source_starts_with_quote: bool,
    /// The source line has a colon, so an `X: …` answer may be real.
    pub source_has_colon: bool,
    /// The source line contains quote marks.
    pub source_has_quotes: bool,
    /// The source is a short line with no punctuation of its own: a menu entry
    /// or a title, not a sentence (see [`CleanContext::label_stop`]).
    pub source_is_label: bool,
    /// While streaming, also wait for a possible *generic* label (a short
    /// capitalised name that is not a known label). Set when the speaker has
    /// no known English name yet. Holding costs about one chunk interval
    /// (≈250 ms on OpenRouter) on lines that start with a capitalised word, so
    /// it is off when the speaker's names are known; [`clean_answer`] (the
    /// final pass before block D) always applies the generic rules.
    pub hold_generic: bool,
}

const NARRATION_LABELS: [&str; 3] = ["Narration", "Narrator", "ナレーション"];
/// Opening quotes of a whole-line wrap: ASCII and curly English, Japanese,
/// French and Spanish angle quotes («…», »…«), and German low quotes („…“).
const OPENERS: [char; 7] = ['"', '“', '「', '『', '«', '»', '„'];
/// A source with any of these is a sentence, whatever its length.
const SENTENCE_MARKS: [char; 14] = [
    '。', '．', '.', '!', '！', '?', '？', '…', '‥', '、', '，', ',', '：', ':',
];
/// A source longer than this (in characters) is not taken for a label.
const LABEL_MAX_CHARS: usize = 24;
/// An answer longer than this (in words) is a sentence the model wrote, whose
/// full stop is its own.
const LABEL_MAX_WORDS: usize = 6;
/// Closing quotes that may turn up with no opening quote: (closer, opener).
const STRAY_PAIRS: [(char, char); 5] = [
    ('"', '"'),
    ('”', '“'),
    ('」', '「'),
    ('』', '『'),
    ('»', '«'),
];
const SOURCE_QUOTES: [char; 10] = ['"', '“', '”', '「', '」', '『', '』', '\'', '‘', '’'];

impl CleanContext {
    /// No speaker, no labels: only quotes and whitespace are cleaned.
    pub fn plain(source: &str) -> Self {
        let mut cx = Self::default();
        cx.set_source(source);
        cx.labels = NARRATION_LABELS.iter().map(|s| s.to_string()).collect();
        cx
    }

    /// Everything known about `request`'s line: speaker, glossary names, source.
    pub fn for_request(request: &TranslationRequest) -> Self {
        Self::for_line(&request.segment, &request.context)
    }

    /// Everything known about a line: speaker, glossary names, source.
    pub fn for_line(segment: &Segment, ctx: &Context) -> Self {
        let mut cx = Self::plain(&segment.text);
        let Some(speaker) = segment
            .speaker
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return cx;
        };
        if NARRATION_LABELS.contains(&speaker) {
            return cx;
        }
        cx.dialogue = true;
        cx.add_label(speaker);
        let before = cx.labels.len();
        for e in ctx.glossary.iter().chain(&ctx.new_terms) {
            let src = e.source.trim();
            if src.is_empty() {
                continue;
            }
            if src == speaker || src.contains(speaker) || speaker.contains(src) {
                cx.add_label(&e.target);
                for part in e.target.split_whitespace() {
                    if part.chars().count() >= 2 {
                        cx.add_label(part);
                    }
                }
            }
        }
        for l in &ctx.speaker_labels {
            cx.add_label(l);
        }
        cx.hold_generic = cx.labels.len() == before;
        cx
    }

    fn add_label(&mut self, label: &str) {
        let label = label.trim();
        if !label.is_empty() && !self.labels.iter().any(|l| l.eq_ignore_ascii_case(label)) {
            self.labels.push(label.to_string());
        }
    }

    fn set_source(&mut self, source: &str) {
        let s = source.trim_start();
        self.source_starts_with_quote =
            s.chars().next().is_some_and(|c| SOURCE_QUOTES.contains(&c));
        self.source_has_colon = s.contains([':', '：']);
        self.source_has_quotes = s.contains(SOURCE_QUOTES);
        let s = s.trim_end();
        self.source_is_label = !s.is_empty()
            && s.chars().count() <= LABEL_MAX_CHARS
            && !s.contains(SENTENCE_MARKS)
            && !self.source_starts_with_quote;
    }

    /// Whether a full stop closing the answer may be dropped: the source is a
    /// short label and nobody speaks it.
    fn label_stop(&self) -> bool {
        self.source_is_label && !self.dialogue
    }

    fn is_known(&self, label: &str) -> bool {
        let label = label.trim();
        self.labels
            .iter()
            .any(|l| l.eq_ignore_ascii_case(label) || l == label)
    }

    /// Could `prefix` still grow into a known label?
    fn could_be_known(&self, prefix: &str) -> bool {
        let p = prefix.to_lowercase();
        self.labels.iter().any(|l| l.to_lowercase().starts_with(&p))
    }

    fn label_ok(&self, label: &str, form: Form) -> bool {
        let label = label.trim();
        if label.is_empty() {
            return false;
        }
        if self.is_known(label) {
            return true;
        }
        if !self.dialogue {
            return false;
        }
        match form {
            Form::Colon | Form::Bracket => !self.source_has_colon && generic_label(label, 4),
            Form::Comma => !self.source_has_quotes && generic_label(label, 2),
            Form::JaBracket => {
                let n = label.chars().count();
                (n <= 12 && label.chars().all(is_cjk))
                    || (!self.source_has_quotes && generic_label(label, 4))
            }
        }
    }
}

/// How far into the answer the `]` of a `[label]` may be. Streaming waits only
/// this long for it, so a whole answer looks no further: otherwise what is shown
/// would depend on how the answer arrived (the `stream_cleaner` fuzz target).
const BRACKET_LABEL_BYTES: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Colon,
    Comma,
    Bracket,
    JaBracket,
}

pub(crate) fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30FF   // hiragana, katakana
        | 0x3400..=0x4DBF // CJK extension A
        | 0x4E00..=0x9FFF // CJK unified
        | 0xF900..=0xFAFF // compatibility ideographs
        | 0xFF66..=0xFF9F // half-width katakana
        | 0xAC00..=0xD7AF // hangul
    ) || c == '々'
}

fn is_label_char(c: char) -> bool {
    c.is_alphabetic() || c == ' ' || c == '-' || c == '\'' || c == '’' || c == '.' || c == '・'
}

/// A short capitalised name: `Mio`, `Mori-sensei`, `Mr. Tanaka`, `美緒`.
fn generic_label(label: &str, max_words: usize) -> bool {
    generic_label_prefix(label, max_words) && label.split_whitespace().count() <= max_words
}

/// Could `prefix` still be (the start of) a generic label? Every word must
/// start with a capital (names do; "Good morning" doesn't), so ordinary
/// sentences are released after their first lowercase word.
fn generic_label_prefix(prefix: &str, max_words: usize) -> bool {
    prefix.len() <= 40
        && prefix.chars().all(|c| is_label_char(c) || is_cjk(c))
        && prefix.split_whitespace().count() <= max_words
        && prefix.split_whitespace().all(|w| {
            w.chars()
                .next()
                .is_some_and(|c| c.is_uppercase() || is_cjk(c))
        })
}

/// Is `c`, the last character of `text`, a closing quote nothing opened?
fn is_stray(c: char, text: &str) -> bool {
    let Some(&(_, opener)) = STRAY_PAIRS.iter().find(|(closer, _)| *closer == c) else {
        return false;
    };
    let count = |q: char| text.chars().filter(|&x| x == q).count();
    if opener == c {
        count(c) % 2 == 1
    } else {
        count(c) > count(opener)
    }
}

/// Is `text` (without its closing full stop) a short label: a few words, no
/// sentence of its own, ending in a letter, digit or closing bracket?
fn label_text(text: &str) -> bool {
    let t = text.trim_end();
    t.split_whitespace().count() <= LABEL_MAX_WORDS
        && t.chars()
            .last()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, ')' | ']' | '）'))
        && !t.contains(['.', '!', '?', '…', '。', '！', '？', '\n'])
}

fn closers(opener: char) -> &'static [char] {
    match opener {
        '"' => &['"', '”'],
        '“' => &['”', '"'],
        '「' => &['」'],
        '『' => &['』'],
        '«' => &['»'],
        '»' => &['«'],
        '„' => &['“', '”'],
        _ => &[],
    }
}

/// The head decision: how many bytes to drop from the start of the answer.
#[derive(Debug, PartialEq, Eq)]
enum Decision {
    Undecided,
    Decided {
        skip: usize,
        label: Option<String>,
        opener: Option<char>,
    },
}

fn none(lead: usize) -> Decision {
    Decision::Decided {
        skip: lead,
        label: None,
        opener: None,
    }
}

impl CleanContext {
    /// Decide what to strip from the start of `head`. `last` means no more
    /// text will arrive.
    fn decide(&self, head: &str, last: bool) -> Decision {
        let lead = head.len() - head.trim_start().len();
        let s = &head[lead..];
        let Some(first) = s.chars().next() else {
            return if last {
                none(head.len())
            } else {
                Decision::Undecided
            };
        };
        if OPENERS.contains(&first) {
            return self.quote_after(head, lead, None, last);
        }
        if first == '[' {
            return match s.find(']') {
                Some(end)
                    if end < BRACKET_LABEL_BYTES && self.label_ok(&s[1..end], Form::Bracket) =>
                {
                    let after = lead + end + 1;
                    self.quote_after(head, after, Some(s[1..end].trim().to_string()), last)
                }
                Some(_) => none(lead),
                None if !last && s.len() < BRACKET_LABEL_BYTES => Decision::Undecided,
                None => none(lead),
            };
        }
        // Wait for a possible generic label only when asked to; a known label
        // is always waited for (`could_be_known`).
        let generic_start =
            self.dialogue && self.hold_generic && (first.is_uppercase() || is_cjk(first));
        if !generic_start && !self.could_be_known(&first.to_string()) {
            return none(lead);
        }
        for (i, c) in s.char_indices() {
            let end = i + c.len_utf8();
            match c {
                ':' | '：' => {
                    let label = &s[..i];
                    return if self.label_ok(label, Form::Colon) {
                        self.quote_after(head, lead + end, Some(label.trim().to_string()), last)
                    } else {
                        none(lead)
                    };
                }
                ',' | '、' => {
                    let label = &s[..i];
                    let rest = s[end..].trim_start();
                    return match rest.chars().next() {
                        None if !last => Decision::Undecided,
                        Some(q) if OPENERS.contains(&q) && self.label_ok(label, Form::Comma) => {
                            let at = head.len() - rest.len();
                            self.quote_after(head, at, Some(label.trim().to_string()), last)
                        }
                        _ => none(lead),
                    };
                }
                '「' | '『' if i > 0 => {
                    let label = &s[..i];
                    return if self.label_ok(label, Form::JaBracket) {
                        self.quote_after(head, lead + i, Some(label.trim().to_string()), last)
                    } else {
                        none(lead)
                    };
                }
                c if is_label_char(c) || is_cjk(c) => {
                    let prefix = &s[..end];
                    let generic_possible = generic_start && generic_label_prefix(prefix, 4);
                    if !generic_possible && !self.could_be_known(prefix.trim_end()) {
                        return none(lead);
                    }
                }
                _ => return none(lead),
            }
        }
        if last {
            none(lead)
        } else {
            Decision::Undecided
        }
    }

    /// After a label (or at the start), drop spaces and one opening quote when
    /// the source doesn't start with a quote itself.
    fn quote_after(&self, head: &str, at: usize, label: Option<String>, last: bool) -> Decision {
        let rest = &head[at..];
        let trimmed = rest.trim_start();
        let at = at + (rest.len() - trimmed.len());
        match trimmed.chars().next() {
            None if !last => Decision::Undecided,
            Some(q) if OPENERS.contains(&q) && !self.source_starts_with_quote => {
                Decision::Decided {
                    skip: at + q.len_utf8(),
                    label,
                    opener: Some(q),
                }
            }
            _ => Decision::Decided {
                skip: at,
                label,
                opener: None,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Still deciding whether the answer starts with a label or a quote.
    Head,
    /// Showing the first line.
    Body,
    /// After the first line break: collected, never shown.
    Tail,
}

/// The cleaned result of one answer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CleanOutcome {
    /// Everything shown: the concatenation of the emitted text.
    pub text: String,
    /// The raw answer.
    pub raw: String,
    pub issues: Vec<FormatIssue>,
}

/// Incremental cleaner: feed raw chunks with [`push`](Self::push), show what it
/// returns, then call [`finish`](Self::finish) once and show its text too.
#[derive(Debug)]
pub struct StreamCleaner {
    cx: CleanContext,
    phase: Phase,
    head: String,
    opener: Option<char>,
    /// Trailing whitespace and possible closing quotes, not shown yet.
    held: String,
    shown: String,
    tail: String,
    raw: String,
    issues: Vec<FormatIssue>,
}

impl StreamCleaner {
    pub fn new(cx: CleanContext) -> Self {
        Self {
            cx,
            phase: Phase::Head,
            head: String::new(),
            opener: None,
            held: String::new(),
            shown: String::new(),
            tail: String::new(),
            raw: String::new(),
            issues: Vec::new(),
        }
    }

    /// Feed raw text; returns the text that may be shown now (possibly empty).
    pub fn push(&mut self, chunk: &str) -> String {
        self.raw.push_str(chunk);
        let mut out = String::new();
        match self.phase {
            Phase::Head => {
                self.head.push_str(chunk);
                self.try_decide(false, &mut out);
            }
            Phase::Body | Phase::Tail => self.body(chunk, &mut out),
        }
        self.shown.push_str(&out);
        out
    }

    /// No more text: returns the last text to show and the full outcome.
    pub fn finish(mut self) -> (String, CleanOutcome) {
        let mut out = String::new();
        if self.phase == Phase::Head {
            self.try_decide(true, &mut out);
        }
        let held = std::mem::take(&mut self.held);
        let h = held.trim_end();
        let mut kept = match self.opener {
            Some(q) => match h.chars().last() {
                Some(c) if closers(q).contains(&c) => {
                    // « Texte » leaves a space before the closer.
                    self.issues.push(FormatIssue::WrappingQuotesRemoved);
                    h[..h.len() - c.len_utf8()].trim_end().to_owned()
                }
                _ => {
                    self.issues.push(FormatIssue::UnbalancedQuote);
                    h.to_owned()
                }
            },
            None => match h.chars().last() {
                Some(c) if is_stray(c, &format!("{}{out}{h}", self.shown)) => {
                    self.issues.push(FormatIssue::StrayQuoteRemoved);
                    h[..h.len() - c.len_utf8()].trim_end().to_owned()
                }
                _ => h.to_owned(),
            },
        };
        if self.cx.label_stop()
            && let Some(stop) = kept.strip_suffix('.')
            && label_text(&format!("{}{out}{stop}", self.shown))
        {
            kept = stop.to_owned();
            self.issues.push(FormatIssue::LabelStopRemoved);
        }
        out.push_str(&kept);
        self.shown.push_str(&out);
        let tail = self.tail.trim();
        if !tail.is_empty() {
            self.issues.push(FormatIssue::ExtraLines {
                text: tail.to_string(),
                meta: is_meta(tail, true),
            });
        }
        let shown = self.shown.trim_end();
        if shown.is_empty() {
            self.issues.push(FormatIssue::Empty);
        } else {
            if is_meta(shown, false) {
                self.issues.push(FormatIssue::MetaCommentary);
            }
            if mostly_japanese(shown) {
                self.issues.push(FormatIssue::Untranslated);
            }
        }
        let outcome = CleanOutcome {
            text: self.shown,
            raw: self.raw,
            issues: self.issues,
        };
        (out, outcome)
    }

    fn try_decide(&mut self, last: bool, out: &mut String) {
        match self.cx.decide(&self.head, last) {
            Decision::Undecided => {}
            Decision::Decided {
                skip,
                label,
                opener,
            } => {
                if let Some(l) = label {
                    self.issues.push(FormatIssue::SpeakerLabelRemoved(l));
                }
                self.opener = opener;
                self.phase = Phase::Body;
                let head = std::mem::take(&mut self.head);
                self.body(&head[skip..], out);
            }
        }
    }

    fn body(&mut self, text: &str, out: &mut String) {
        for c in text.chars() {
            if self.phase == Phase::Tail {
                self.tail.push(c);
                continue;
            }
            // The head decision already dropped leading whitespace, so a line
            // break here ends the first line.
            if c == '\n' || c == '\r' {
                self.phase = Phase::Tail;
                continue;
            }
            let is_closer = match self.opener {
                Some(q) => closers(q).contains(&c),
                // No opener: a closing quote may be stray, so it waits for the next character.
                None => STRAY_PAIRS.iter().any(|(closer, _)| *closer == c),
            } || (c == '.' && self.cx.label_stop());
            // Nothing shown yet: a space after an opening « is no text.
            if c.is_whitespace() && self.shown.is_empty() && out.is_empty() && self.held.is_empty()
            {
                continue;
            }
            if c.is_whitespace() || is_closer {
                self.held.push(c);
            } else {
                out.push_str(&self.held);
                self.held.clear();
                out.push(c);
            }
        }
    }
}

/// Clean a whole answer at once.
/// With the whole answer at hand there is no latency to save, so generic
/// labels are always considered (`hold_generic` is forced on).
pub fn clean_answer(raw: &str, cx: &CleanContext) -> CleanOutcome {
    let mut c = StreamCleaner::new(CleanContext {
        hold_generic: true,
        ..cx.clone()
    });
    c.push(raw);
    c.finish().1
}

/// Problems left in an already cleaned text (labels, wrapping quotes, extra
/// lines, meta-commentary, emptiness, untranslated Japanese). Used to check
/// what reaches block D and the display.
///
/// Clean text yields an empty list. A `SpeakerLabelRemoved` or
/// `WrappingQuotesRemoved` entry here means the text still had a label or
/// wrapping quotes that a cleaning pass would remove.
pub fn validate(text: &str, cx: &CleanContext) -> Vec<FormatIssue> {
    clean_answer(text, cx).issues
}

/// The text for block D: the shown line, unless it is meta-commentary and a
/// later line holds the model's corrected translation.
pub fn history_text(c: &Completion) -> &str {
    if c.issues.contains(&FormatIssue::MetaCommentary) {
        for i in &c.issues {
            if let FormatIssue::ExtraLines { text, .. } = i
                && let Some(last) = text
                    .lines()
                    .map(str::trim)
                    .rfind(|l| !l.is_empty() && !is_meta(l, true))
            {
                return strip_wrapping_quotes(last);
            }
        }
    }
    &c.text
}

fn strip_wrapping_quotes(s: &str) -> &str {
    let s = s.trim();
    for q in OPENERS {
        if let Some(inner) = s.strip_prefix(q) {
            for &c in closers(q) {
                if let Some(inner) = inner.strip_suffix(c) {
                    return inner.trim();
                }
            }
        }
    }
    s
}

/// Does `text` comment on the task rather than translate? `loose` adds
/// markers that are only suspicious after a line break ("Wait, …").
fn is_meta(text: &str, loose: bool) -> bool {
    let t = text.to_lowercase();
    const STRICT: [&str; 16] = [
        "output contract",
        "speaker name",
        "translate only",
        "translation of the line",
        "the translation",
        "correct output",
        "correct reply",
        "correct translation",
        "as an ai",
        "i need to output",
        // Declining an OCR misread instead of translating it (the real-card PC: "The
        // line \"bらl~\" is OCR garble … Could you send the correct text?").
        "can't translate",
        "cannot translate",
        "unable to translate",
        "ocr garble",
        "ocr error",
        "the correct text",
    ];
    const LOOSE: [&str; 7] = [
        "wait,",
        "wait—",
        "wait -",
        "correcting",
        "i need to",
        "note:",
        "breaks the rules",
    ];
    STRICT.iter().any(|m| t.contains(m)) || (loose && LOOSE.iter().any(|m| t.contains(m)))
}

fn mostly_japanese(text: &str) -> bool {
    let (mut ja, mut letters) = (0usize, 0usize);
    for c in text.chars() {
        if is_cjk(c) {
            ja += 1;
            letters += 1;
        } else if c.is_alphabetic() {
            letters += 1;
        }
    }
    ja >= 3 && ja * 2 > letters
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Context, GlossaryEntry};
    use iwr_core::{Generation, Segment};

    fn dialogue(speaker: &str, source: &str, glossary: &[(&str, &str)]) -> CleanContext {
        let mut seg = Segment::new(source);
        seg.speaker = Some(speaker.into());
        let mut req = TranslationRequest::new(Generation(1), seg);
        req.context = Context {
            glossary: glossary
                .iter()
                .map(|(s, t)| GlossaryEntry::new(*s, *t, ""))
                .collect(),
            ..Context::default()
        };
        CleanContext::for_request(&req)
    }

    /// Clean `raw` streamed in `chunk`-char pieces; returns (shown, outcome).
    fn stream(raw: &str, cx: &CleanContext, chunk: usize) -> (String, CleanOutcome) {
        let mut c = StreamCleaner::new(cx.clone());
        let mut shown = String::new();
        let chars: Vec<char> = raw.chars().collect();
        for piece in chars.chunks(chunk) {
            shown.push_str(&c.push(&piece.iter().collect::<String>()));
        }
        let (rest, outcome) = c.finish();
        shown.push_str(&rest);
        assert_eq!(shown, outcome.text, "emitted text must equal the outcome");
        (shown, outcome)
    }

    fn all_chunkings(raw: &str, cx: &CleanContext) -> String {
        let (first, _) = stream(raw, cx, 1000);
        for n in [1, 2, 3, 5, 8] {
            let (s, _) = stream(raw, cx, n);
            assert_eq!(s, first, "chunk size {n} for {raw:?}");
        }
        first
    }

    #[test]
    fn s3_speaker_echo_forms_are_stripped() {
        // Raw outputs taken from docs/verification/phase0/ttft (S3 runs).
        let kaede = dialogue(
            "楓",
            "ありがとう、小春さん。あなたには本当に助けられましたわ。",
            &[("白鳥楓", "Kaede Shiratori")],
        );
        assert_eq!(
            all_chunkings(
                "Kaede, \"Thank you, Koharu-san. You've really helped me a lot.\"",
                &kaede
            ),
            "Thank you, Koharu-san. You've really helped me a lot."
        );
        let mio = dialogue(
            "美緒",
            "あ、やっぱりここにいた。ハル、またパンだけ？",
            &[("美緒", "Mio")],
        );
        assert_eq!(
            all_chunkings(
                "Mio: \"Ah, I knew you'd be here. Haru, just bread again?\"",
                &mio
            ),
            "Ah, I knew you'd be here. Haru, just bread again?"
        );
        assert_eq!(
            all_chunkings("Mio: Ugh, your diet's gonna be so unbalanced!", &mio),
            "Ugh, your diet's gonna be so unbalanced!"
        );
        // Generic labels on dialogue lines, even without a glossary entry.
        let mori = dialogue("森先生", "おーい白鳥、写真撮るぞ。こっち来い。", &[]);
        assert_eq!(
            all_chunkings(
                "Mori-sensei, \"Oi, Shiratori. Time for a photo, come here.\"",
                &mori
            ),
            "Oi, Shiratori. Time for a photo, come here."
        );
        let king = dialogue("国王", "面を上げよ、リーゼ。", &[]);
        assert_eq!(all_chunkings("King: Rise, Liese.", &king), "Rise, Liese.");
        assert_eq!(all_chunkings("[King] Rise, Liese.", &king), "Rise, Liese.");
        assert_eq!(all_chunkings("国王「面を上げよ」", &king), "面を上げよ");
    }

    #[test]
    fn real_text_is_left_alone() {
        let mio = dialogue("美緒", "ねえハル、またパンだけ？", &[("美緒", "Mio")]);
        for s in [
            "Hey, Haru, just bread again?",
            "Hey, Noah! You stopped stirring the pot.",
            "Good morning, Manager. Do you have a moment?",
            "...Haru? You don't have an umbrella?",
            "I-I'm sorry!",
            "Wait, Haru!",
        ] {
            assert_eq!(all_chunkings(s, &mio), s);
        }
        // The source starts with a quote: the leading quote is real.
        let q = dialogue("美緒", "「普通に」は余計だよ！", &[("美緒", "Mio")]);
        assert_eq!(
            all_chunkings("\"Normally\" is unnecessary!", &q),
            "\"Normally\" is unnecessary!"
        );
        assert_eq!(
            all_chunkings("Mio: \"Normally\" is unnecessary!", &q),
            "\"Normally\" is unnecessary!"
        );
        // A colon in the source allows a real `X: …` answer.
        let rule = dialogue("美緒", "ルールその一：廊下は走らない。", &[]);
        assert_eq!(
            all_chunkings("Rule one: no running in the halls.", &rule),
            "Rule one: no running in the halls."
        );
        // Narration: generic labels are never stripped, narration labels are.
        let narr = CleanContext::plain("風が強かった。");
        assert_eq!(
            all_chunkings("Mio: the wind was strong.", &narr),
            "Mio: the wind was strong."
        );
        assert_eq!(
            all_chunkings("Narration: The wind was strong.", &narr),
            "The wind was strong."
        );
    }

    #[test]
    fn wrapping_quotes_and_inner_quotes() {
        let cx = CleanContext::plain("いらっしゃいませ。");
        let (s, o) = stream("\"Welcome. Would you like some tea?\"", &cx, 3);
        assert_eq!(s, "Welcome. Would you like some tea?");
        assert!(o.issues.contains(&FormatIssue::WrappingQuotesRemoved));
        assert_eq!(all_chunkings("「Hello.」 ", &cx), "Hello.");
        assert_eq!(
            all_chunkings("\"He said \"no\" to me\"", &cx),
            "He said \"no\" to me"
        );
        // Closing quote followed by more text is shown (and reported).
        let (s, o) = stream("\"Yes!\" she said.", &cx, 2);
        assert_eq!(s, "Yes!\" she said.");
        assert!(o.issues.contains(&FormatIssue::UnbalancedQuote));
    }

    /// Other languages wrap a line in their own quotes: French and Spanish
    /// « … » (French puts a space inside), German „…“ and »…«, Russian « … ».
    /// The output contract says none, and the live French run showed them.
    #[test]
    fn the_quotes_of_other_languages_wrap_like_the_english_ones() {
        let cx = CleanContext::plain("遅いよ！");
        for (raw, want) in [
            ("« Tu es en retard ! »", "Tu es en retard !"),
            ("«Llegas tarde»", "Llegas tarde"),
            ("„Du bist spät dran!“", "Du bist spät dran!"),
            ("»Du bist spät dran!«", "Du bist spät dran!"),
            ("« Ты опоздал! »", "Ты опоздал!"),
        ] {
            let (s, o) = stream(raw, &cx, 3);
            assert_eq!(s, want, "{raw}");
            assert!(
                o.issues.contains(&FormatIssue::WrappingQuotesRemoved),
                "{raw}"
            );
            assert_eq!(all_chunkings(raw, &cx), want, "{raw}");
        }
        // A quote inside the line stays; so do guillemets of a source that has quotes.
        assert_eq!(
            all_chunkings("Il a dit « non » à tout.", &cx),
            "Il a dit « non » à tout."
        );
        let quoted = CleanContext::plain("「遅いよ！」");
        assert_eq!(
            all_chunkings("« Tu es en retard ! »", &quoted),
            "« Tu es en retard ! »"
        );
    }

    /// A model that mirrors the input's `Name「text」` form with the name in
    /// its own letters (Haiku answered 灯「…」 with `Hi「…」` in French) loses
    /// the label like any other echoed speaker, without a glossary entry for
    /// the name; narration, and lines whose source has quotes, are left alone.
    #[test]
    fn a_latin_name_before_corner_brackets_is_an_echoed_label() {
        let akari = dialogue("灯", "ミナトくん、遅いよ！日が暮れちゃう！", &[]);
        assert_eq!(
            all_chunkings("Hi「Minato-kun, tu es en retard !」", &akari),
            "Minato-kun, tu es en retard !"
        );
        assert_eq!(
            all_chunkings("Akari「¡Llegas tarde!」", &akari),
            "¡Llegas tarde!"
        );
        let narration = CleanContext::plain("日が暮れていく。");
        assert_eq!(
            all_chunkings("Hi「Minato」 sagte er.", &narration),
            "Hi「Minato」 sagte er."
        );
        let quoted = dialogue("灯", "「ミナトくん」って呼んだ。", &[]);
        assert_eq!(
            all_chunkings("Hi「Minato」 she called.", &quoted),
            "Hi「Minato」 she called."
        );
    }

    #[test]
    fn only_the_first_line_is_shown() {
        let haruto = dialogue(
            "遥斗",
            "分かってるって……ヒナ、俺のトーストは？",
            &[("遥斗", "Haruto")],
        );
        let raw = "Haruto: \"I know, I know... Hina, where's my toast?\"\n\nWait, the output contract says no speaker name. So:\n\nI know, I know... Hina, where's my toast?";
        let (s, o) = stream(raw, &haruto, 4);
        assert_eq!(s, "I know, I know... Hina, where's my toast?");
        assert!(
            o.issues
                .iter()
                .any(|i| matches!(i, FormatIssue::ExtraLines { meta: true, .. }))
        );
        assert!(!o.issues.contains(&FormatIssue::MetaCommentary));
        // Meta-commentary on the first line: history falls back to the correction.
        let mio = dialogue("美緒", "……ハル？傘、持ってないの？", &[("美緒", "Mio")]);
        let raw = "Mio: no, the output should be just the translation without speaker name.\n\n...Haru? You don't have an umbrella?";
        let o = clean_answer(raw, &mio);
        assert!(o.issues.contains(&FormatIssue::MetaCommentary));
        let c = Completion {
            text: o.text.clone(),
            issues: o.issues.clone(),
            ..Completion::default()
        };
        assert_eq!(history_text(&c), "...Haru? You don't have an umbrella?");
    }

    /// The real-card PC: a misread label answered with a request for better text.
    #[test]
    fn declining_a_misread_is_commentary() {
        let raw = "The line \"bらl~\" is OCR garble with no clear meaning, so I can't translate it reliably. Could you send the correct text?";
        let o = clean_answer(raw, &CleanContext::plain("bらl〜"));
        assert!(
            o.issues.contains(&FormatIssue::MetaCommentary),
            "{:?}",
            o.issues
        );
        let fine = clean_answer(
            "I can't believe it!",
            &CleanContext::plain("信じられない！"),
        );
        assert!(!fine.issues.contains(&FormatIssue::MetaCommentary));
    }

    #[test]
    fn leading_whitespace_and_newlines() {
        let cx = CleanContext::plain("はい。");
        assert_eq!(all_chunkings("\n\n  Yes.  \n", &cx), "Yes.");
        let o = clean_answer("   \n ", &cx);
        assert!(o.issues.contains(&FormatIssue::Empty));
        assert!(
            clean_answer("はいはいはい", &cx)
                .issues
                .contains(&FormatIssue::Untranslated)
        );
    }

    #[test]
    fn label_wait_is_short() {
        // The speaker's English name is known (glossary): the cleaner waits
        // only while the answer could still be that name.
        let mio = dialogue("美緒", "ねえハル、またパンだけ？", &[("美緒", "Mio")]);
        assert!(!mio.hold_generic);
        let mut c = StreamCleaner::new(mio.clone());
        assert_eq!(
            c.push("Hey"),
            "Hey",
            "not a prefix of a known label: shown at once"
        );
        let mut c = StreamCleaner::new(mio.clone());
        assert_eq!(c.push("Mi"), "", "could be `Mio:`");
        assert_eq!(c.push("ne"), "Mine", "it wasn't");
        // Unknown speaker: a capitalised first word may be a label, so it is
        // held until the head can no longer be one.
        let king = dialogue("国王", "おお、リーゼ。", &[]);
        assert!(king.hold_generic);
        let mut c = StreamCleaner::new(king);
        assert_eq!(c.push("Hey"), "");
        assert_eq!(c.push(","), "");
        assert_eq!(c.push(" Liese"), "Hey, Liese");
        // A narration line starting with a non-label word streams immediately.
        let mut c = StreamCleaner::new(CleanContext::plain("風が強かった。"));
        assert_eq!(c.push("The"), "The");
        assert_eq!(c.push(" wind"), " wind");
        // Text that cannot be a label (lowercase start) streams at once on dialogue too.
        let mut c = StreamCleaner::new(mio);
        assert_eq!(c.push("...Haru"), "...Haru");
    }

    #[test]
    fn a_bracket_label_closing_late_is_text_however_it_arrives() {
        // A known label in brackets is dropped; one whose `]` comes after
        // BRACKET_LABEL_BYTES is text, whole and streamed alike (found by the
        // stream_cleaner fuzz target: a known label padded with spaces).
        let mio = dialogue("美緒", "ねえハル。", &[("美緒", "Mio")]);
        assert_eq!(all_chunkings("[Mio] Hey, Haru.", &mio), "Hey, Haru.");
        let late = format!("[Mio{}] Hey, Haru.", " ".repeat(40));
        let shown = all_chunkings(&late, &mio);
        assert_eq!(shown, clean_answer(&late, &mio).text);
        assert!(shown.starts_with("[Mio"), "{shown:?}");
    }

    #[test]
    fn learned_labels_are_held_for() {
        // The engine passes labels it has seen the model echo for a speaker.
        let mut seg = Segment::new("おい。");
        seg.speaker = Some("竜二".into());
        let ctx = Context {
            speaker_labels: vec!["Ryuji".into()],
            ..Context::default()
        };
        let cx = CleanContext::for_line(&seg, &ctx);
        assert!(!cx.hold_generic, "a known English name exists now");
        let mut c = StreamCleaner::new(cx);
        assert_eq!(c.push("Ryuji"), "");
        assert_eq!(c.push(": Oi"), "Oi");
        // Without it, a streamed generic label on a speaker with known names
        // is shown, but the final pass (block D) still removes it.
        let mio = dialogue("美緒", "ねえ。", &[("美緒", "Mio")]);
        let mut c = StreamCleaner::new(mio.clone());
        let mut shown = c.push("Ryuji");
        shown.push_str(&c.push(": Oi"));
        assert_eq!(shown, "Ryuji: Oi");
        assert_eq!(clean_answer(&shown, &mio).text, "Oi");
    }

    #[test]
    fn validate_flags_unclean_text() {
        let mio = dialogue("美緒", "ねえハル。", &[("美緒", "Mio")]);
        assert!(validate("Hey, Haru.", &mio).iter().all(|i| !i.is_problem()));
        assert!(validate("Hey, Haru.", &mio).is_empty());
        assert!(!validate("Mio: Hey, Haru.", &mio).is_empty());
        assert!(!validate("\"Hey, Haru.\"", &mio).is_empty());
        assert!(
            validate("Hey.\nWait, correcting: Hi.", &mio)
                .iter()
                .any(|i| i.is_problem())
        );
    }

    // Lines below come from the December 2026 survey
    // (docs/verification/phase2/local-models-2026-12/): the heretic fine-tune's
    // answers on eval/mt/vn-lines-v1.jsonl (`lm-local-qwen38-27b-heretic-jaen-product.jsonl`)
    // and every model's answers on the screen-text set (`lm-screen-text-answers.tsv`).

    #[test]
    fn a_closing_quote_nothing_opened_is_dropped() {
        // s02-03, s05-14 and s04-10, raw as the model wrote them: it ends the
        // line with the `」` it imitates, as a plain `"`.
        let koharu = dialogue(
            "小春",
            "遥斗先輩、締め切りギリギリですよ！",
            &[("小春", "Koharu")],
        );
        let yui = dialogue(
            "結衣",
            "えっ！？　し、失礼いたしました！",
            &[("結衣", "Yui")],
        );
        let haruto = dialogue("遥斗", "ど、どうも……", &[("遥斗", "Haruto")]);
        for (raw, cx, want) in [
            (
                "Haruto-senpai, that's right on the deadline!\"",
                &koharu,
                "Haruto-senpai, that's right on the deadline!",
            ),
            (
                "What!? I-I'm terribly sorry!\"",
                &yui,
                "What!? I-I'm terribly sorry!",
            ),
            ("Th-thanks...\"", &haruto, "Th-thanks..."),
            ("Th-thanks...\"\n", &haruto, "Th-thanks..."),
            ("Th-thanks... \" ", &haruto, "Th-thanks..."),
        ] {
            let shown = all_chunkings(raw, cx);
            assert_eq!(shown, want, "{raw:?}");
            let out = clean_answer(raw, cx);
            assert!(
                out.issues.contains(&FormatIssue::StrayQuoteRemoved),
                "{raw:?}"
            );
            assert!(
                out.issues.iter().all(|i| !i.is_problem()),
                "{:?}",
                out.issues
            );
            // A cleaned line is clean.
            assert!(validate(&out.text, cx).is_empty(), "{raw:?}");
        }
        // Other closers: curly, Japanese, French.
        let plain = CleanContext::plain("ねえ");
        assert_eq!(all_chunkings("Hey there\u{201d}", &plain), "Hey there");
        assert_eq!(all_chunkings("Hey there」", &plain), "Hey there");
        assert_eq!(all_chunkings("Hey there »", &plain), "Hey there");
    }

    #[test]
    fn a_quote_that_was_opened_stays() {
        let plain = CleanContext::plain("ねえ");
        // Quoted words inside the line, and a quote that opens the line the
        // source opened too, keep their closers.
        for kept in [
            "He called it \"home\"",
            "Enjoy the story of \"Starfall Garden\"",
            "Say \"yes\" or \"no\"",
            "The 12\" screen",
        ] {
            let want = if kept.matches('"').count() % 2 == 1 {
                // An odd count has no partner: the last one goes.
                kept.strip_suffix('"').unwrap_or(kept)
            } else {
                kept
            };
            assert_eq!(all_chunkings(kept, &plain), want, "{kept}");
        }
        let quoted = CleanContext::plain("「星降る庭」オリジナルのストーリー");
        assert_eq!(
            all_chunkings("\"Starfall Garden\" original story", &quoted),
            "\"Starfall Garden\" original story"
        );
        assert_eq!(
            all_chunkings("\"Starfall Garden\"", &quoted),
            "\"Starfall Garden\""
        );
        // The wrap with both quotes still goes (rule 3), and its issue is the old one.
        let out = clean_answer("\"Starfall Garden\"", &plain);
        assert_eq!(out.text, "Starfall Garden");
        assert_eq!(out.issues, vec![FormatIssue::WrappingQuotesRemoved]);
    }

    /// The rows of `lm-screen-text-answers.tsv` (source, answer) that end in a
    /// full stop; the sources are the game's menu entries.
    #[test]
    fn a_full_stop_after_a_short_label_is_dropped() {
        for (src, raw, want) in [
            ("ーヘルプ", "Help.", "Help"),
            ("ストーリー", "Story.", "Story"),
            ("コレクション", "Collection.", "Collection"),
            ("スターショット", "Star Shot.", "Star Shot"),
            ("+オプション", "+Options.", "+Options"),
            ("スキンアルバム", "Skin Album.", "Skin Album"),
            ("進化前", "Pre-evolution.", "Pre-evolution"),
            ("解放", "Unlock.", "Unlock"),
            (
                "楽ャレンジ 0/13 2詳細",
                "Fun Challenge 0/13 2 Details.",
                "Fun Challenge 0/13 2 Details",
            ),
            ("残り時間", "Remaining Time.", "Remaining Time"),
            ("到達ポイント", "Reach Points.", "Reach Points"),
            // The quotes the model put around it go too.
            ("ストーリー", "\"Story.\"", "Story"),
            ("ストーリー", "Story.\"", "Story"),
        ] {
            let cx = CleanContext::plain(src);
            assert_eq!(all_chunkings(raw, &cx), want, "{src} {raw}");
            let out = clean_answer(raw, &cx);
            assert!(out.issues.contains(&FormatIssue::LabelStopRemoved), "{raw}");
            assert!(validate(&out.text, &cx).is_empty(), "{raw}");
        }
    }

    #[test]
    fn a_full_stop_that_belongs_to_the_text_stays() {
        // From the same file: sentences, an answer the model wrote at length,
        // text that already has a stop inside, and the other punctuation.
        for (src, raw) in [
            // scr-12 has its own 。 and scr-01 is a quoted sentence.
            (
                "※画面は開発中のものです。実際の製品とは異なる場合があります。",
                "This image is an illustration of the game content. It differs from the actual game screen.",
            ),
            (
                "「星降る庭-MidnightBloom-」オリジナルのストーリーを楽しめます",
                "You can enjoy the original story in Starfall Garden - Midnight Bloom -.",
            ),
            // scr-02 and scr-11: a menu strip run together; the answer is long.
            (
                "選択R表示切替メニューログ表示決定",
                "Select R Illustration Switch Submenu Voice Play Confirm.",
            ),
            ("俺が一葉（D.R.M remix)", "I'm Kazuha (D.R.M remix)."),
            // Exclamations, ellipses and other marks are not touched.
            ("ムーンダッシュ!!", "Moon Dash!!"),
            ("スターショット", "Star Shot..."),
            ("スターショット", "Star Shot?"),
            // An abbreviation inside is not a sentence end.
            ("ミスター田中", "Mr. Tanaka."),
        ] {
            let cx = CleanContext::plain(src);
            assert_eq!(all_chunkings(raw, &cx), raw, "{raw}");
            assert!(
                !clean_answer(raw, &cx)
                    .issues
                    .contains(&FormatIssue::LabelStopRemoved),
                "{raw}"
            );
        }
        // Someone speaks it: a spoken "Yes." is a sentence.
        let spoken = dialogue("美緒", "はい", &[("美緒", "Mio")]);
        assert_eq!(all_chunkings("Yes.", &spoken), "Yes.");
        // The default context (no source known) never strips.
        assert_eq!(all_chunkings("Help.", &CleanContext::default()), "Help.");
    }

    /// A speaker's name translated into something the glossary does not have
    /// (`Rey: "…"`): the final pass strips it from a spoken line, and leaves
    /// narration alone, where `Note: "…"` may be the text.
    #[test]
    fn a_translated_name_before_a_colon_goes_only_on_a_spoken_line() {
        let rei = dialogue("レイ", "こんにちは。", &[]);
        assert_eq!(clean_answer("Rey: \"Hello.\"", &rei).text, "Hello.");
        let plain = CleanContext::plain("こんにちは。");
        assert_eq!(
            clean_answer("Rey: \"Hello.\"", &plain).text,
            "Rey: \"Hello.\""
        );
    }
}
