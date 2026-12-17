//! synth-ocr: renders labelled text crops that resemble visual-novel and game
//! dialogue boxes, modelled on manga-ocr's synthetic data generator.

mod bank;
mod fonts;
mod layout;
mod render;
mod rng;
mod sample;
mod sheet;

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use serde::Serialize;
use sha2::{Digest, Sha256};

use fonts::FontSet;
use sample::{Bucket, Label};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Directory holding the fonts fetched by scripts/fetch-fonts.sh.
    #[arg(long, global = true, default_value = ".cache/fonts")]
    fonts: PathBuf,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Generate a labelled set: PNGs per bucket plus labels.jsonl and manifest.json.
    Generate {
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 40)]
        per_bucket: u32,
        /// Master seed; per-sample seeds are derived from it and stored in the labels.
        #[arg(long, default_value_t = 20261008)]
        seed: u64,
        /// Limit to these buckets (default: all).
        #[arg(long, value_enum)]
        bucket: Vec<Bucket>,
    },
    /// Render one sample from its bucket and per-sample seed.
    Render {
        #[arg(long, value_enum)]
        bucket: Bucket,
        #[arg(long)]
        seed: u64,
        #[arg(long)]
        out: PathBuf,
    },
    /// Re-render every sample in a set from its stored seed and compare PNG hashes.
    Verify {
        #[arg(long)]
        dir: PathBuf,
    },
    /// Contact sheet of samples with label boxes and ground truth drawn on.
    Sheet {
        #[arg(long)]
        dir: PathBuf,
        /// Sample ids to include.
        #[arg(long, num_args = 1..)]
        ids: Vec<String>,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 720)]
        width: u32,
    },
    /// List the fonts and the face chosen in each file.
    Fonts,
}

#[derive(Serialize)]
struct Manifest {
    generator: String,
    master_seed: u64,
    per_bucket: u32,
    count: usize,
    buckets: Vec<String>,
    fonts: Vec<serde_json::Value>,
    labels_sha256: String,
}

fn png_bytes(img: &image::RgbImage) -> Result<Vec<u8>> {
    let mut buf = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)?;
    Ok(buf)
}

fn sha256_hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn generate(
    fonts: &FontSet,
    out: &Path,
    per_bucket: u32,
    master: u64,
    buckets: &[Bucket],
) -> Result<()> {
    std::fs::create_dir_all(out)?;
    let buckets: Vec<Bucket> = if buckets.is_empty() {
        Bucket::ALL.to_vec()
    } else {
        buckets.to_vec()
    };
    let mut labels_out = Vec::new();
    let mut count = 0;
    for b in &buckets {
        let dir = out.join(b.name());
        std::fs::create_dir_all(&dir)?;
        for i in 0..per_bucket {
            let seed = rng::sample_seed(master, b.name(), i);
            let (img, mut label) = sample::render(fonts, *b, seed)
                .with_context(|| format!("{} #{i} seed {seed}", b.name()))?;
            let bytes = png_bytes(&img)?;
            label.id = format!("{}-{:04}", b.name(), i);
            label.file = format!("{}/{}.png", b.name(), label.id);
            label.png_sha256 = sha256_hex(&bytes);
            std::fs::write(out.join(&label.file), &bytes)?;
            labels_out.push(serde_json::to_string(&label)?);
            count += 1;
        }
        eprintln!("{}: {per_bucket} samples", b.name());
    }
    let labels = labels_out.join("\n") + "\n";
    std::fs::write(out.join("labels.jsonl"), &labels)?;
    let manifest = Manifest {
        generator: sample::GENERATOR.into(),
        master_seed: master,
        per_bucket,
        count,
        buckets: buckets.iter().map(|b| b.name().to_string()).collect(),
        fonts: fonts
            .fonts
            .iter()
            .map(|f| {
                serde_json::json!({
                    "id": f.spec.id, "file": f.spec.file, "face_index": f.index, "wght": f.spec.wght,
                    "license": f.spec.license, "source": f.spec.source, "sha256": f.sha256,
                })
            })
            .collect(),
        labels_sha256: sha256_hex(labels.as_bytes()),
    };
    std::fs::write(
        out.join("manifest.json"),
        serde_json::to_string_pretty(&manifest)? + "\n",
    )?;
    eprintln!("wrote {count} samples to {}", out.display());
    Ok(())
}

