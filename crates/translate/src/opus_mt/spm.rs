//! The Marian tokenizer for OPUS-MT: SentencePiece Unigram segmentation with
//! the *source* model (`source.spm`), pieces mapped to ids through the shared
//! `vocab.json`, `</s>` appended. Decoding maps ids back through `vocab.json`.
//! This is what Hugging Face's `MarianTokenizer` does.
//!
//! The repo's `tokenizer.json` (a transformers.js conversion) is not used: its
//! normalizer is a `Precompiled` map with a null charsmap and its `unk_id`
//! points at `.`, so it would not reproduce the original tokenization.
//!
//! `source.spm` is parsed directly (a small protobuf reader). Its normalizer
//! is `nmt_nfkc`, reproduced as Unicode NFKC plus SentencePiece's NMT rules
//! (control characters removed, whitespace-like characters to spaces), then
//! whitespace collapsing, a dummy prefix and `▁` escaping. Parity with
//! `MarianTokenizer` is checked on the 300-line eval set
//! (`docs/verification/phase1/translate/opus-mt-tokenizer-parity.txt`).

use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;

use crate::TranslateError;

const SPACE: char = '▁';
/// SentencePiece's penalty for unknown characters, below the lowest score.
const UNK_PENALTY: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceType {
    Normal,
    Unknown,
    Control,
    UserDefined,
    Unused,
    Byte,
}

#[derive(Debug)]
pub struct SpmTokenizer {
    /// Source pieces usable for segmentation: piece -> score.
    pieces: HashMap<String, f32>,
    /// Longest source piece, in chars.
    max_piece_chars: usize,
    unk_score: f32,
    add_dummy_prefix: bool,
    remove_extra_whitespaces: bool,
    /// Shared vocabulary: piece -> id, and id -> piece.
    vocab: HashMap<String, i64>,
    inverse: Vec<String>,
    pub(crate) unk_id: i64,
    pub(crate) eos_id: i64,
    pub(crate) pad_id: i64,
}

fn err(msg: impl Into<String>) -> TranslateError {
    TranslateError::Model(msg.into())
}

impl SpmTokenizer {
    /// `spm`: the bytes of `source.spm`; `vocab_json`: the text of `vocab.json`.
    pub fn new(spm: &[u8], vocab_json: &str) -> Result<Self, TranslateError> {
        let model = parse_model(spm)?;
        let mut pieces = HashMap::new();
        let mut min_score = f32::MAX;
        let mut max_piece_chars = 1;
        for (piece, score, ty) in &model.pieces {
            if matches!(ty, PieceType::Normal | PieceType::UserDefined) {
                pieces.insert(piece.clone(), *score);
                max_piece_chars = max_piece_chars.max(piece.chars().count());
            }
            if *ty == PieceType::Normal {
                min_score = min_score.min(*score);
            }
        }
        if pieces.is_empty() {
            return Err(err("source.spm has no pieces"));
        }
        let vocab: HashMap<String, i64> =
            serde_json::from_str(vocab_json).map_err(|e| err(format!("vocab.json: {e}")))?;
        let size = vocab.values().copied().max().unwrap_or(-1) + 1;
        let mut inverse = vec![String::new(); usize::try_from(size).unwrap_or(0)];
        for (p, &id) in &vocab {
            if let Some(slot) = usize::try_from(id).ok().and_then(|i| inverse.get_mut(i)) {
                *slot = p.clone();
            }
        }
        let id_of = |p: &str| {
            vocab
                .get(p)
                .copied()
                .ok_or_else(|| err(format!("vocab.json has no {p}")))
        };
        Ok(Self {
            unk_id: id_of("<unk>")?,
            eos_id: id_of("</s>")?,
            pad_id: id_of("<pad>")?,
            pieces,
            max_piece_chars,
            unk_score: min_score - UNK_PENALTY,
            add_dummy_prefix: model.add_dummy_prefix,
            remove_extra_whitespaces: model.remove_extra_whitespaces,
            vocab,
            inverse,
        })
    }

    /// `nmt_nfkc` normalization plus SentencePiece's whitespace handling;
    /// spaces come back escaped as `▁`.
    pub fn normalize(&self, text: &str) -> String {
        let mut s = String::with_capacity(text.len() + 3);
        for c in text.nfkc() {
            match c {
                '\u{1}'..='\u{8}'
                | '\u{b}'
                | '\u{e}'..='\u{1f}'
                | '\u{7f}'
                | '\u{8f}'
                | '\u{9f}' => {}
                '\t'
                | '\n'
                | '\u{c}'
                | '\r'
                | '\u{1680}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{2581}'
                | '\u{feff}'
                | '\u{fffd}' => s.push(' '),
                c => s.push(c),
            }
        }
        let s = if self.remove_extra_whitespaces {
            s.split(' ')
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            s
        };
        let mut out = String::with_capacity(s.len() + 3);
        if self.add_dummy_prefix && !s.is_empty() {
            out.push(SPACE);
        }
        out.extend(s.chars().map(|c| if c == ' ' { SPACE } else { c }));
        out
    }

