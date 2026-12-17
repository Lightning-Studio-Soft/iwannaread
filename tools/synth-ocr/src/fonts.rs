//! Font registry. Every font is OFL-1.1 or Apache-2.0 and is fetched by
//! `scripts/fetch-fonts.sh` into `.cache/fonts/`.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use rustybuzz::ttf_parser;
use sha2::{Digest, Sha256};

const NOTO_SANS: &str = "nix-noto-cjk-sans/share/fonts/opentype/noto-cjk/NotoSansCJK-VF.otf.ttc";
const NOTO_SERIF: &str = "nix-noto-cjk-serif/share/fonts/opentype/noto-cjk/NotoSerifCJK-VF.otf.ttc";
const NOTO_SRC: &str = "nixpkgs noto-fonts-cjk-sans/serif (github.com/notofonts/noto-cjk)";
const GF_SRC: &str = "github.com/google/fonts@2eb0b48d5f760f62e286216f0859a8c540dbc1bd";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    JaText,
    JaVertical,
    JaPixel,
    EnText,
    KoText,
}

#[derive(Clone, Copy, Debug)]
pub struct FontSpec {
    pub id: &'static str,
    /// Path relative to the fonts directory.
    pub file: &'static str,
    /// Family name to select inside a collection; empty for single-face files.
    pub family: &'static str,
    /// Value for the `wght` axis of variable fonts.
    pub wght: Option<f32>,
    pub license: &'static str,
    pub source: &'static str,
    pub roles: &'static [Role],
}

use Role::*;

pub const FONTS: &[FontSpec] = &[
    FontSpec {
        id: "noto-sans-cjk-jp-400",
        file: NOTO_SANS,
        family: "Noto Sans CJK JP",
        wght: Some(400.0),
        license: "OFL-1.1",
        source: NOTO_SRC,
        roles: &[JaText, EnText, JaVertical],
    },
    FontSpec {
        id: "noto-sans-cjk-jp-500",
        file: NOTO_SANS,
        family: "Noto Sans CJK JP",
        wght: Some(500.0),
        license: "OFL-1.1",
        source: NOTO_SRC,
        roles: &[JaText, JaVertical],
    },
    FontSpec {
        id: "noto-sans-cjk-jp-700",
        file: NOTO_SANS,
        family: "Noto Sans CJK JP",
        wght: Some(700.0),
        license: "OFL-1.1",
        source: NOTO_SRC,
        roles: &[JaText, EnText],
    },
    FontSpec {
        id: "noto-serif-cjk-jp-500",
        file: NOTO_SERIF,
        family: "Noto Serif CJK JP",
        wght: Some(500.0),
        license: "OFL-1.1",
        source: NOTO_SRC,
        roles: &[JaText, EnText, JaVertical],
    },
    FontSpec {
        id: "noto-serif-cjk-jp-700",
        file: NOTO_SERIF,
        family: "Noto Serif CJK JP",
        wght: Some(700.0),
        license: "OFL-1.1",
        source: NOTO_SRC,
        roles: &[JaText, JaVertical],
    },
    FontSpec {
        id: "mplus-rounded-1c-400",
        file: "google/ofl/mplusrounded1c/MPLUSRounded1c-Regular.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[JaText, EnText],
    },
    FontSpec {
        id: "mplus-rounded-1c-700",
        file: "google/ofl/mplusrounded1c/MPLUSRounded1c-Bold.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[JaText],
    },
    FontSpec {
        id: "kosugi-maru-400",
        file: "google/apache/kosugimaru/KosugiMaru-Regular.ttf",
        family: "",
        wght: None,
        license: "Apache-2.0",
        source: GF_SRC,
        roles: &[JaText],
    },
    FontSpec {
        id: "zen-maru-gothic-500",
        file: "google/ofl/zenmarugothic/ZenMaruGothic-Medium.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[JaText],
    },
    FontSpec {
        id: "zen-maru-gothic-700",
        file: "google/ofl/zenmarugothic/ZenMaruGothic-Bold.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[JaText],
    },
    FontSpec {
        id: "klee-one-600",
        file: "google/ofl/kleeone/KleeOne-SemiBold.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[JaText],
    },
    FontSpec {
        id: "dotgothic16-400",
        file: "google/ofl/dotgothic16/DotGothic16-Regular.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[JaPixel],
    },
    FontSpec {
        id: "lato-400",
        file: "google/ofl/lato/Lato-Regular.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[EnText],
    },
    FontSpec {
        id: "lato-700",
        file: "google/ofl/lato/Lato-Bold.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[EnText],
    },
    FontSpec {
        id: "noto-sans-cjk-kr-400",
        file: NOTO_SANS,
        family: "Noto Sans CJK KR",
        wght: Some(400.0),
        license: "OFL-1.1",
        source: NOTO_SRC,
        roles: &[KoText],
    },
    FontSpec {
        id: "noto-sans-cjk-kr-700",
        file: NOTO_SANS,
        family: "Noto Sans CJK KR",
        wght: Some(700.0),
        license: "OFL-1.1",
        source: NOTO_SRC,
        roles: &[KoText],
    },
    FontSpec {
        id: "noto-serif-cjk-kr-500",
        file: NOTO_SERIF,
        family: "Noto Serif CJK KR",
        wght: Some(500.0),
        license: "OFL-1.1",
        source: NOTO_SRC,
        roles: &[KoText],
    },
    FontSpec {
        id: "nanum-gothic-400",
        file: "google/ofl/nanumgothic/NanumGothic-Regular.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[KoText],
    },
    FontSpec {
        id: "nanum-gothic-700",
        file: "google/ofl/nanumgothic/NanumGothic-Bold.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[KoText],
    },
    FontSpec {
        id: "nanum-myeongjo-400",
        file: "google/ofl/nanummyeongjo/NanumMyeongjo-Regular.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[KoText],
    },
    FontSpec {
        id: "do-hyeon-400",
        file: "google/ofl/dohyeon/DoHyeon-Regular.ttf",
        family: "",
        wght: None,
        license: "OFL-1.1",
        source: GF_SRC,
        roles: &[KoText],
    },
];

