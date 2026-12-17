use serde::{Deserialize, Serialize};

use crate::geometry::Rect;

/// A BCP 47 language tag such as `ja`, `en` or `zh-Hans`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Language(pub String);

impl Language {
    pub fn new(tag: impl Into<String>) -> Self {
        Self(tag.into())
    }
}

/// One unit of source text to translate, usually a dialogue box or a line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub text: String,
    pub speaker: Option<String>,
    /// Where the text was read from, in capture-target logical coordinates.
    pub source_rect: Option<Rect>,
    pub language: Option<Language>,
    /// The other text shown with this one (the rest of an area's blocks), so
    /// a short label can be read in its place: 中断 under プレイを中断しますか？
    /// is the Quit button. Context only; empty for a lone line.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub screen: Vec<String>,
}

impl Segment {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            speaker: None,
            source_rect: None,
            language: None,
            screen: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_round_trips_through_json() {
        let mut seg = Segment::new("今日はいい天気ですね。");
        seg.speaker = Some("Aoi".into());
        seg.source_rect = Some(Rect::new(40.0, 600.0, 1200.0, 160.0));
        seg.language = Some(Language::new("ja"));
        let json = serde_json::to_string(&seg).unwrap();
        assert!(!json.contains("screen"), "an empty screen is left out");
        let back: Segment = serde_json::from_str(&json).unwrap();
        assert_eq!(seg, back);
        seg.screen = vec!["再開".into(), "中断".into()];
        let back: Segment = serde_json::from_str(&serde_json::to_string(&seg).unwrap()).unwrap();
        assert_eq!(seg, back);
    }
}
