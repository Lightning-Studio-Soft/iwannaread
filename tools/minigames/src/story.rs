//! The visual novel's script: 「灯台守の手紙」 ("The Lighthouse Keeper's
//! Letter"), an original short story written for these tests. Each line has
//! its reference English translation. Readings use the [`crate::ruby`] markup.

/// A character: name as shown on the name plate, and in English.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Speaker {
    pub ja: &'static str,
    pub en: &'static str,
}

pub const MINATO: Speaker = Speaker {
    ja: "湊",
    en: "Minato",
};
pub const AKARI: Speaker = Speaker {
    ja: "灯",
    en: "Akari",
};
pub const GENZO: Speaker = Speaker {
    ja: "源三",
    en: "Genzo",
};

/// Which background a line is shown over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bg {
    Dusk,
    Night,
    Lamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Node {
    /// A chapter title card: large decorative type.
    Title {
        ja: &'static str,
        en: &'static str,
        sub_ja: &'static str,
        sub_en: &'static str,
    },
    /// A line in the dialogue box (no speaker = narration).
    Say {
        speaker: Option<Speaker>,
        ja: &'static str,
        en: &'static str,
        bg: Bg,
    },
    /// A choice menu: (text, English, label to jump to).
    Choice(&'static [(&'static str, &'static str, &'static str)]),
    Label(&'static str),
    Goto(&'static str),
    /// The end card.
    End {
        ja: &'static str,
        en: &'static str,
    },
}

const fn say(speaker: Speaker, ja: &'static str, en: &'static str, bg: Bg) -> Node {
    Node::Say {
        speaker: Some(speaker),
        ja,
        en,
        bg,
    }
}

const fn narrate(ja: &'static str, en: &'static str, bg: Bg) -> Node {
    Node::Say {
        speaker: None,
        ja,
        en,
        bg,
    }
}

use Bg::{Dusk, Lamp, Night};

pub const STORY: &[Node] = &[
    Node::Title {
        ja: "第一章",
        en: "Chapter One",
        sub_ja: "灯台守の手紙",
        sub_en: "The Lighthouse Keeper's Letter",
    },
    narrate(
        "夕暮れの港町に、汽笛が長く響いた。",
        "A ship's horn echoed long over the harbor town at dusk.",
        Dusk,
    ),
    say(
        AKARI,
        "「湊くん、遅いよ！ もう日が沈んじゃう」",
        "\"Minato, you're late! The sun's about to set.\"",
        Dusk,
    ),
    say(
        MINATO,
        "「ごめん。坂の上で、変な猫に道をふさがれてさ」",
        "\"Sorry. A weird cat blocked my way at the top of the hill.\"",
        Dusk,
    ),
    say(
        AKARI,
        "「また猫のせいにする。……それで、例の手紙は？」",
        "\"Blaming the cat again. ...So, where's the letter?\"",
        Dusk,
    ),
    narrate(
        "僕はポケットから、色あせた{封筒|ふうとう}を取り出した。",
        "I took a faded envelope out of my pocket.",
        Dusk,
    ),
    narrate(
        "宛名には「{灯台守|とうだいもり}様」とだけ書いてある。",
        "The address said only: \"To the Lighthouse Keeper.\"",
        Dusk,
    ),
    say(
        AKARI,
        "「おじいちゃんの{机|つくえ}から出てきたんでしょ？」",
        "\"It turned up in your grandpa's desk, right?\"",
        Dusk,
    ),
    say(
        MINATO,
        "「うん。消印は三十年前。でも、まだ封が開いてない」",
        "\"Yeah. The postmark is thirty years old. But it was never opened.\"",
        Dusk,
    ),
    say(AKARI, "「……どうする？」", "\"...What do we do?\"", Dusk),
    Node::Choice(&[
        ("手紙を開ける", "Open the letter", "open"),
        ("灯台へ届ける", "Take it to the lighthouse", "deliver"),
        ("明日まで待つ", "Wait until tomorrow", "wait"),
    ]),
    Node::Label("open"),
    narrate(
        "僕はそっと封を切った。中には一枚の{便箋|びんせん}。",
        "I gently broke the seal. Inside was a single sheet of letter paper.",
        Dusk,
    ),
    say(
        MINATO,
        "「『光が三度またたいたら、迎えに行く』……だって」",
        "\"'When the light blinks three times, I'll come for you'... it says.\"",
        Dusk,
    ),
    say(
        AKARI,
        "「それ、ラブレターじゃない！？ 開けちゃだめなやつだよ！」",
        "\"Isn't that a love letter!? That's the kind you're not supposed to open!\"",
        Dusk,
    ),
    say(
        MINATO,
        "「……もう遅いよ。やっぱり、灯台に行ってみよう」",
        "\"...Too late now. Let's go to the lighthouse after all.\"",
        Dusk,
    ),
    Node::Goto("cape"),
    Node::Label("deliver"),
    say(
        MINATO,
        "「届けよう。宛名の人が、まだいるかもしれない」",
        "\"Let's deliver it. The person it's addressed to might still be there.\"",
        Dusk,
    ),
    say(
        AKARI,
        "「三十年だよ？ ……でも、そういうところ、嫌いじゃない」",
        "\"It's been thirty years? ...But I don't dislike that side of you.\"",
        Dusk,
    ),
    Node::Goto("cape"),
    Node::Label("wait"),
    say(
        MINATO,
        "「今日はもう暗い。明日、明るいうちに行こう」",
        "\"It's already getting dark. Let's go tomorrow while it's light.\"",
        Dusk,
    ),
    say(
        AKARI,
        "「だめ。手紙が『今夜』って顔してるもん」",
        "\"No way. That letter has a 'tonight' look on its face.\"",
        Dusk,
    ),
    say(
        MINATO,
        "「手紙に顔はないと思う……」",
        "\"I don't think letters have faces...\"",
        Dusk,
    ),
    Node::Label("cape"),
    narrate(
        "岬の{灯台|とうだい}まで、海沿いの細い道を歩いた。",
        "We walked the narrow seaside path to the lighthouse on the cape.",
        Night,
    ),
    narrate(
        "灯台はもう何年も、光を灯していないはずだった。",
        "The lighthouse was supposed to have been dark for years.",
        Night,
    ),
    say(
        AKARI,
        "「ねえ、見て。てっぺんが光ってる」",
        "\"Hey, look. The top is lit.\"",
        Night,
    ),
    say(
        MINATO,
        "「誰か、いるのか？」",
        "\"Is someone there?\"",
        Night,
    ),
    say(
        GENZO,
        "「……こんな夜更けに、客とは珍しい」",
        "\"...Visitors this late at night. How rare.\"",
        Night,
    ),
    narrate(
        "扉の向こうから、白いひげの老人が{現|あらわ}れた。",
        "An old man with a white beard appeared from behind the door.",
        Lamp,
    ),
    say(
        GENZO,
        "「わしは源三。この灯台の、最後の灯台守じゃ」",
        "\"I am Genzo. The last keeper of this lighthouse.\"",
        Lamp,
    ),
    say(
        MINATO,
        "「この手紙、あなた宛てだと思うんです」",
        "\"I think this letter is addressed to you.\"",
        Lamp,
    ),
    say(
        GENZO,
        "「この字は……そうか、あいつは約束を忘れておらんかったか」",
        "\"This handwriting... I see. So she never forgot our promise.\"",
        Lamp,
    ),
    say(AKARI, "「約束って、何ですか？」", "\"What promise?\"", Lamp),
    say(
        GENZO,
        "「光を三度またたかせたら、迎えに来る。そういう約束じゃ」",
        "\"If I blinked the light three times, she would come for me. That was the promise.\"",
        Lamp,
    ),
    say(
        GENZO,
        "「だがわしは、怖くて一度も光を送れんかった」",
        "\"But I was too afraid to ever send the light. Not once.\"",
        Lamp,
    ),
    narrate(
        "老人は古いスイッチに手をかけ、僕たちを見た。",
        "The old man put his hand on an old switch and looked at us.",
        Lamp,
    ),
    say(
        GENZO,
        "「若いの。最後の三度、手伝ってくれるか」",
        "\"You two. Will you help me with the last three?\"",
        Lamp,
    ),
    narrate(
        "一度、二度、三度。光が夜の海をなでていった。",
        "Once, twice, three times. The light swept across the night sea.",
        Night,
    ),
    say(
        AKARI,
        "「……届くといいね」",
        "\"...I hope it reaches her.\"",
        Night,
    ),
    say(
        MINATO,
        "「うん。今度は、きっと」",
        "\"Yeah. This time, for sure.\"",
        Night,
    ),
    Node::End {
        ja: "第一章　完",
        en: "End of Chapter One",
    },
];

/// Index of `label` in [`STORY`].
pub fn label(name: &str) -> Option<usize> {
    STORY
        .iter()
        .position(|n| matches!(n, Node::Label(l) if *l == name))
}

/// The UI labels: (id, text, English). English labels are kept as English on
/// purpose (games mix them in); iwannaread should leave them alone.
pub const QUICK_MENU: &[(&str, &str, &str)] = &[
    ("quick-auto", "Auto", "Auto"),
    ("quick-skip", "Skip", "Skip"),
    ("quick-log", "Log", "Log"),
    ("quick-save", "Save", "Save"),
    ("quick-load", "Load", "Load"),
    ("quick-menu", "Menu", "Menu"),
];

pub const MENU_TITLE: (&str, &str) = ("システムメニュー", "System Menu");

/// The pause menu: (id, text, English).
pub const MENU: &[(&str, &str, &str)] = &[
    ("menu-resume", "ゲームに戻る", "Return to Game"),
    ("menu-backlog", "バックログ", "Backlog"),
    ("menu-save", "セーブ", "Save"),
    ("menu-load", "ロード", "Load"),
    ("menu-restart", "はじめから", "Start Over"),
    ("menu-quit", "ゲーム終了", "Quit Game"),
];

pub const BACKLOG_TITLE: (&str, &str) = ("バックログ", "Backlog");
pub const BACKLOG_HINT: (&str, &str) = (
    "Esc・右クリックで戻る　↑↓でスクロール",
    "Esc / right-click to return, ↑↓ to scroll",
);
pub const TOAST_SAVED: (&str, &str) = ("セーブしました", "Saved.");
pub const TOAST_LOADED: (&str, &str) = ("ロードしました", "Loaded.");
pub const TOAST_NO_SAVE: (&str, &str) = ("セーブデータがありません", "There is no save data.");
pub const AUTO_ON: (&str, &str) = ("オート中", "Auto mode on");
pub const CHOICE_HINT: (&str, &str) = ("選んでください", "Make a choice");
