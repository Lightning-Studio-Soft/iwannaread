#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The manager's three ways against fakes. One test function: it sets the
//! environment the managed way reads (the server's path, the fake GPU).

mod common;
use common::*;
use iwr_local_ai::{Manager, Phase, Way};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn manager(dir: &std::path::Path) -> (Manager, Arc<AtomicUsize>) {
    let n = Arc::new(AtomicUsize::new(0));
    let n2 = n.clone();
    let m = Manager::new(dir.join("logs"), move |_| {
        n2.fetch_add(1, Ordering::SeqCst);
    });
    (m, n)
}

fn settle(m: &Manager, want: impl Fn(&Phase) -> bool) -> iwr_local_ai::Status {
    assert!(
        wait_until(60, || want(&m.status().phase)),
        "stuck at {:?}",
        m.status().phase
    );
    m.status()
}

fn failed(m: &Manager) -> String {
    match settle(m, |p| matches!(p, Phase::Failed(_))).phase {
        Phase::Failed(w) => w,
        _ => unreachable!(),
    }
}

#[test]
fn the_three_ways_and_their_edges() {
    let dir = tempfile::tempdir().unwrap();
    let (m, changes) = manager(dir.path());
    assert_eq!(m.status().phase, Phase::Off);
    assert!(m.endpoint().is_none());

    // --- iwannaread runs it ---
    // SAFETY: this is the only test in this process.
    unsafe {
        std::env::set_var("IWR_LLAMA_SERVER", fake_llama());
        let devices = dir.path().join("devices.txt");
        std::fs::write(
            &devices,
            "Available devices:\n  Vulkan0: Fake Card (8192 MiB, 8000 MiB free)\n",
        )
        .unwrap();
        std::env::set_var("IWR_LOCAL_AI_DEVICES", &devices);
    }
    let model = fake_model(dir.path(), "tiny.gguf", "answer=Good morning!");
    m.activate(Way::Managed {
        model: model.clone(),
    });
    let st = settle(&m, |p| *p == Phase::Ready);
    let (_, url, name) = m.endpoint().expect("an endpoint");
    assert!(
        url.starts_with("http://127.0.0.1:") && name == "tiny",
        "{url} {name}"
    );
    assert!(!st.on_processor, "a card: not on the processor");
    let speed = st.speed.expect("the speed check ran");
    assert_eq!(speed.lines, 8);
    let pid = st.pid.expect("a child");
    // Whether a child lives is read from /proc, so only on Linux.
    let linux = cfg!(target_os = "linux");
    assert!(!linux || alive(pid));
    assert!(
        changes.load(Ordering::SeqCst) >= 3,
        "Starting, Checking and Ready were announced"
    );

    // The server dies under it: restarted once, ready again on a new port.
    // SAFETY: kill(2) on our own child.
    unsafe { libc_kill(pid) };
    let st = settle(&m, |p| *p == Phase::Ready && m.status().pid != Some(pid));
    assert!(st.pid.is_some_and(|p| !linux || alive(p)));

    // Switching away stops the child.
    let pid = st.pid.unwrap();
    m.deactivate();
    assert!(
        !linux || wait_until(5, || !alive(pid)),
        "deactivate left the server"
    );
    assert_eq!(m.status().phase, Phase::Off);

    // A corrupt file, a missing file, a PC without a card, a small one.
    let corrupt = dir.path().join("corrupt.gguf");
    std::fs::write(&corrupt, b"not a model at all").unwrap();
    m.activate(Way::Managed { model: corrupt });
    assert!(failed(&m).contains("not a model file"), "corrupt");
    m.activate(Way::Managed {
        model: PathBuf::from("/nonexistent/x.gguf"),
    });
    assert!(failed(&m).contains("is not there"));
    let none = dir.path().join("none.txt");
    std::fs::write(&none, "Available devices:\n  (none)\n").unwrap();
    // SAFETY: as above.
    unsafe { std::env::set_var("IWR_LOCAL_AI_DEVICES", &none) };
    m.activate(Way::Managed {
        model: model.clone(),
    });
    // tiny.gguf is not a model that is fine without a card: refused, naming the one that is.
    let why = failed(&m);
    // A Mac's graphics share its memory: it is never asked for a card.
    let (this, needs) = if cfg!(target_os = "macos") {
        ("this Mac", "needs ")
    } else {
        ("this PC", "needs a graphics card with")
    };
    let words = format!("{this} has no graphics card, and only Hy-MT3 1.8B runs without one");
    assert!(why.contains(&words), "{why}");
    assert!(!m.status().on_processor);
    assert!(
        !m.status().retry_helps,
        "no card: Try again cannot help, and the notice does not offer it"
    );
    assert!(
        !m.status().waiting_text().unwrap().contains("Try again"),
        "{:?}",
        m.status().waiting_text()
    );
    // So is a bigger model of the list (Gemma), and nothing is started for either.
    let gemma = fake_model(dir.path(), "gemma-4-12b-it-qat-q4_0.gguf", "answer=x");
    m.activate(Way::Managed {
        model: gemma.clone(),
    });
    assert!(failed(&m).contains("only Hy-MT3 1.8B runs without one"));
    assert_eq!(m.status().pid, None);
    assert!(
        !std::path::Path::new(&format!("{}.args", gemma.display())).exists(),
        "the server was never started for a refused model"
    );
    // Hy-MT3 1.8B (by its file name) runs on the processor: no device, no
    // layers offloaded, a few threads.
    let hy = fake_model(
        dir.path(),
        "Hy-MT3-1.8B-Q4_K_M.gguf",
        "answer=Good morning!",
    );
    m.activate(Way::Managed { model: hy.clone() });
    let st = settle(&m, |p| *p == Phase::Ready);
    assert!(st.on_processor, "the status says it runs on the processor");
    assert!(st.speed.is_some(), "the speed check ran on it too");
    let args = std::fs::read_to_string(format!("{}.args", hy.display())).unwrap();
    assert!(
        args.contains("--device none -ngl 0 -t ") && !args.contains("-ngl 999"),
        "{args}"
    );
    let t: u32 = args
        .split(" -t ")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse().ok())
        .expect("a thread count");
    assert!((2..=4).contains(&t), "{t}");
    m.deactivate();
    assert!(!m.status().on_processor);
    // With a card: unchanged, all layers on the card.
    // SAFETY: as above.
    unsafe { std::env::set_var("IWR_LOCAL_AI_DEVICES", dir.path().join("devices.txt")) };
    m.activate(Way::Managed { model: hy.clone() });
    let st = settle(&m, |p| *p == Phase::Ready);
    assert!(!st.on_processor);
    let args = std::fs::read_to_string(format!("{}.args", hy.display())).unwrap();
    assert!(
        args.contains("-ngl 999") && !args.contains("--device"),
        "{args}"
    );
    m.deactivate();
    // SAFETY: as above.
    unsafe { std::env::set_var("IWR_LOCAL_AI_DEVICES", &none) };
    let big = dir.path().join("big.gguf");
    let f = std::fs::File::create(&big).unwrap();
    {
        use std::io::Write;
        (&f).write_all(b"GGUF").unwrap();
    }
    f.set_len(9_000_000_000).unwrap(); // sparse
    let small = dir.path().join("small.txt");
    std::fs::write(&small, "  Vulkan0: Fake (4096 MiB, 3000 MiB free)\n").unwrap();
    // SAFETY: as above.
    unsafe { std::env::set_var("IWR_LOCAL_AI_DEVICES", &small) };
    m.activate(Way::Managed { model: big });
    let why = failed(&m);
    assert!(why.contains(needs) && why.contains("free"), "{why}");
    assert!(
        m.status().retry_helps,
        "a card with too little free memory may have room later"
    );
    assert!(m.status().waiting_text().unwrap().contains("Try again"));

    // --- a server already running ---
    let spec_dir = tempfile::tempdir().unwrap();
    let own_model = fake_model(spec_dir.path(), "ext.gguf", "alias=ext-model");
    let port = iwr_local_ai::server::free_port().unwrap();
    let mut ext = std::process::Command::new(fake_llama())
        .args(["--port", &port.to_string(), "-m"])
        .arg(&own_model)
        .spawn()
        .unwrap();
    let base = format!("http://127.0.0.1:{port}/v1");
    assert!(wait_until(10, || iwr_local_ai::detect::list_models(
        &base, None
    )
    .is_ok()));
    let found = iwr_local_ai::detect::probe(&[], &[("test", port), ("nothing here", 1)]);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].models, ["ext-model"]);
    m.activate(Way::Server {
        url: base.clone(),
        model: "ext-model".into(),
    });
    settle(&m, |p| *p == Phase::Ready);
    assert_eq!(m.status().pid, None, "not our child");
    // It stops mid-run: noticed within a few seconds, reported plainly.
    ext.kill().unwrap();
    ext.wait().unwrap();
    assert!(failed(&m).contains("stopped answering"));
    // A wrong URL.
    m.activate(Way::Server {
        url: "http://127.0.0.1:1/v1".into(),
        model: String::new(),
    });
    assert!(failed(&m).contains("nothing usable answers"));

    // --- Ollama ---
    let o = fake_ollama();
    let have = iwr_local_ai::detect::ollama(&o.url).unwrap();
    assert_eq!(have[0].name, "qwen3:0.6b");
    let mut steps = Vec::new();
    iwr_local_ai::detect::ollama_pull(&o.url, "qwen3:0.6b", |d, t| steps.push((d, t))).unwrap();
    assert_eq!(steps, [(250, 1000), (1000, 1000)]);
    m.activate(Way::Ollama {
        url: o.url.clone(),
        model: "qwen3:0.6b".into(),
    });
    let st = settle(&m, |p| *p == Phase::Ready);
    assert!(st.url.unwrap().ends_with("/v1"));
    assert_eq!(st.flavour, iwr_local_ai::Flavour::Ollama);
    assert!(
        o.keepalives.load(Ordering::SeqCst) >= 1,
        "the model was loaded with a keep-alive"
    );
    m.activate(Way::Ollama {
        url: o.url.clone(),
        model: "not-installed".into(),
    });
    assert!(failed(&m).contains("has no model called not-installed"));
    drop(o);
    m.activate(Way::Ollama {
        url: "http://127.0.0.1:1".into(),
        model: "x".into(),
    });
    assert!(failed(&m).contains("Ollama does not answer"));
    m.deactivate();
}

/// SIGKILL `pid` (a child of this process); `taskkill /F` on Windows.
unsafe fn libc_kill(pid: u32) {
    let pid = pid.to_string();
    let _ = if cfg!(windows) {
        std::process::Command::new("taskkill")
            .args(["/F", "/PID", &pid])
            .status()
    } else {
        std::process::Command::new("kill")
            .args(["-9", &pid])
            .status()
    };
}
