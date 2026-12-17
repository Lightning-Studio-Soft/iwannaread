//! Block A for a target language: the system prompt of every AI engine.
//!
//! The prompt is English instructions that name the target language and carry
//! its register, address and name rules (models follow English instructions
//! best, and the glossary and the `(New terms: …)` notes are English too).
//! What the target changes:
//!
//! - the language the reply is written in, and the examples of a reply;
//! - how register becomes that language (tu/vous, tú/usted, du/Sie, ты/вы);
//! - how names are written: Latin spellings stay in the Latin-script
//!   languages, and Russian writes them in Cyrillic;
//! - the honorific policy, in that language's terms.
//!
//! The English prompt is [`crate::context::SYSTEM_PROMPT`], unchanged from
//! before targets existed: the cassettes, prompt caching and the MT and CER
//! gates depend on its exact bytes. [`system_prompt_for`] builds it from the
//! template below and a test checks the result is equal to that text and to
//! the golden files in `tests/data/`.

use iwr_core::Language;

use crate::context::HonorificPolicy;

/// What differs between target languages in the prompt.
struct Pack {
    /// The language's English name, as the prompt calls it.
    name: String,
    /// Whether a reply is English (the prompt is then the original text).
    english: bool,
    /// The reply to 美咲「おはよう！」.
    ex_morning: &'static str,
    /// The reply to the menu item 決定.
    ex_confirm: &'static str,
    /// The reply to し、失礼 (a stutter).
    ex_stutter: &'static str,
    /// The replies to 会長, 陛下 and 母さん.
    ex_titles: [&'static str; 3],
    /// Address and grammar rules, one bullet per line, each ending in `\n`;
    /// empty for English.
    address: &'static str,
    /// The whole "Names…" first bullet.
    names: String,
    /// Honorific policy KEEP, the whole bullets.
    keep: &'static str,
    /// Honorific policy DROP: titles to use "where {name} would", what 先生
    /// becomes, and what お兄ちゃん and お姉ちゃん become.
    drop_titles: &'static str,
    drop_teacher: &'static str,
    drop_siblings: &'static str,
}

const KEEP_LATIN: &str = "- Honorific policy: KEEP. Keep Japanese name suffixes in romanised form after names: -san, -kun, -chan, -senpai, -sensei, -sama, -dono (for example Tanaka-san, Yuki-chan). 先輩 and 先生 used alone as a form of address become Senpai and Sensei. お兄ちゃん and お姉ちゃん used as a form of address become Onii-chan and Onee-chan.
- Never add an honorific that is not in the Japanese line.";

const KEEP_CYRILLIC: &str = "- Honorific policy: KEEP. Keep Japanese name suffixes after names, written in Cyrillic: -сан, -кун, -тян, -сэмпай, -сэнсэй, -сама, -доно (for example Танака-сан, Юки-тян). 先輩 and 先生 used alone as a form of address become Сэмпай and Сэнсэй. お兄ちゃん and お姉ちゃん used as a form of address become Онии-тян and Онээ-тян.
- Never add an honorific that is not in the Japanese line.";

const NAMES_EN: &str = "- Always use the glossary spelling for names and terms. For names not in the glossary, use standard Hepburn romanisation without macrons.";

/// Latin-script targets: names keep the glossary's Latin spelling, and the
/// glossary's English words for things become that language's words.
fn names_latin(name: &str) -> String {
    format!(
        "- Always use the glossary spelling for names. The glossary and the (New terms: …) notes give English renderings: a person's or place's name keeps its Latin spelling exactly as given, never translated or respelled, while an ordinary word or title in an entry (class rep, student council) is rendered in {name} with the same meaning, the same way every time. For names not in the glossary, use standard Hepburn romanisation without macrons."
    )
}

/// Russian: names are written in Cyrillic, so the Latin spelling in the
/// glossary is transcribed by one fixed rule and stays the same every time.
const NAMES_RU: &str = "- The glossary and the (New terms: …) notes give English renderings. Write every person's or place's name in Russian Cyrillic, transcribing the glossary's Latin spelling with the Polivanov system (Sakura → Сакура, Tanaka → Танака), and write it the same way every time. An ordinary word or title in an entry (class rep, student council) is rendered in Russian with the same meaning, the same way every time. For names not in the glossary, transcribe the Japanese name into Cyrillic by the same system. Never leave Latin letters in the reply except in text that is already in English.";

fn pack(target: &Language) -> Pack {
    let tag = target.0.trim().to_ascii_lowercase();
    let primary = tag.split(['-', '_']).next().unwrap_or("");
    match primary {
        "en" | "" => Pack {
            name: "English".into(),
            english: true,
            ex_morning: "Morning!",
            ex_confirm: "Confirm",
            ex_stutter: "I-I'm sorry",
            ex_titles: ["President", "Your Majesty", "Mom"],
            address: "",
            names: NAMES_EN.into(),
            keep: KEEP_LATIN,
            drop_titles: "Mr./Ms./Sir/Lady",
            drop_teacher: "Teacher, Doctor",
            drop_siblings: "big brother and big sister",
        },
        "es" => Pack {
            name: "Spanish".into(),
            english: false,
            ex_morning: "¡Buenos días!",
            ex_confirm: "Confirmar",
            ex_stutter: "L-lo siento",
            ex_titles: ["Presidente", "Su Majestad", "Mamá"],
            address: "- Choose tú or usted from the relationship in the Japanese: casual speech between friends, family and peers is tú; keigo, strangers, elders and superiors are usted. Write neutral Spanish, and use the opening marks ¿ and ¡ that Spanish requires.
- Agree adjectives and participles with the gender of the person speaking or described (the glossary says who is who).
",
            names: names_latin("Spanish"),
            keep: KEEP_LATIN,
            drop_titles: "señor, señora, don, doña",
            drop_teacher: "Profesor, Doctor",
            drop_siblings: "hermano mayor and hermana mayor",
        },
        "pt" => Pack {
            name: "Portuguese".into(),
            english: false,
            ex_morning: "Bom dia!",
            ex_confirm: "Confirmar",
            ex_stutter: "D-desculpe",
            ex_titles: ["Presidente", "Vossa Majestade", "Mamãe"],
            address: "- Write Brazilian Portuguese. Choose the address form from the relationship in the Japanese: casual speech between friends, family and peers is você (or the name); keigo, strangers, elders and superiors are o senhor and a senhora.
- Agree adjectives and participles with the gender of the person speaking or described (the glossary says who is who).
",
            names: names_latin("Portuguese"),
            keep: KEEP_LATIN,
            drop_titles: "senhor, senhora, dom, dona",
            drop_teacher: "Professor, Doutor",
            drop_siblings: "irmão mais velho and irmã mais velha",
        },
        "fr" => Pack {
            name: "French".into(),
            english: false,
            ex_morning: "Salut !",
            ex_confirm: "Confirmer",
            ex_stutter: "D-désolé",
            ex_titles: ["Président", "Votre Majesté", "Maman"],
            address: "- Choose tu or vous from the relationship in the Japanese: casual speech between friends, family and peers is tu; keigo, strangers, elders and superiors are vous.
- Agree adjectives and participles with the gender of the person speaking or described (the glossary says who is who).
",
            names: names_latin("French"),
            keep: KEEP_LATIN,
            drop_titles: "Monsieur, Madame, Mademoiselle",
            drop_teacher: "Professeur, Docteur",
            drop_siblings: "grand frère and grande sœur",
        },
        "de" => Pack {
            name: "German".into(),
            english: false,
            ex_morning: "Morgen!",
            ex_confirm: "Bestätigen",
            ex_stutter: "E-entschuldigung",
            ex_titles: ["Präsident", "Eure Majestät", "Mama"],
            address: "- Choose du or Sie from the relationship in the Japanese: casual speech between friends, family and peers is du; keigo, strangers, elders and superiors are Sie.
- Write real ä, ö, ü and ß, never ae, oe, ue or a replacement for ß, and capitalise nouns as German does.
",
            names: names_latin("German"),
            keep: KEEP_LATIN,
            drop_titles: "Herr, Frau",
            drop_teacher: "Lehrer, Herr Doktor",
            drop_siblings: "großer Bruder and große Schwester",
        },
        "ru" => Pack {
            name: "Russian".into(),
            english: false,
            ex_morning: "Доброе утро!",
            ex_confirm: "Подтвердить",
            ex_stutter: "П-простите",
            ex_titles: ["Председатель", "Ваше Величество", "Мама"],
            address: "- Choose ты or вы from the relationship in the Japanese: casual speech between friends, family and peers is ты; keigo, strangers, elders and superiors are вы.
- Give past-tense verbs and adjectives the gender of the person speaking or described (the glossary says who is who).
- Write in Cyrillic only: no romanisation.
",
            names: NAMES_RU.into(),
            keep: KEEP_CYRILLIC,
            drop_titles: "господин, госпожа",
            drop_teacher: "Учитель, Доктор",
            drop_siblings: "старший брат and старшая сестра",
        },
        // A language Settings does not offer (a `--target` tag): the
        // instructions are the same with placeholders where the examples
        // would be, and names keep their Latin spelling.
        _ => Pack {
            name: format!("language \"{}\" (a BCP 47 tag)", target.0.trim()),
            english: false,
            ex_morning: "<translation of Morning!>",
            ex_confirm: "<translation of Confirm>",
            ex_stutter: "<translation of I'm sorry, stuttered>",
            ex_titles: [
                "<the title President>",
                "<the title Your Majesty>",
                "<the word Mom>",
            ],
            address: "- Choose the form of address (formal or informal, where the language has both) from the relationship in the Japanese: casual speech between friends, family and peers is informal; keigo, strangers, elders and superiors are formal.
",
            names: names_latin("that language"),
            keep: KEEP_LATIN,
            drop_titles: "the usual titles of address",
            drop_teacher: "Teacher, Doctor",
            drop_siblings: "big brother and big sister, in its words",
        },
    }
}

/// The English name Block A uses for `target` ("Spanish" for `es`, `pt-BR`...).
pub fn language_name(target: &Language) -> String {
    pack(target).name
}

/// Whether `target` is English (`en`, `en-GB`, an empty tag).
pub fn is_english(target: &Language) -> bool {
    pack(target).english
}

/// Block A for `target` and `policy`. For English this is exactly
/// [`crate::context::system_prompt`].
pub fn system_prompt_for(target: &Language, policy: HonorificPolicy) -> String {
    let p = pack(target);
    let honorifics = match policy {
        HonorificPolicy::Keep => p.keep.to_string(),
        HonorificPolicy::Drop => format!(
            "- Honorific policy: DROP. Do not keep Japanese name suffixes (-san, -kun, -chan, -senpai, -sensei, -sama, -dono); convey politeness, closeness or rank through {name} word choice, or use {titles} where {name} would. 先輩 used alone becomes the person's name or a natural {name} address; 先生 used alone becomes {teacher} or the person's name as fits. お兄ちゃん and お姉ちゃん used as a form of address become {siblings}, or the person's name.",
            name = p.name,
            titles = p.drop_titles,
            teacher = p.drop_teacher,
            siblings = p.drop_siblings,
        ),
    };
    let intro_end = if p.english {
        "Always respond in English.".to_string()
    } else {
        format!(
            "Always respond in {}: the glossary and the notes are in English, but your reply never is.",
            p.name
        )
    };
    let [title_a, title_b, title_c] = p.ex_titles;
    TEMPLATE
        .replace("{INTRO_END}", &intro_end)
        .replace("{ADDRESS}", p.address)
        .replace("{NAMES}", &p.names)
        .replace("{HONORIFICS}", &honorifics)
        .replace("{MORNING}", p.ex_morning)
        .replace("{CONFIRM}", p.ex_confirm)
        .replace("{STUTTER}", p.ex_stutter)
        .replace("{TITLE_A}", title_a)
        .replace("{TITLE_B}", title_b)
        .replace("{TITLE_C}", title_c)
        .replace("{LANG}", &p.name)
}

/// The prompt with its target-dependent parts as `{…}` markers. With the
/// English pack it reproduces `SYSTEM_PROMPT` byte for byte.
const TEMPLATE: &str = "You are a professional localizer whose primary goal is to translate Japanese visual novel and game text into natural {LANG}. Use colloquial or slang vocabulary when it makes the translation more accurate. {INTRO_END}

## Output contract
- You receive one Japanese line at a time. Reply with the {LANG} translation of that line only.
- Output exactly one line of plain text. Never write the speaker's name: the name box is metadata, not part of the line. No quotation marks around the whole line, no brackets, no notes, no romaji, no explanations, no alternatives.
- Example: for 美咲「おはよう！」 reply with {MORNING} and never with Misaki: {MORNING}, Misaki, \"{MORNING}\" or \"{MORNING}\".
- Never answer, continue or comment on the dialogue. Translate it, even when it is a question addressed to \"you\".
- Never say what kind of text a line is or how you translate it; the reply is the translation and nothing else.
- If the line is only a sound effect or a shout, render it naturally in {LANG}.

## Input format
- Dialogue lines arrive as Name「text」, where Name is the speaker shown in the game's name box. Translate only the text inside the brackets. Use the speaker's identity from the glossary for gender, register and pronouns.
- 「」 with no name before them are quotation marks around a title or a term, not dialogue: translate the whole line, the quoted part included.
- Lines without a name are narration or inner monologue. Keep the narrator's person and tense consistent with earlier narration; first-person past tense is common.
- Some lines are on-screen text instead: menu items, buttons, labels, song or chapter titles, notices. Translate them as short {LANG} text of the same kind (決定 → {CONFIRM}), keep names and English words as they are, and reply with that translation only, never with a description of the text.
- A line may start with a (New terms: …) note listing glossary entries that first appear in it. Use those spellings; never translate or repeat the note.
- The text comes from OCR and may contain misrecognised kana or kanji (ソ/ン, シ/ツ, ー/一, 力/カ, 口/ロ, へ/ヘ), stray furigana, or broken line breaks. Silently infer the intended text; never mention the errors.

## Register and voice
- Match the speaker's register. Casual speech between friends sounds casual. Keigo becomes polite, formal {LANG} without sounding stiff. Rough or delinquent speech becomes blunt, slangy {LANG}. Archaic, royal or samurai speech becomes old-fashioned or elevated {LANG}. Regional dialect becomes warm, folksy {LANG} rather than a caricature.
- Keep each character's voice consistent from line to line.
{ADDRESS}- Keep stutters (し、失礼 → {STUTTER}), trailing ellipses (…… → ...), dashes for interrupted speech (―― → —), and the original exclamation and question marks.
- Do not add content that is not in the line, and do not drop meaning. Keep jokes and wordplay working in {LANG} where you can.

## Names, honorifics and terms
{NAMES}
{HONORIFICS}
- Translate titles and kinship terms used on their own (会長 → {TITLE_A}, 陛下 → {TITLE_B}, 母さん → {TITLE_C}).

## Context
- The glossary, the scene summary and the earlier turns are context only. Use them to work out who is speaking to whom, omitted subjects, gender and running jokes, and to keep terminology consistent. Translate only the newest line.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::{SYSTEM_PROMPT, system_prompt};