pub fn read_labels(dir: &Path) -> Result<Vec<Label>> {
    let f = std::fs::File::open(dir.join("labels.jsonl"))
        .with_context(|| format!("opening {}/labels.jsonl", dir.display()))?;
    let mut out = Vec::new();
    for line in std::io::BufReader::new(f).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        out.push(serde_json::from_str(&line)?);
    }
    Ok(out)
}

fn verify(fonts: &FontSet, dir: &Path) -> Result<()> {
    let labels = read_labels(dir)?;
    let mut bad = 0;
    for l in &labels {
        let b =
            Bucket::from_name(&l.bucket).with_context(|| format!("unknown bucket {}", l.bucket))?;
        let (img, _) = sample::render(fonts, b, l.seed)?;
        let h = sha256_hex(&png_bytes(&img)?);
        let on_disk = sha256_hex(&std::fs::read(dir.join(&l.file))?);
        if h != l.png_sha256 || on_disk != l.png_sha256 {
            eprintln!(
                "MISMATCH {}: regenerated {h}, label {}, file {on_disk}",
                l.id, l.png_sha256
            );
            bad += 1;
        }
    }
    println!("verified {} samples, {bad} mismatches", labels.len());
    if bad > 0 {
        bail!("{bad} samples did not reproduce");
    }
    Ok(())
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Fonts => fonts::describe(&cli.fonts),
        Cmd::Generate {
            out,
            per_bucket,
            seed,
            bucket,
        } => {
            let fonts = FontSet::load(&cli.fonts)?;
            generate(&fonts, &out, per_bucket, seed, &bucket)
        }
        Cmd::Render { bucket, seed, out } => {
            let fonts = FontSet::load(&cli.fonts)?;
            let (img, mut label) = sample::render(&fonts, bucket, seed)?;
            let bytes = png_bytes(&img)?;
            label.png_sha256 = sha256_hex(&bytes);
            label.file = out.display().to_string();
            std::fs::write(&out, &bytes)?;
            let mut so = std::io::stdout().lock();
            writeln!(so, "{}", serde_json::to_string_pretty(&label)?)?;
            Ok(())
        }
        Cmd::Verify { dir } => {
            let fonts = FontSet::load(&cli.fonts)?;
            verify(&fonts, &dir)
        }
        Cmd::Sheet {
            dir,
            ids,
            out,
            width,
        } => {
            let fonts = FontSet::load(&cli.fonts)?;
            let labels = read_labels(&dir)?;
            sheet::contact_sheet(&fonts, &dir, &labels, &ids, &out, width)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fonts() -> Option<FontSet> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache/fonts");
        FontSet::load(&dir).ok()
    }

    /// The same (bucket, seed) must give byte-identical PNGs and labels.
    #[test]
    fn rendering_is_deterministic() {
        let Some(f) = fonts() else {
            eprintln!("fonts not fetched; skipping");
            return;
        };
        for b in Bucket::ALL {
            for seed in [1u64, 99, 123456789] {
                let (a, la) = sample::render(&f, b, seed).unwrap();
                let (c, lc) = sample::render(&f, b, seed).unwrap();
                assert_eq!(
                    png_bytes(&a).unwrap(),
                    png_bytes(&c).unwrap(),
                    "{} seed {seed}",
                    b.name()
                );
                assert_eq!(
                    serde_json::to_string(&la).unwrap(),
                    serde_json::to_string(&lc).unwrap()
                );
                assert!(!la.text.is_empty(), "{} seed {seed} has no text", b.name());
                let n = la.lines.len();
                assert!((1..=4).contains(&n), "{} seed {seed}: {n} lines", b.name());
                for l in &la.lines {
                    let [x0, y0, x1, y1] = l.bbox;
                    assert!(
                        x0 >= -1.0
                            && y0 >= -1.0
                            && x1 <= a.width() as f32 + 1.0
                            && y1 <= a.height() as f32 + 1.0,
                        "{} seed {seed}: box {:?} outside {}x{}",
                        b.name(),
                        l.bbox,
                        a.width(),
                        a.height()
                    );
                }
            }
        }
    }
}
