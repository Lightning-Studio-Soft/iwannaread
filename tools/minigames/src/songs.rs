//! The rhythm game's songs: original titles, made-up artists and lyrics
//! written for these tests, each line with its reference English
//! translation. Song structure repeats choruses, like real songs, so a
//! translation memory sees lines come back.

/// A lyric line: Japanese, English.
pub type Lyric = (&'static str, &'static str);

#[derive(Debug, Clone, Copy)]
pub struct Song {
    pub id: &'static str,
    pub title: &'static str,
    pub title_en: &'static str,
    pub artist: &'static str,
    pub artist_en: &'static str,
    pub bpm: f64,
    /// Beats before the first lyric, and per lyric line.
    pub intro_beats: f64,
    pub beats_per_line: f64,
    pub outro_beats: f64,
    /// The levels of the three difficulties.
    pub levels: [u8; 3],
    /// The sung lines in order (choruses repeated).
    pub lines: &'static [Lyric],
}

impl Song {
    pub fn beat_ms(&self) -> f64 {
        60_000.0 / self.bpm
    }

    pub fn line_ms(&self) -> f64 {
        self.beats_per_line * self.beat_ms()
    }

    pub fn intro_ms(&self) -> f64 {
        self.intro_beats * self.beat_ms()
    }

    /// When the song ends (after the outro), from its start.
    pub fn length_ms(&self) -> f64 {
        self.intro_ms()
            + self.lines.len() as f64 * self.line_ms()
            + self.outro_beats * self.beat_ms()
    }

    /// The lyric line sung at `t` ms, if any.
    pub fn line_at(&self, t: f64) -> Option<usize> {
        if t < self.intro_ms() {
            return None;
        }
        let i = ((t - self.intro_ms()) / self.line_ms()).floor() as usize;
        (i < self.lines.len()).then_some(i)
    }
}

/// Difficulty names: (Japanese, English).
pub const DIFFICULTIES: [(&str, &str); 3] = [
    ("かんたん", "Easy"),
    ("ふつう", "Normal"),
    ("むずかしい", "Hard"),
];

const STARDUST_VERSE: [Lyric; 4] = [
    (
        "駅のホームで 星を数えた",
        "I counted stars on the station platform",
    ),
    (
        "終電はもう 行ってしまった",
        "The last train has already gone",
    ),
    ("ポケットには 片道切符", "A one-way ticket in my pocket"),
    (
        "行き先なんて 書いてないけど",
        "Though it doesn't say where it goes",
    ),
];
const STARDUST_CHORUS: [Lyric; 4] = [
    ("走れ 走れ 星屑の道", "Run, run, down the stardust road"),
    ("夜明けまでに 君に会いたい", "I want to see you before dawn"),
    (
        "転んだって 笑い飛ばして",
        "Even if I fall, I'll laugh it off",
    ),
    ("光の速さで 駆けていく", "I'll dash at the speed of light"),
];
const STARDUST_VERSE2: [Lyric; 4] = [
    (
        "自販機の灯り ひとりぼっち",
        "The vending machine's light, all alone",
    ),
    (
        "缶コーヒーで 指を温めた",
        "I warmed my fingers on a can of coffee",
    ),
    ("遠くで鳴った 踏切の音", "A railroad crossing rang far away"),
    ("合図みたいに 胸が鳴った", "My heart rang out like a signal"),
];

const STARDUST: &[Lyric] = &[
    STARDUST_VERSE[0],
    STARDUST_VERSE[1],
    STARDUST_VERSE[2],
    STARDUST_VERSE[3],
    STARDUST_CHORUS[0],
    STARDUST_CHORUS[1],
    STARDUST_CHORUS[2],
    STARDUST_CHORUS[3],
    STARDUST_VERSE2[0],
    STARDUST_VERSE2[1],
    STARDUST_VERSE2[2],
    STARDUST_VERSE2[3],
    STARDUST_CHORUS[0],
    STARDUST_CHORUS[1],
    STARDUST_CHORUS[2],
    STARDUST_CHORUS[3],
];

const NEON_VERSE: [Lyric; 4] = [
    (
        "チャイムが鳴ったら 魔法の時間",
        "When the bell rings, it's magic time",
    ),
    (
        "カバンを投げて 屋上へダッシュ",
        "Toss the bag and dash to the roof",
    ),
    (
        "ノートの端の 落書きたちが",
        "The doodles in my notebook's margins",
    ),
    (
        "今夜はステージで 踊りだす",
        "Start dancing on stage tonight",
    ),
];
const NEON_CHORUS: [Lyric; 4] = [
    ("放課後ネオン 光って", "After-school neon, shine"),
    ("ボリュームを上げて もっと", "Turn up the volume, more"),
    ("宿題なんて あとでいい", "Homework can wait till later"),
    ("今だけは 主人公", "Just for now, I'm the hero"),
];
const NEON_VERSE2: [Lyric; 4] = [
    (
        "先生にはナイショ 秘密のバンド",
        "Don't tell the teacher, a secret band",
    ),
    ("音楽室の 鍵を借りて", "We borrowed the music room key"),
    (
        "ギターは古いし ドラムは段ボール",
        "The guitar is old and the drums are cardboard",
    ),
    (
        "それでも最高の 音がする",
        "But it still sounds like the best",
    ),
];
const NEON_BRIDGE: [Lyric; 2] = [
    ("いつか大人に なったとしても", "Even if someday I grow up"),
    ("この夕焼けを 忘れない", "I won't forget this sunset"),
];