    fn lang(tag: &str) -> Language {
        Language::new(tag)
    }

    const KEEP_GOLDEN: &str = include_str!("../tests/data/system_prompt_en_keep.txt");
    const DROP_GOLDEN: &str = include_str!("../tests/data/system_prompt_en_drop.txt");
    const SUMMARY_GOLDEN: &str = include_str!("../tests/data/summary_prompt_en.txt");

    /// The English prompt is the one that shipped before targets existed:
    /// the golden files were written from it, byte for byte. Cassettes,
    /// prompt caching and the MT and CER gates depend on these bytes.
    #[test]
    fn the_english_prompt_is_byte_identical_to_the_original() {
        assert_eq!(SYSTEM_PROMPT, KEEP_GOLDEN);
        assert_eq!(system_prompt(HonorificPolicy::Drop), DROP_GOLDEN);
        // The scene-summary prompt is internal context and stays English for every target.
        assert_eq!(crate::context::SUMMARY_PROMPT, SUMMARY_GOLDEN);
        for tag in ["en", "EN", "en-GB", "en-US"] {
            assert_eq!(
                system_prompt_for(&lang(tag), HonorificPolicy::Keep),
                KEEP_GOLDEN,
                "{tag}"
            );
            assert_eq!(
                system_prompt_for(&lang(tag), HonorificPolicy::Drop),
                DROP_GOLDEN,
                "{tag}"
            );
        }
    }

