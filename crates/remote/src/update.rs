//! What the phone view shows, and how updates change it. The rules are the
//! overlay's (`crates/app/src/overlay.rs`): a new line starts a generation and
//! clears the error badge, deltas only append to the current generation until
//! it is done, a stale block list is ignored.

use std::collections::VecDeque;

use iwr_core::{Rect, Size};
use serde::{Deserialize, Serialize};

/// The longest source, translation or block text kept, in bytes. Longer text
/// is cut at a character boundary and further deltas are dropped.
pub const MAX_TEXT: usize = 16 * 1024;
/// The longest speaker name, in bytes.
pub const MAX_SPEAKER: usize = 256;
/// The longest error message, in bytes.
pub const MAX_MESSAGE: usize = 1024;
/// The most blocks an area update keeps.
pub const MAX_BLOCKS: usize = 200;

/// One change to what the overlay shows. Mirrors the bus's `Command::Line`,
/// `Delta`, `Done`, `Error`, `Blocks`, `BlockDelta`, `ClearArea` and `Pause`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Update {
    /// A new source line is on screen; its translation follows as deltas.
    Line {
        generation: u64,
        source: String,
        #[serde(default)]
        speaker: Option<String>,
    },
    /// Translated text to append to the current line.
    Delta { generation: u64, text: String },
    /// The translation of `generation` (a line or an area) is complete.
    Done { generation: u64 },
    /// Show an error badge; the last good text stays. The next line clears it.
    Error { message: String },
    /// Area mode: the text blocks of the picked area, replacing the previous
    /// ones. Rects are in frame coordinates (`0..frame.width`, `0..frame.height`,
    /// e.g. logical pixels relative to the area's top-left corner).
    Blocks {
        generation: u64,
        frame: Size,
        blocks: Vec<Block>,
    },
    /// Translated text to append to block `index` of `generation`.
    BlockDelta {
        generation: u64,
        index: usize,
        text: String,
    },
    /// Area mode ended: back to subtitle lines.
    ClearArea,
    /// Translating paused or resumed on the PC.
    Paused { paused: bool },
}

/// One text block of the area.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Block {
    /// Where the block is, in frame coordinates.
    pub rect: Rect,
    pub source: String,
    /// Translation so far; `BlockDelta` appends.
    #[serde(default)]
    pub text: String,
}

/// A subtitle line.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LineState {
    pub generation: u64,
    pub speaker: Option<String>,
    pub source: String,
    /// Translation so far.
    pub text: String,
    pub done: bool,
}

/// The current area-mode blocks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AreaState {
    pub generation: u64,
    pub frame: Size,
    pub blocks: Vec<Block>,
    pub done: bool,
}

/// Everything the page shows; what a client gets when it connects.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ViewState {
    /// The current line.
    pub line: Option<LineState>,
    /// Earlier lines, oldest first.
    pub history: VecDeque<LineState>,
    /// The error badge, if any.
    pub badge: Option<String>,
    pub paused: bool,
    /// Area mode's blocks, if an area is being translated.
    pub area: Option<AreaState>,
}

