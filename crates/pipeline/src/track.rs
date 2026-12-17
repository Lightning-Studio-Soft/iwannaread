//! Area mode: the blocks on screen, followed from one read to the next.
//!
//! A read of a moving, noisy screen (a capture card's MJPEG, an animated
//! menu) never comes back quite the same. On a real Switch the "− Help" hint
//! was read as "ヘルプ+オプション" and "ーヘルプ+オプション" in turn, 30 px
//! apart, so the translation jumped every second, each variant was a new
//! translation, and blocks came and went with OCR misses (the real-card
//! PC). So a block that is still there, in the same place
//! with nearly the same text, keeps its place, its text and its translation;
//! one that a single read missed stays for that read.

use iwr_core::Rect;
use iwr_vision::text::comparison_key;

use crate::ocr::BlockJob;

/// A block on screen.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Shown {
    pub block: BlockJob,
    /// [`key`] of the block's source: what translations are remembered by.
    pub key: String,
    /// Reads in a row that did not see it.
    pub missed: u8,
    /// Reported gone, then read again in place: what moved under it was
    /// not its text (an animated background), so it is no longer watched.
    pub noisy: bool,
}

/// What translations and comparisons go by: [`comparison_key`] without a
/// leading ー. No Japanese word starts with one, and a controller button's
/// "−" in front of a hint ("− ヘルプ") is read as one only some of the time.
pub(crate) fn key(source: &str) -> String {
    comparison_key(source).trim_start_matches('ー').to_string()
}

/// Two reads of the same text: equal keys, or one edit in three characters
/// at most (OCR noise: a dropped mark, a misread kana).
fn same_text(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let longest = a.len().max(b.len());
    longest >= 3 && edit_distance(&a, &b) * 3 <= longest
}

/// The read extends the shown text (both [`key`]s) by two glyphs or more at
/// its end: a line typing out, so new text, however few edits apart. Read as
/// noise, a line that grew by 6 of 24 glyphs kept its first part, and that
/// part was what got translated (the typing test).
fn grew(shown: &str, read: &str) -> bool {
    let (s, r) = (shown.chars().count(), read.chars().count());
    // The last glyph read may have been half drawn.
    let stem: String = shown.chars().take(s.saturating_sub(1).max(1)).collect();
    r >= s + 2 && read.starts_with(&stem)
}

pub(crate) fn edit_distance(a: &[char], b: &[char]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let up = row[j + 1];
            row[j + 1] = (diag + usize::from(ca != cb)).min(up + 1).min(row[j] + 1);
            diag = up;
        }
    }
    row[b.len()]
}

fn area(r: &Rect) -> f32 {
    r.width.max(0.0) * r.height.max(0.0)
}

fn overlap(a: &Rect, b: &Rect) -> f32 {
    let w = (a.x + a.width).min(b.x + b.width) - a.x.max(b.x);
    let h = (a.y + a.height).min(b.y + b.height) - a.y.max(b.y);
    if w <= 0.0 || h <= 0.0 { 0.0 } else { w * h }
}

/// Intersection over union.
fn iou(a: &Rect, b: &Rect) -> f32 {
    let i = overlap(a, b);
    let u = area(a) + area(b) - i;
    if u <= 0.0 { 0.0 } else { i / u }
}

/// The same place: they overlap by a third, or one's centre is in the other
/// (a block that gained or lost a glyph at one end).
fn same_place(a: &Rect, b: &Rect) -> bool {
    let inside = |r: &Rect, p: (f32, f32)| {
        p.0 >= r.x && p.0 <= r.x + r.width && p.1 >= r.y && p.1 <= r.y + r.height
    };
    let centre = |r: &Rect| (r.x + r.width / 2.0, r.y + r.height / 2.0);
    iou(a, b) >= 0.33 || inside(a, centre(b)) || inside(b, centre(a))
}