const NEON: &[Lyric] = &[
    NEON_VERSE[0],
    NEON_VERSE[1],
    NEON_VERSE[2],
    NEON_VERSE[3],
    NEON_CHORUS[0],
    NEON_CHORUS[1],
    NEON_CHORUS[2],
    NEON_CHORUS[3],
    NEON_VERSE2[0],
    NEON_VERSE2[1],
    NEON_VERSE2[2],
    NEON_VERSE2[3],
    NEON_CHORUS[0],
    NEON_CHORUS[1],
    NEON_CHORUS[2],
    NEON_CHORUS[3],
    NEON_BRIDGE[0],
    NEON_BRIDGE[1],
    NEON_CHORUS[0],
    NEON_CHORUS[3],
];

const HIDAMARI_VERSE: [Lyric; 4] = [
    (
        "窓辺の猫が あくびをひとつ",
        "The cat by the window gives a yawn",
    ),
    ("洗濯物が 風と遊ぶ", "The laundry plays with the wind"),
    (
        "急がなくても 大丈夫だよ",
        "It's okay, you don't have to hurry",
    ),
    ("お日様は まだ高いから", "Because the sun is still high"),
];
const HIDAMARI_CHORUS: [Lyric; 4] = [
    ("ひだまりの中で 歌おう", "Let's sing in the sunny spot"),
    ("小さな声でも 届くよ", "Even a small voice will reach"),
    ("昨日の涙も 乾いて", "Yesterday's tears have dried"),
    (
        "明日はきっと 晴れるから",
        "Because tomorrow will surely be clear",
    ),
];
const HIDAMARI_VERSE2: [Lyric; 2] = [
    (
        "お茶をいれたら 話をしよう",
        "Once the tea is made, let's talk",
    ),
    ("なんでもない日の 宝物", "Treasures of an ordinary day"),
];

const HIDAMARI: &[Lyric] = &[
    HIDAMARI_VERSE[0],
    HIDAMARI_VERSE[1],
    HIDAMARI_VERSE[2],
    HIDAMARI_VERSE[3],
    HIDAMARI_CHORUS[0],
    HIDAMARI_CHORUS[1],
    HIDAMARI_CHORUS[2],
    HIDAMARI_CHORUS[3],
    HIDAMARI_VERSE2[0],
    HIDAMARI_VERSE2[1],
    HIDAMARI_CHORUS[0],
    HIDAMARI_CHORUS[3],
];

pub const SONGS: [Song; 3] = [
    Song {
        id: "stardust",
        title: "星屑ランナウェイ",
        title_en: "Stardust Runaway",
        artist: "ミツバ",
        artist_en: "Mitsuba",
        bpm: 128.0,
        intro_beats: 8.0,
        beats_per_line: 8.0,
        outro_beats: 4.0,
        levels: [3, 6, 9],
        lines: STARDUST,
    },
    Song {
        id: "neon",
        title: "放課後ネオン",
        title_en: "After-School Neon",
        artist: "ソラノ",
        artist_en: "Sorano",
        bpm: 160.0,
        intro_beats: 8.0,
        beats_per_line: 8.0,
        outro_beats: 4.0,
        levels: [4, 7, 11],
        lines: NEON,
    },
    Song {
        id: "hidamari",
        title: "ひだまりの歌",
        title_en: "Song of the Sunny Spot",
        artist: "ハルカゼ",
        artist_en: "Harukaze",
        bpm: 96.0,
        intro_beats: 4.0,
        beats_per_line: 8.0,
        outro_beats: 4.0,
        levels: [2, 5, 8],
        lines: HIDAMARI,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn songs_last_a_minute_or_so() {
        for s in SONGS {
            let secs = s.length_ms() / 1000.0;
            assert!((60.0..=90.0).contains(&secs), "{}: {secs:.1} s", s.id);
            assert_eq!(s.line_at(0.0), None);
            assert_eq!(s.line_at(s.intro_ms()), Some(0));
            assert_eq!(s.line_at(s.intro_ms() + s.line_ms() * 1.5), Some(1));
            assert_eq!(s.line_at(s.length_ms()), None);
        }
    }
}