pub struct LoadedFont {
    pub spec: FontSpec,
    pub data: Arc<Vec<u8>>,
    pub index: u32,
    pub sha256: String,
}

impl LoadedFont {
    pub fn face(&self) -> Result<rustybuzz::Face<'_>> {
        let mut face = rustybuzz::Face::from_slice(&self.data, self.index)
            .ok_or_else(|| anyhow!("cannot parse {}", self.spec.id))?;
        if let Some(w) = self.spec.wght {
            face.set_variations(&[rustybuzz::Variation {
                tag: ttf_parser::Tag::from_bytes(b"wght"),
                value: w,
            }]);
        }
        Ok(face)
    }

    pub fn covers(&self, text: &str) -> bool {
        let Ok(face) = self.face() else { return false };
        text.chars()
            .filter(|c| !c.is_whitespace())
            .all(|c| face.glyph_index(c).is_some())
    }
}

pub struct FontSet {
    pub fonts: Vec<LoadedFont>,
}

fn family_names(face: &ttf_parser::Face) -> Vec<String> {
    face.names()
        .into_iter()
        .filter(|n| {
            n.name_id == ttf_parser::name_id::FAMILY
                || n.name_id == ttf_parser::name_id::TYPOGRAPHIC_FAMILY
        })
        .filter_map(|n| n.to_string())
        .collect()
}

impl FontSet {
    pub fn load(dir: &Path) -> Result<Self> {
        let mut cache: Vec<(String, Arc<Vec<u8>>, String)> = Vec::new();
        let mut fonts = Vec::new();
        for spec in FONTS {
            let (data, sha) = if let Some((_, d, s)) = cache.iter().find(|(f, _, _)| f == spec.file)
            {
                (d.clone(), s.clone())
            } else {
                let path = dir.join(spec.file);
                let bytes = std::fs::read(&path)
                    .with_context(|| format!("reading font {}", path.display()))?;
                let sha: String = Sha256::digest(&bytes)
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect();
                let d = Arc::new(bytes);
                cache.push((spec.file.to_string(), d.clone(), sha.clone()));
                (d, sha)
            };
            let count = ttf_parser::fonts_in_collection(&data).unwrap_or(1);
            let mut index = None;
            for i in 0..count {
                let face = ttf_parser::Face::parse(&data, i)
                    .with_context(|| format!("parsing {} face {i}", spec.file))?;
                if spec.family.is_empty() || family_names(&face).iter().any(|n| n == spec.family) {
                    index = Some(i);
                    break;
                }
            }
            let Some(index) = index else {
                bail!("family {} not found in {}", spec.family, spec.file)
            };
            fonts.push(LoadedFont {
                spec: *spec,
                data,
                index,
                sha256: sha,
            });
        }
        Ok(FontSet { fonts })
    }

    pub fn with_role(&self, role: Role) -> Vec<&LoadedFont> {
        self.fonts
            .iter()
            .filter(|f| f.spec.roles.contains(&role))
            .collect()
    }

    pub fn by_id(&self, id: &str) -> Option<&LoadedFont> {
        self.fonts.iter().find(|f| f.spec.id == id)
    }
}

/// Print every face in every font file, for checking the registry.
pub fn describe(dir: &Path) -> Result<()> {
    let set = FontSet::load(dir)?;
    for f in &set.fonts {
        let face = f.face()?;
        let has_vert = face.tables().vmtx.is_some();
        println!(
            "{:<24} {:<10} idx={} upem={} vmtx={} families={:?} sha256={}",
            f.spec.id,
            f.spec.license,
            f.index,
            face.units_per_em(),
            has_vert,
            family_names(&face),
            &f.sha256[..16]
        );
    }
    Ok(())
}