    /// Viterbi segmentation into source pieces; runs of unknown characters
    /// become one `<unk>` piece, as in SentencePiece.
    pub fn pieces(&self, text: &str) -> Vec<String> {
        let norm = self.normalize(text);
        let chars: Vec<char> = norm.chars().collect();
        let n = chars.len();
        if n == 0 {
            return Vec::new();
        }
        // best[i]: (score, start of the last piece, is_unk) for the prefix of i chars.
        let mut best: Vec<Option<(f32, usize, bool)>> = vec![None; n + 1];
        best[0] = Some((0.0, 0, false));
        let mut buf = String::new();
        for i in 0..n {
            let Some((base, _, _)) = best[i] else {
                continue;
            };
            let mut has_single = false;
            buf.clear();
            for (len, &c) in chars[i..n.min(i + self.max_piece_chars)].iter().enumerate() {
                buf.push(c);
                if let Some(&score) = self.pieces.get(&buf) {
                    let end = i + len + 1;
                    let cand = base + score;
                    if best[end].is_none_or(|(s, _, _)| cand > s) {
                        best[end] = Some((cand, i, false));
                    }
                    if len == 0 {
                        has_single = true;
                    }
                }
            }
            if !has_single {
                let cand = base + self.unk_score;
                if best[i + 1].is_none_or(|(s, _, _)| cand > s) {
                    best[i + 1] = Some((cand, i, true));
                }
            }
        }
        let mut out: Vec<(String, bool)> = Vec::new();
        let mut end = n;
        while end > 0 {
            let Some((_, start, unk)) = best[end] else {
                break;
            };
            out.push((chars[start..end].iter().collect(), unk));
            end = start;
        }
        out.reverse();
        let mut merged: Vec<String> = Vec::with_capacity(out.len());
        let mut last_unk = false;
        for (p, unk) in out {
            if unk && last_unk {
                if let Some(prev) = merged.last_mut() {
                    prev.push_str(&p);
                }
            } else {
                merged.push(p);
            }
            last_unk = unk;
        }
        merged
    }

    /// Encoder input ids: pieces through `vocab.json` (unknown → `<unk>`), then `</s>`.
    pub fn encode(&self, text: &str) -> Vec<i64> {
        let mut ids: Vec<i64> = self
            .pieces(text)
            .iter()
            .map(|p| self.vocab.get(p).copied().unwrap_or(self.unk_id))
            .collect();
        ids.push(self.eos_id);
        ids
    }

    /// The text of one output id: `▁` becomes a space; special ids are empty.
    pub fn piece_text(&self, id: i64) -> String {
        if id == self.eos_id || id == self.pad_id || id == self.unk_id {
            return String::new();
        }
        usize::try_from(id)
            .ok()
            .and_then(|i| self.inverse.get(i))
            .map(|p| p.replace(SPACE, " "))
            .unwrap_or_default()
    }

    /// Decode output ids (special ids skipped, outer spaces trimmed).
    pub fn decode(&self, ids: &[i64]) -> String {
        let s: String = ids.iter().map(|&i| self.piece_text(i)).collect();
        s.trim().to_string()
    }
}

struct Model {
    pieces: Vec<(String, f32, PieceType)>,
    add_dummy_prefix: bool,
    remove_extra_whitespaces: bool,
}