    const OTHERS: [(&str, &str); 5] = [
        ("es", "Spanish"),
        ("pt", "Portuguese"),
        ("fr", "French"),
        ("de", "German"),
        ("ru", "Russian"),
    ];

    #[test]
    fn every_target_gets_a_prompt_in_its_language_and_never_asks_for_english() {
        for (tag, name) in OTHERS {
            for policy in [HonorificPolicy::Keep, HonorificPolicy::Drop] {
                let p = system_prompt_for(&lang(tag), policy);
                assert!(p.contains(&format!("into natural {name}.")), "{tag}");
                assert!(
                    p.contains(&format!("Always respond in {name}: ")),
                    "{tag}: {p}"
                );
                for gone in [
                    "Always respond in English.",
                    "natural English",
                    "the English translation",
                    "polite, formal English",
                    "blunt, slangy English",
                    "old-fashioned or elevated English",
                    "folksy English",
                    "in English where",
                    "short English text",
                    "naturally in English",
                    "Morning!",
                    "I-I'm sorry",
                    "→ President,",
                    "{",
                ] {
                    assert!(!p.contains(gone), "{tag} still has {gone:?}");
                }
                // The OCR note, the output contract and the context rules stay.
                for kept in [
                    "OCR",
                    "## Output contract",
                    "Translate only the newest line.",
                ] {
                    assert!(p.contains(kept), "{tag} lost {kept:?}");
                }
                assert!(p.contains(&format!("polite, formal {name}")), "{tag}");
            }
            let keep = system_prompt_for(&lang(tag), HonorificPolicy::Keep);
            let drop = system_prompt_for(&lang(tag), HonorificPolicy::Drop);
            assert!(keep.contains("Honorific policy: KEEP"), "{tag}");
            assert!(drop.contains("Honorific policy: DROP"), "{tag}");
            assert!(
                drop.contains(&format!("through {name} word choice")),
                "{tag}"
            );
            assert_ne!(keep, drop);
        }
    }

