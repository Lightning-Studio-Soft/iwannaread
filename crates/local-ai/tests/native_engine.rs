#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Local AI for real, on Windows and macOS (docs/phase3/engines.md): the app's
//! own code downloads llama-server for this OS, downloads the smallest model
//! the catalogue offers, starts the server, translates a line and stops it.
//! Needs the network and 1.4 GB, so it is `#[ignore]`d:
//!
//!   cargo test -p iwr-local-ai --test native_engine -- --ignored --nocapture
//!
//! The model is kept in `<repo>/.cache/native-engine/models` (`IWR_TEST_MODEL_DIR` replaces it; a
//! second run reuses it) and the runtime in `.../llama` (`IWR_LLAMA_DIR`), which the test empties
//! first so that the download is the one under test. Both are git-ignored, so a run leaves
//! nothing in the user's own folders.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use futures::StreamExt;
use iwr_core::{Generation, Segment};
use iwr_local_ai::speed::Flavour;
use iwr_local_ai::{Manager, Phase, Way, hf, hf_get, known, runtime, server};
use iwr_translate::{Delta, TranslationRequest, Translator};

fn alive(pid: u32) -> bool {
    if cfg!(windows) {
        let out = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/NH"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains(&pid.to_string())
    } else {
        Command::new("ps")
            .args(["-p", &pid.to_string()])
            .output()
            .unwrap()
            .status
            .success()
    }
}

fn say(what: &str) {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let t = START.get_or_init(Instant::now).elapsed().as_secs_f64();
    println!("[{t:8.2} s] {what}");
}

#[test]
#[ignore = "downloads llama-server and a 1.35 GB model; run by hand on Windows and macOS"]
fn the_real_engine_downloads_starts_translates_and_stops() {
    let asset = runtime::asset().expect("this test is for Windows x64 and macOS arm64");
    let work = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.cache/native-engine");
    let model_dir =
        std::env::var_os("IWR_TEST_MODEL_DIR").map_or_else(|| work.join("models"), PathBuf::from);
    if std::env::var_os(runtime::DIR_ENV).is_none() {
        // SAFETY: nothing else has started yet in this process (the only test of this binary).
        unsafe { std::env::set_var(runtime::DIR_ENV, work.join("llama")) };
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();

    // 1. Nothing installed: no packaged server, no downloaded one.
    let base = runtime::base_dir().expect("a folder for the engine");
    let _ = std::fs::remove_dir_all(&base);
    assert!(runtime::installed().is_none());
    assert!(
        server::find_server().is_none(),
        "this machine already has a llama-server"
    );
    say(&format!(
        "no llama-server installed; the pin for this machine is {} from {}",
        asset.name,
        runtime::url(&asset)
    ));

    // 2. The smallest model the catalogue offers.
    let small = known::cpu_models().into_iter().next().expect("a model");
    say(&format!(
        "model {} ({} bytes)",
        small.file, small.size_bytes
    ));
    assert!(small.size_bytes < 2_000_000_000);
    let (repo, choice) = small.to_repo().unwrap();
    let hub = hf::Hub::new("https://huggingface.co", None).unwrap();
    let t = Instant::now();
    let mut last_model = 0u64;
    let file = rt
        .block_on(hf_get::download(
            &hub,
            &model_dir,
            &repo,
            &repo.choices[choice],
            |e| {
                if let hf_get::Event::Bytes { done, total } = e
                    && (done / (256 << 20) != last_model / (256 << 20) || done == total)
                {
                    say(&format!("model download {done}/{total}"));
                    last_model = done;
                }
            },
        ))
        .expect("model downloaded");
    say(&format!(
        "model at {} after {:.1} s",
        file.display(),
        t.elapsed().as_secs_f64()
    ));
    assert!(Path::new(&file).is_file());

    // 3. Start it the way the app does: `Manager` finds no llama-server, so it downloads one
    // (`Manager::bring_up_managed` -> `runtime::ensure`), then starts it on the model.
    let logs = model_dir.join("logs");
    let m = Manager::new(logs.clone(), |_| {});
    m.activate(Way::Managed {
        model: file.clone(),
    });
    let t = Instant::now();
    let deadline = Instant::now() + Duration::from_secs(900);
    let mut seen = String::new();
    let mut last_engine = 0u64;
    let mut downloaded = false;
    loop {
        let st = m.status();
        if let Some((done, total)) = m.engine_progress() {
            downloaded = true;
            if done / (16 << 20) != last_engine / (16 << 20) || done == total {
                say(&format!("llama-server download {done}/{total}"));
            }
            last_engine = done;
        }
        let now = format!("{:?}", st.phase);
        if now != seen {
            say(&format!(
                "phase {now} (on the processor: {})",
                st.on_processor
            ));
            seen = now;
        }
        match st.phase {
            Phase::Ready => break,
            Phase::Failed(why) => panic!(
                "failed: {why}; log: {}",
                logs.join("llama-server.log").display()
            ),
            _ => {}
        }
        assert!(Instant::now() < deadline, "not ready in 900 s");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(downloaded, "the manager reported the engine download");
    let st = m.status();
    let pid = st.pid.expect("a server process");
    say(&format!(
        "ready after {:.1} s (engine download included), pid {pid}",
        t.elapsed().as_secs_f64()
    ));
    assert!(alive(pid));
    let bin = runtime::installed().expect("the engine was installed by the manager");
    assert_eq!(server::find_server().as_deref(), Some(bin.as_path()));
    say(&format!("llama-server at {}", bin.display()));
    let v = Command::new(&bin).arg("--version").output().unwrap();
    let version = format!(
        "{}{}",
        String::from_utf8_lossy(&v.stdout),
        String::from_utf8_lossy(&v.stderr)
    );
    say(&format!(
        "llama-server --version: {}",
        version.trim().replace('\n', " | ")
    ));
    assert!(version.contains("13007"), "{version}");
    // A second `ensure` finds it and downloads nothing.
    let again = rt
        .block_on(runtime::ensure(&mut |_, _| panic!("downloaded twice")))
        .unwrap();
    assert_eq!(again, bin);

    if let Some(r) = &st.speed {
        say(&format!("speed check: {}", r.summary()));
    }

    // 4. One line through it.
    let (flavour, url, name) = m.endpoint().expect("an endpoint");
    assert_eq!(flavour, Flavour::Llama);
    let tr = iwr_translate::OpenAiCompatTranslator::new(None, flavour.config(&url, &name));
    let line = "うるさいな。";
    let text = rt.block_on(async {
        let mut s = tr.translate_stream(TranslationRequest::new(Generation(1), Segment::new(line)));
        let mut text = String::new();
        while let Some(item) = s.next().await {
            match item.unwrap() {
                Delta::Text(t) => text.push_str(&t),
                Delta::Done(c) => {
                    assert_eq!(c.text, text);
                }
            }
        }
        text
    });
    say(&format!("TRANSLATION {line} -> {text}"));
    assert!(!text.trim().is_empty());

    // 5. Stop it: the process is gone.
    m.deactivate();
    let gone = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(50));
        !alive(pid)
    });
    say(&format!("after deactivate: pid {pid} alive = {}", !gone));
    assert!(gone, "llama-server {pid} outlived deactivate");
}