/// `s` cut to at most `max` bytes at a character boundary.
fn cut(mut s: String, max: usize) -> String {
    if s.len() > max {
        let mut end = max;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

/// Append `add` to `to` within `max` bytes; returns what was appended.
fn append(to: &mut String, add: String, max: usize) -> Option<String> {
    let room = max.saturating_sub(to.len());
    let add = cut(add, room);
    if add.is_empty() {
        return None;
    }
    to.push_str(&add);
    Some(add)
}

fn finite(r: &Rect) -> bool {
    [r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite())
}

impl ViewState {
    /// Apply `update`, keeping at most `history` earlier lines. Returns the
    /// update as applied (text may be cut) when it changed anything, which is
    /// exactly what clients must apply to stay equal to a fresh snapshot.
    pub fn apply(&mut self, update: Update, history: usize) -> Option<Update> {
        match update {
            Update::Line {
                generation,
                source,
                speaker,
            } => {
                if let Some(cur) = self.line.take() {
                    if generation < cur.generation {
                        self.line = Some(cur); // stale
                        return None;
                    }
                    let shown = !cur.text.is_empty() || !cur.source.is_empty();
                    if generation != cur.generation && shown {
                        self.history.push_back(cur);
                    }
                    while self.history.len() > history {
                        self.history.pop_front();
                    }
                }
                let source = cut(source, MAX_TEXT);
                let speaker = speaker
                    .map(|s| cut(s, MAX_SPEAKER))
                    .filter(|s| !s.is_empty());
                self.line = Some(LineState {
                    generation,
                    speaker: speaker.clone(),
                    source: source.clone(),
                    text: String::new(),
                    done: false,
                });
                self.badge = None;
                Some(Update::Line {
                    generation,
                    source,
                    speaker,
                })
            }
            Update::Delta { generation, text } => {
                let line = self.line.as_mut()?;
                if line.generation != generation || line.done {
                    return None;
                }
                let text = append(&mut line.text, text, MAX_TEXT)?;
                Some(Update::Delta { generation, text })
            }
            Update::Done { generation } => {
                let mut changed = false;
                if let Some(line) = self.line.as_mut()
                    && line.generation == generation
                    && !line.done
                {
                    line.done = true;
                    changed = true;
                }
                if let Some(area) = self.area.as_mut()
                    && area.generation == generation
                    && !area.done
                {
                    area.done = true;
                    changed = true;
                }
                changed.then_some(Update::Done { generation })
            }
            Update::Error { message } => {
                let message = cut(message, MAX_MESSAGE);
                if self.badge.as_deref() == Some(message.as_str()) {
                    return None;
                }
                self.badge = Some(message.clone());
                Some(Update::Error { message })
            }
            Update::Blocks {
                generation,
                frame,
                blocks,
            } => {
                if self
                    .area
                    .as_ref()
                    .is_some_and(|a| generation < a.generation)
                {
                    return None; // stale
                }
                let blocks: Vec<Block> = blocks
                    .into_iter()
                    .filter(|b| finite(&b.rect))
                    .take(MAX_BLOCKS)
                    .map(|b| Block {
                        rect: b.rect,
                        source: cut(b.source, MAX_TEXT),
                        text: cut(b.text, MAX_TEXT),
                    })
                    .collect();
                let frame = if frame.width.is_finite()
                    && frame.height.is_finite()
                    && frame.width > 0.0
                    && frame.height > 0.0
                {
                    frame
                } else {
                    // Unknown frame: the blocks' extent.
                    let w = blocks.iter().map(|b| b.rect.x + b.rect.width);
                    let h = blocks.iter().map(|b| b.rect.y + b.rect.height);
                    Size::new(w.fold(1.0, f32::max), h.fold(1.0, f32::max))
                };
                self.area = Some(AreaState {
                    generation,
                    frame,
                    blocks: blocks.clone(),
                    done: false,
                });
                Some(Update::Blocks {
                    generation,
                    frame,
                    blocks,
                })
            }
            Update::BlockDelta {
                generation,
                index,
                text,
            } => {
                let area = self.area.as_mut()?;
                if area.generation != generation || area.done {
                    return None;
                }
                let block = area.blocks.get_mut(index)?;
                let text = append(&mut block.text, text, MAX_TEXT)?;
                Some(Update::BlockDelta {
                    generation,
                    index,
                    text,
                })
            }
            Update::ClearArea => self.area.take().map(|_| Update::ClearArea),
            Update::Paused { paused } => {
                if self.paused == paused {
                    return None;
                }
                self.paused = paused;
                Some(Update::Paused { paused })
            }
        }
    }
}

/// An update as sent: `{"seq":N,"type":…,…}`.
pub(crate) fn wire(seq: u64, update: &Update) -> String {
    #[derive(Serialize)]
    struct Wire<'a> {
        seq: u64,
        #[serde(flatten)]
        update: &'a Update,
    }
    serde_json::to_string(&Wire { seq, update }).unwrap_or_else(|_| String::from("{}"))
}

/// The state as sent to a client that just connected.
pub(crate) fn snapshot(seq: u64, theme: u64, state: &ViewState) -> String {
    #[derive(Serialize)]
    struct Snapshot<'a> {
        #[serde(rename = "type")]
        kind: &'static str,
        seq: u64,
        theme: u64,
        #[serde(flatten)]
        state: &'a ViewState,
    }
    serde_json::to_string(&Snapshot {
        kind: "snapshot",
        seq,
        theme,
        state,
    })
    .unwrap_or_else(|_| String::from("{}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(g: u64, src: &str) -> Update {
        Update::Line {
            generation: g,
            source: src.into(),
            speaker: Some("Aoi".into()),
        }
    }

    fn delta(g: u64, t: &str) -> Update {
        Update::Delta {
            generation: g,
            text: t.into(),
        }
    }

    #[test]
    fn deltas_append_until_done_and_old_lines_move_to_history() {
        let mut s = ViewState::default();
        assert!(s.apply(line(1, "こんにちは"), 50).is_some());
        assert!(s.apply(delta(1, "Hel"), 50).is_some());
        assert!(s.apply(delta(1, "lo"), 50).is_some());
        assert!(s.apply(delta(2, "wrong generation"), 50).is_none());
        assert!(s.apply(Update::Done { generation: 1 }, 50).is_some());
        assert!(
            s.apply(Update::Done { generation: 1 }, 50).is_none(),
            "twice"
        );
        assert!(s.apply(delta(1, "after done"), 50).is_none());
        let cur = s.line.clone().unwrap();
        assert_eq!(cur.text, "Hello");
        assert!(cur.done);
        s.apply(line(2, "さようなら"), 50);
        assert_eq!(s.history.len(), 1);
        assert_eq!(s.history[0].text, "Hello");
        assert_eq!(s.line.as_ref().unwrap().generation, 2);
        assert!(s.apply(line(1, "stale"), 50).is_none());
        assert_eq!(s.line.as_ref().unwrap().source, "さようなら");
    }

    #[test]
    fn history_is_capped_oldest_first() {
        let mut s = ViewState::default();
        for g in 1..=10 {
            s.apply(line(g, &format!("l{g}")), 3);
            s.apply(delta(g, "x"), 3);
        }
        let gens: Vec<u64> = s.history.iter().map(|l| l.generation).collect();
        assert_eq!(gens, vec![7, 8, 9]);
    }

    #[test]
    fn a_new_line_clears_the_badge_and_errors_dedupe() {
        let mut s = ViewState::default();
        s.apply(line(1, "a"), 50);
        assert!(
            s.apply(
                Update::Error {
                    message: "Offline".into()
                },
                50
            )
            .is_some()
        );
        assert!(
            s.apply(
                Update::Error {
                    message: "Offline".into()
                },
                50
            )
            .is_none()
        );
        assert_eq!(s.badge.as_deref(), Some("Offline"));
        s.apply(line(2, "b"), 50);
        assert_eq!(s.badge, None);
    }

    #[test]
    fn text_is_cut_at_a_char_boundary_and_further_deltas_dropped() {
        let mut s = ViewState::default();
        s.apply(line(1, &"あ".repeat(MAX_TEXT)), 50);
        let src = &s.line.as_ref().unwrap().source;
        assert!(src.len() <= MAX_TEXT && src.len() > MAX_TEXT - 3);
        let big = "é".repeat(MAX_TEXT);
        let applied = s.apply(delta(1, &big), 50).unwrap();
        let Update::Delta { text, .. } = applied else {
            panic!()
        };
        assert!(text.len() <= MAX_TEXT);
        assert!(s.apply(delta(1, "more"), 50).is_none());
    }

    fn block(x: f32, src: &str) -> Block {
        Block {
            rect: Rect::new(x, 10.0, 100.0, 20.0),
            source: src.into(),
            text: String::new(),
        }
    }

    #[test]
    fn blocks_replace_ignore_stale_and_take_deltas() {
        let mut s = ViewState::default();
        let frame = Size::new(1280.0, 720.0);
        let b = |g: u64, n: usize| Update::Blocks {
            generation: g,
            frame,
            blocks: (0..n).map(|i| block(i as f32 * 120.0, "曲")).collect(),
        };
        assert!(s.apply(b(5, 2), 50).is_some());
        assert!(s.apply(b(4, 7), 50).is_none(), "stale");
        let bd = |i: usize, t: &str| Update::BlockDelta {
            generation: 5,
            index: i,
            text: t.into(),
        };
        assert!(s.apply(bd(1, "Song"), 50).is_some());
        assert!(s.apply(bd(9, "out of range"), 50).is_none());
        assert!(s.apply(Update::Done { generation: 5 }, 50).is_some());
        assert!(s.apply(bd(0, "late"), 50).is_none());
        let a = s.area.clone().unwrap();
        assert_eq!(a.blocks[1].text, "Song");
        assert_eq!(a.blocks[0].text, "");
        assert!(s.apply(b(6, 1), 50).is_some());
        assert_eq!(s.area.as_ref().unwrap().blocks.len(), 1);
        assert!(s.apply(Update::ClearArea, 50).is_some());
        assert!(s.apply(Update::ClearArea, 50).is_none());
        assert!(s.area.is_none());
    }

    #[test]
    fn bad_numbers_never_reach_clients() {
        let mut s = ViewState::default();
        let mut nan = block(0.0, "x");
        nan.rect.width = f32::NAN;
        let applied = s
            .apply(
                Update::Blocks {
                    generation: 1,
                    frame: Size::new(f32::INFINITY, 0.0),
                    blocks: vec![nan, block(50.0, "ok")],
                },
                50,
            )
            .unwrap();
        let json = wire(1, &applied);
        assert!(!json.contains("null"), "{json}");
        let a = s.area.unwrap();
        assert_eq!(a.blocks.len(), 1);
        assert_eq!(a.frame, Size::new(150.0, 30.0));
    }

    #[test]
    fn wire_and_snapshot_shapes() {
        let json = wire(7, &delta(3, "Hi"));
        assert_eq!(
            json,
            r#"{"seq":7,"type":"delta","generation":3,"text":"Hi"}"#
        );
        let mut s = ViewState::default();
        s.apply(line(3, "やあ"), 50);
        let snap: serde_json::Value = serde_json::from_str(&snapshot(9, 2, &s)).unwrap();
        assert_eq!(snap["type"], "snapshot");
        assert_eq!(snap["seq"], 9);
        assert_eq!(snap["theme"], 2);
        assert_eq!(snap["line"]["source"], "やあ");
        assert_eq!(snap["line"]["speaker"], "Aoi");
        assert_eq!(snap["paused"], false);
        assert!(snap["area"].is_null());
        // Clients can read a snapshot back as a ViewState.
        let back: ViewState = serde_json::from_value(snap).unwrap();
        assert_eq!(back, s);
    }
}