/// The blocks to show after a read: `read` matched against `shown`, in the
/// read's order, then the blocks kept although this read missed them.
///
/// - A read block matching a shown one (same place, same text) is the shown
///   one, unchanged: place, room, colours and source text.
/// - Any other read block is new.
/// - A shown block nothing matched stays one read, unless a new block
///   overlaps it (new text there), most of the screen changed, or its text
///   left the picture since it was read (`gone[i]`, [`crate::probe`]).
/// - A matched block takes this read's probe: the next frames are compared
///   with the newest picture of it. One reported gone but read again in
///   place is [`Shown::noisy`] and watched no more.
pub(crate) fn follow(shown: &[Shown], read: Vec<BlockJob>, gone: &[bool]) -> Vec<Shown> {
    let mut taken = vec![false; shown.len()];
    let mut out: Vec<Shown> = Vec::with_capacity(read.len());
    let mut fresh: Vec<Rect> = Vec::new();
    let mut matched = 0;
    for b in read {
        let k = key(&b.source);
        let best = shown
            .iter()
            .enumerate()
            .filter(|(i, s)| {
                !taken[*i]
                    && same_place(&s.block.rect, &b.rect)
                    && same_text(&s.key, &k)
                    && !grew(&s.key, &k)
            })
            .max_by(|(_, x), (_, y)| {
                iou(&x.block.rect, &b.rect).total_cmp(&iou(&y.block.rect, &b.rect))
            })
            .map(|(i, _)| i);
        match best {
            Some(i) => {
                taken[i] = true;
                matched += 1;
                let mut s = Shown {
                    missed: 0,
                    ..shown[i].clone()
                };
                s.noisy |= gone.get(i).copied().unwrap_or(false);
                s.block.probe = if s.noisy { None } else { b.probe };
                out.push(s);
            }
            None => {
                fresh.push(b.rect);
                out.push(Shown {
                    block: b,
                    key: k,
                    missed: 0,
                    noisy: false,
                });
            }
        }
    }
    // Most of the screen went: a new screen, so nothing stays from the old.
    let same_screen = matched * 2 >= shown.len();
    for (i, s) in shown.iter().enumerate() {
        let replaced = fresh.iter().any(|r| overlap(r, &s.block.rect) > 0.0);
        let gone = gone.get(i).copied().unwrap_or(false);
        if !taken[i] && same_screen && s.missed == 0 && !replaced && !gone {
            out.push(Shown {
                missed: s.missed + 1,
                ..s.clone()
            });
        }
    }
    out
}

/// The [`key`] of what the last read had in `rect`'s place, when it was
/// another text: the line a growing block grew from.
pub(crate) fn before<'a>(shown: &'a [Shown], rect: &Rect, key: &str) -> Option<&'a str> {
    shown
        .iter()
        .filter(|s| s.key != key && same_place(&s.block.rect, rect))
        .max_by(|x, y| iou(&x.block.rect, rect).total_cmp(&iou(&y.block.rect, rect)))
        .map(|s| s.key.as_str())
}

/// Labels and names are this short or shorter (the app's label limit,
/// `translate::SCREEN_NOTE_LABEL_CHARS`); they appear whole and never wait.
const LABEL_GLYPHS: usize = 12;

/// Whether a block may still be typing out. Games draw a line a few glyphs
/// at a time, and a read between two glyphs sees only its start: on the real-card PC
/// 「でも、【F1」, then 「でも、【FIing」, then the whole line, in half a
/// second, and each piece was translated and shown. So a block waits when
/// - it grew from what its place showed last read (`before`, a [`key`]);
/// - or it looks cut off, whatever was there before (a new line usually
///   replaces the last one in the same box): it ends in a comma, or a
///   bracket is still open;
/// - or it is as long as a dialogue line (more than [`LABEL_GLYPHS`]) and
///   does not end a sentence: the first read of a line typing out has
///   nothing before it to have grown from.
///
/// A block that ends a sentence never waits, so a whole line goes at once;
/// nor do name plates and menu labels, which appear whole.
pub(crate) fn typing(before: Option<&str>, source: &str) -> bool {
    let text = source.trim_end();
    let Some(last) = text.chars().last() else {
        return false;
    };
    if "。．.！!？?…‥」』）)】〉》♪～〜".contains(last) {
        return false;
    }
    let grew = before.is_some_and(|b| {
        // The last glyph read may have been half drawn.
        let n = b.chars().count();
        let stem: String = b.chars().take(n.saturating_sub(1).max(1)).collect();
        let k = key(source);
        k.chars().count() > n && k.starts_with(&stem)
    });
    let open = |o: char, c: char| text.matches(o).count() > text.matches(c).count();
    let cut = "、，,".contains(last)
        || open('「', '」')
        || open('『', '』')
        || open('【', '】')
        || open('（', '）')
        || open('(', ')');
    let long = key(source).chars().count() > LABEL_GLYPHS;
    grew || cut || long
}