/// A minimal protobuf reader for `sentencepiece_model.proto`'s `ModelProto`:
/// field 1 `pieces` (piece = 1, score = 2, type = 3) and field 3
/// `normalizer_spec` (add_dummy_prefix = 3, remove_extra_whitespaces = 4).
fn parse_model(buf: &[u8]) -> Result<Model, TranslateError> {
    let mut model = Model {
        pieces: Vec::new(),
        add_dummy_prefix: true,
        remove_extra_whitespaces: true,
    };
    let mut r = Reader { buf, pos: 0 };
    while !r.done() {
        let (field, wire) = r.key()?;
        match (field, wire) {
            (1, 2) => {
                let mut m = Reader {
                    buf: r.bytes()?,
                    pos: 0,
                };
                let (mut piece, mut score, mut ty) = (String::new(), 0f32, PieceType::Normal);
                while !m.done() {
                    match m.key()? {
                        (1, 2) => piece = String::from_utf8_lossy(m.bytes()?).into_owned(),
                        (2, 5) => score = f32::from_le_bytes(m.fixed4()?),
                        (3, 0) => {
                            ty = match m.varint()? {
                                2 => PieceType::Unknown,
                                3 => PieceType::Control,
                                4 => PieceType::UserDefined,
                                5 => PieceType::Unused,
                                6 => PieceType::Byte,
                                _ => PieceType::Normal,
                            }
                        }
                        (_, w) => m.skip(w)?,
                    }
                }
                model.pieces.push((piece, score, ty));
            }
            (3, 2) => {
                let mut m = Reader {
                    buf: r.bytes()?,
                    pos: 0,
                };
                while !m.done() {
                    match m.key()? {
                        (3, 0) => model.add_dummy_prefix = m.varint()? != 0,
                        (4, 0) => model.remove_extra_whitespaces = m.varint()? != 0,
                        (_, w) => m.skip(w)?,
                    }
                }
            }
            (_, w) => r.skip(w)?,
        }
    }
    Ok(model)
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn done(&self) -> bool {
        self.pos >= self.buf.len()
    }

    fn varint(&mut self) -> Result<u64, TranslateError> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let b = *self
                .buf
                .get(self.pos)
                .ok_or_else(|| err("truncated varint in source.spm"))?;
            self.pos += 1;
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(err("overlong varint in source.spm"))
    }

    fn key(&mut self) -> Result<(u64, u64), TranslateError> {
        let k = self.varint()?;
        Ok((k >> 3, k & 7))
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], TranslateError> {
        let end = self.pos.checked_add(n).filter(|&e| e <= self.buf.len());
        let end = end.ok_or_else(|| err("truncated field in source.spm"))?;
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn bytes(&mut self) -> Result<&'a [u8], TranslateError> {
        let n =
            usize::try_from(self.varint()?).map_err(|_| err("oversized field in source.spm"))?;
        self.take(n)
    }

    fn fixed4(&mut self) -> Result<[u8; 4], TranslateError> {
        let s = self.take(4)?;
        Ok([s[0], s[1], s[2], s[3]])
    }

    fn skip(&mut self, wire: u64) -> Result<(), TranslateError> {
        match wire {
            0 => self.varint().map(drop),
            1 => self.take(8).map(drop),
            2 => self.bytes().map(drop),
            5 => self.take(4).map(drop),
            w => Err(err(format!(
                "unsupported protobuf wire type {w} in source.spm"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Encode a tiny ModelProto by hand.
    fn proto(pieces: &[(&str, f32, u64)]) -> Vec<u8> {
        fn varint(mut v: u64, out: &mut Vec<u8>) {
            loop {
                let b = (v & 0x7f) as u8;
                v >>= 7;
                if v == 0 {
                    out.push(b);
                    break;
                }
                out.push(b | 0x80);
            }
        }
        let mut out = Vec::new();
        for (p, s, t) in pieces {
            let mut m = Vec::new();
            m.push(0x0a);
            varint(p.len() as u64, &mut m);
            m.extend_from_slice(p.as_bytes());
            m.push(0x15);
            m.extend_from_slice(&s.to_le_bytes());
            m.push(0x18);
            varint(*t, &mut m);
            out.push(0x0a);
            varint(m.len() as u64, &mut out);
            out.extend(m);
        }
        out
    }

    fn tok() -> SpmTokenizer {
        let spm = proto(&[
            ("<unk>", 0.0, 2),
            ("<s>", 0.0, 3),
            ("</s>", 0.0, 3),
            ("▁", -3.0, 1),
            ("▁こんにち", -5.0, 1),
            ("は", -2.0, 1),
            ("こ", -4.0, 1),
            ("ん", -4.0, 1),
            ("に", -4.0, 1),
            ("ち", -4.0, 1),
            ("?", -3.0, 1),
        ]);
        let vocab = r#"{"</s>":0,"<unk>":1,"▁":2,"▁こんにち":3,"は":4,"こ":5,"ん":6,"に":7,"ち":8,"?":9,"▁Hello":10,"<pad>":11}"#;
        SpmTokenizer::new(&spm, vocab).unwrap()
    }

    #[test]
    fn viterbi_prefers_the_best_path() {
        let t = tok();
        assert_eq!(t.pieces("こんにちは"), ["▁こんにち", "は"]);
        assert_eq!(t.encode("こんにちは"), [3, 4, 0]);
    }

    #[test]
    fn nfkc_and_whitespace_rules() {
        let t = tok();
        // Full-width question mark and ideographic space normalise (NFKC).
        assert_eq!(t.normalize("　こ？\n"), "▁こ?");
        assert_eq!(t.normalize("a  b\tc"), "▁a▁b▁c");
    }

    #[test]
    fn unknown_runs_merge_into_one_unk() {
        let t = tok();
        assert_eq!(t.pieces("こXYは"), ["▁", "こ", "XY", "は"]);
        assert_eq!(t.encode("こXYは"), [2, 5, 1, 4, 0]);
    }

    #[test]
    fn decode_skips_specials_and_unescapes() {
        let t = tok();
        assert_eq!(t.decode(&[11, 10, 9, 0]), "Hello?");
    }
}