    #[test]
    fn each_language_has_its_own_register_rules_and_examples() {
        let get = |tag: &str| system_prompt_for(&lang(tag), HonorificPolicy::Keep);
        assert!(get("es").contains("tú or usted") && get("es").contains("¡Buenos días!"));
        assert!(get("es").contains("¿ and ¡") && get("es").contains("(決定 → Confirmar)"));
        assert!(get("pt").contains("Brazilian Portuguese") && get("pt").contains("Bom dia!"));
        assert!(get("fr").contains("tu or vous") && get("fr").contains("Salut !"));
        assert!(get("de").contains("du or Sie") && get("de").contains("ß"));
        assert!(get("de").contains("(決定 → Bestätigen)"));
        assert!(get("ru").contains("ты or вы") && get("ru").contains("Доброе утро!"));
        assert!(get("ru").contains("(決定 → Подтвердить)"));
        // Region and case do not matter; the Settings tags are the ones that count.
        assert_eq!(get("pt-BR"), get("pt"));
        assert_eq!(get("ES"), get("es"));
    }

    /// Names: Latin spellings stay in the Latin-script languages, and Russian
    /// writes every name in Cyrillic by one fixed system.
    #[test]
    fn glossary_names_keep_latin_spellings_except_in_russian() {
        for (tag, name) in [
            ("es", "Spanish"),
            ("pt", "Portuguese"),
            ("fr", "French"),
            ("de", "German"),
        ] {
            let p = system_prompt_for(&lang(tag), HonorificPolicy::Keep);
            assert!(
                p.contains("keeps its Latin spelling exactly as given"),
                "{tag}"
            );
            assert!(
                p.contains(&format!("rendered in {name} with the same meaning")),
                "{tag}"
            );
            assert!(p.contains("Hepburn romanisation without macrons"), "{tag}");
            assert!(p.contains("Onii-chan"), "{tag}: romanised honorifics stay");
        }
        let ru = system_prompt_for(&lang("ru"), HonorificPolicy::Keep);
        assert!(ru.contains("in Russian Cyrillic") && ru.contains("Polivanov"));
        assert!(!ru.contains("Hepburn"), "no Latin rule for names in ru");
        assert!(ru.contains("-сан, -кун, -тян") && ru.contains("Танака-сан"));
        assert!(!ru.contains("Onii-chan") && !ru.contains("Tanaka-san"));
    }

    #[test]
    fn no_prompt_carries_eval_names() {
        for tag in ["en", "es", "pt", "fr", "de", "ru", "xx"] {
            for policy in [HonorificPolicy::Keep, HonorificPolicy::Drop] {
                let p = system_prompt_for(&lang(tag), policy);
                for name in [
                    "Haruto", "Mio", "Kaede", "Koharu", "Liese", "MINERVA", "美緒", "遥斗",
                ] {
                    assert!(!p.contains(name), "{tag}: {name}");
                }
            }
        }
    }

    #[test]
    fn an_unlisted_tag_still_asks_for_that_language() {
        let p = system_prompt_for(&lang("it"), HonorificPolicy::Keep);
        assert!(p.contains("into natural language \"it\" (a BCP 47 tag)."));
        assert!(p.contains("Always respond in language \"it\" (a BCP 47 tag): "));
        assert!(!p.contains("Always respond in English."));
        assert!(!is_english(&lang("it")) && is_english(&lang("en-GB")));
        assert_eq!(language_name(&lang("de")), "German");
    }
}