/// The same blocks in the same places: nothing to send.
pub(crate) fn unchanged(a: &[Shown], b: &[Shown]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| x.key == y.key && x.block.rect == y.block.rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use iwr_bus::Align;

    fn block(source: &str, x: f32, y: f32, w: f32, h: f32) -> BlockJob {
        BlockJob {
            rect: Rect::new(x, y, w, h),
            source: source.into(),
            fill: None,
            color: None,
            align: Align::Left,
            uniform: false,
            room: None,
            line_height: h,
            vertical: false,
            probe: None,
        }
    }

    fn shown(blocks: &[BlockJob]) -> Vec<Shown> {
        follow(&[], blocks.to_vec(), &[])
    }

    /// Two reads of a rhythm game's song select through an MS2109 card,
    /// replayed (`examples/replay.rs`): the − button read or not, 30 px apart.
    #[test]
    fn a_hint_read_with_and_without_its_button_stays_put() {
        let first = shown(&[
            block("ヘルプ+オプション", 36.0, 1017.0, 326.0, 47.0),
            block("決定", 1700.0, 900.0, 160.0, 80.0),
        ]);
        let next = follow(
            &first,
            vec![
                block("ーヘルプ+オプション", 6.0, 1019.0, 365.0, 46.0),
                block("決定", 1701.0, 899.0, 160.0, 81.0),
            ],
            &[],
        );
        assert!(unchanged(&first, &next), "{next:#?}");
        assert_eq!(next[0].block.source, "ヘルプ+オプション");
        assert_eq!(key("ーヘルプ+オプション"), key("ヘルプ+オプション"));
    }

    #[test]
    fn new_text_in_the_same_place_replaces_the_old() {
        let first = shown(&[block("おはよう、一葉", 100.0, 800.0, 600.0, 50.0)]);
        let next = follow(
            &first,
            vec![block("今日は駅前の本屋に行こう", 100.0, 800.0, 700.0, 50.0)],
            &[],
        );
        assert_eq!(next.len(), 1, "the old line does not linger: {next:#?}");
        assert_eq!(next[0].block.source, "今日は駅前の本屋に行こう");
    }

    #[test]
    fn a_block_one_read_missed_stays_for_that_read_only() {
        let first = shown(&[
            block("ストーリー", 100.0, 100.0, 200.0, 40.0),
            block("コレクション", 100.0, 200.0, 200.0, 40.0),
            block("オプション", 100.0, 300.0, 200.0, 40.0),
        ]);
        let missed = follow(
            &first,
            vec![
                block("ストーリー", 100.0, 100.0, 200.0, 40.0),
                block("オプション", 100.0, 300.0, 200.0, 40.0),
            ],
            &[],
        );
        assert_eq!(missed.len(), 3, "{missed:#?}");
        assert_eq!(missed[2].block.source, "コレクション");
        assert_eq!(missed[2].missed, 1);
        let again = follow(
            &missed,
            vec![
                block("ストーリー", 100.0, 100.0, 200.0, 40.0),
                block("オプション", 100.0, 300.0, 200.0, 40.0),
            ],
            &[],
        );
        assert_eq!(again.len(), 2, "gone after two reads: {again:#?}");
    }

    /// The capture saw its text leave the picture: no read's grace.
    #[test]
    fn a_block_whose_text_went_is_not_kept() {
        let first = shown(&[
            block("ストーリー", 100.0, 100.0, 200.0, 40.0),
            block("コレクション", 100.0, 200.0, 200.0, 40.0),
            block("オプション", 100.0, 300.0, 200.0, 40.0),
        ]);
        let next = follow(
            &first,
            vec![
                block("ストーリー", 100.0, 100.0, 200.0, 40.0),
                block("オプション", 100.0, 300.0, 200.0, 40.0),
            ],
            &[false, true, false],
        );
        assert_eq!(next.len(), 2, "{next:#?}");
    }

    #[test]
    fn a_new_screen_drops_everything_old_at_once() {
        let first = shown(&[
            block("ストーリー", 100.0, 100.0, 200.0, 40.0),
            block("コレクション", 100.0, 200.0, 200.0, 40.0),
            block("オプション", 100.0, 300.0, 200.0, 40.0),
        ]);
        let next = follow(
            &first,
            vec![block("プレイを中断しますか？", 700.0, 400.0, 500.0, 50.0)],
            &[],
        );
        assert_eq!(next.len(), 1, "{next:#?}");
    }

    #[test]
    fn similar_text_elsewhere_is_another_block() {
        let first = shown(&[block("選択", 100.0, 1000.0, 80.0, 40.0)]);
        let next = follow(
            &first,
            vec![
                block("選択", 100.0, 1000.0, 80.0, 40.0),
                block("選択", 900.0, 1000.0, 80.0, 40.0),
            ],
            &[],
        );
        assert_eq!(next.len(), 2);
        assert_eq!(next[1].block.rect.x, 900.0);
    }

    #[test]
    fn noise_is_one_edit_in_three() {
        assert!(same_text("ステージ選択", "ステーシ選択"));
        assert!(
            !same_text("はい", "いい"),
            "two-letter words must match exactly"
        );
        assert!(!same_text("ストーリー", "オプション"));
        assert_eq!(edit_distance(&['a', 'b'], &['a', 'b', 'c']), 1);
    }

    /// A real-card log (2026-10-18): a line typing out, read three times, and what
    /// must not wait.
    #[test]
    fn a_line_typing_out_waits_and_a_whole_one_does_not() {
        let k = |s: &str| key(s);
        // Read between glyphs: cut off, or grown from the last read.
        assert!(typing(None, "でも、【F1"), "a bracket still open");
        assert!(typing(Some(&k("前の台詞だ")), "広さ、"), "ends in a comma");
        assert!(typing(Some(&k("でも、【F1")), "でも、【FIing"));
        assert!(typing(
            Some(&k("そうだ、自分も")),
            "そうだ、自分も早く師匠の"
        ));
        // Whole: ends a sentence, even when it grew.
        assert!(!typing(
            Some(&k("でも、【FIing")),
            "でも、【FIingPosse】も捨てがたいんだよなあ……う一ん！"
        ));
        assert!(!typing(None, "わあ……すごい！"));
        assert!(!typing(None, "「行くぞ」"));
        // Labels and names appear whole; other text in the place is not a start.
        assert!(!typing(None, "観客B"));
        assert!(!typing(None, "ストーリー"));
        assert!(!typing(Some(&k("ストーリー")), "コレクション"));
        assert!(!typing(None, ""));
    }

    /// A line that grew at its end is new text, though few edits apart; one
    /// glyph more or less at the end is still noise.
    #[test]
    fn a_line_that_grew_is_new_text() {
        let part = "でも、【ミッドナイトズ】も捨てがた";
        let whole = "でも、【ミッドナイトズ】も捨てがたいんだよなあ！";
        let shown = vec![Shown {
            block: block(part, 100.0, 400.0, 600.0, 40.0),
            key: key(part),
            missed: 0,
            noisy: false,
        }];
        let next = follow(
            &shown,
            vec![block(whole, 100.0, 400.0, 760.0, 40.0)],
            &[false],
        );
        assert_eq!(next.len(), 1);
        assert_eq!(next[0].key, key(whole), "the grown line replaces its part");
        assert!(same_text(&key(part), &key(whole)), "few edits apart");
        assert!(grew(&key(part), &key(whole)));
        assert!(!grew(&key(whole), &key(part)));
        assert!(
            !grew(&key("ステージ選"), &key("ステージ選択")),
            "one glyph more"
        );
    }
}
