#![allow(clippy::unwrap_used, clippy::expect_used)]
//! `Manager`'s managed way with no llama-server installed: it downloads one
//! (a small archive holding the fake server, from a local web server), checks
//! the hash, installs it, starts it and reaches Ready; a wrong hash fails
//! with a sentence and installs nothing; a server named by the environment
//! that is not there is never replaced by a download. One test function: it
//! sets the environment the managed way reads.

mod common;
use common::*;
use iwr_local_ai::runtime::{Asset, Kind};
use iwr_local_ai::{Manager, Phase, Way};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

fn archive_with_the_fake_server() -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    {
        let mut z = zip::ZipWriter::new(&mut buf);
        let o = zip::write::SimpleFileOptions::default().unix_permissions(0o755);
        z.start_file(iwr_local_ai::runtime::server_name(), o)
            .unwrap();
        z.write_all(&std::fs::read(fake_llama()).unwrap()).unwrap();
        z.finish().unwrap();
    }
    buf.into_inner()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha256::digest(bytes)
        .iter()
        .fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// Serves `body` to every request; counts them.
fn serve(body: Vec<u8>) -> (String, Arc<AtomicUsize>) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/engine.zip", l.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let h = hits.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { break };
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            h.fetch_add(1, Ordering::SeqCst);
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
                body.len()
            );
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(&body);
        }
    });
    (url, hits)
}

#[test]
fn no_server_installed_means_the_manager_downloads_one_and_goes_on() {
    let dir = tempfile::tempdir().unwrap();
    let runtime_dir = dir.path().join("llama");
    let empty_path = dir.path().join("nothing-here");
    std::fs::create_dir_all(&empty_path).unwrap();
    let devices = dir.path().join("devices.txt");
    std::fs::write(
        &devices,
        "Available devices:\n  Vulkan0: Fake Card (8192 MiB, 8000 MiB free)\n",
    )
    .unwrap();
    // SAFETY: this is the only test in this process.
    unsafe {
        std::env::remove_var("IWR_LLAMA_SERVER");
        std::env::set_var("IWR_LLAMA_DIR", &runtime_dir);
        std::env::set_var("PATH", &empty_path);
        std::env::set_var("IWR_LOCAL_AI_DEVICES", &devices);
    }
    let body = archive_with_the_fake_server();
    let asset = Asset {
        name: "engine.zip",
        sha256: Box::leak(hex(&body).into_boxed_str()),
        size: body.len() as u64,
        kind: Kind::Zip,
    };
    let (url, hits) = serve(body);
    let model = fake_model(dir.path(), "tiny.gguf", "answer=Good morning!");
    let notices = Arc::new(AtomicUsize::new(0));
    let n = notices.clone();
    let m = Manager::new(dir.path().join("logs"), move |_| {
        n.fetch_add(1, Ordering::SeqCst);
    })
    .with_engine_source(asset, url.clone());

    // 1. Nothing installed: downloads, installs, starts, Ready.
    assert!(iwr_local_ai::server::find_server().is_none());
    m.activate(Way::Managed {
        model: model.clone(),
    });
    assert!(
        wait_until(60, || matches!(
            m.status().phase,
            Phase::Ready | Phase::Failed(_)
        )),
        "stuck at {:?}",
        m.status().phase
    );
    assert_eq!(m.status().phase, Phase::Ready, "{:?}", m.status());
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    let installed = iwr_local_ai::runtime::installed().expect("installed");
    assert!(installed.starts_with(&runtime_dir));
    assert_eq!(iwr_local_ai::server::find_server(), Some(installed));
    assert_eq!(m.engine_progress(), None, "the download is over");
    assert!(notices.load(Ordering::SeqCst) >= 3);
    assert!(m.status().pid.is_some());

    // 2. Installed now: starting again downloads nothing.
    m.activate(Way::Managed {
        model: model.clone(),
    });
    assert!(wait_until(60, || m.status().phase == Phase::Ready));
    assert_eq!(hits.load(Ordering::SeqCst), 1);
    m.deactivate();

    // 3. A wrong hash: refused with a sentence, nothing installed, trying again may help.
    let _ = std::fs::remove_dir_all(&runtime_dir);
    let bad = Asset {
        sha256: Box::leak(hex(b"other").into_boxed_str()),
        ..asset
    };
    let m = Manager::new(dir.path().join("logs"), |_| {}).with_engine_source(bad, url);
    m.activate(Way::Managed {
        model: model.clone(),
    });
    assert!(wait_until(60, || matches!(
        m.status().phase,
        Phase::Failed(_)
    )));
    let st = m.status();
    let Phase::Failed(why) = st.phase else {
        unreachable!()
    };
    assert!(
        why.contains("did not download") && why.contains("did not match"),
        "{why}"
    );
    assert!(st.retry_helps);
    assert!(iwr_local_ai::runtime::installed().is_none());

    // 4. A server named by the environment that is not there: no download at all.
    let before = hits.load(Ordering::SeqCst);
    // SAFETY: as above.
    unsafe { std::env::set_var("IWR_LLAMA_SERVER", dir.path().join("missing")) };
    m.activate(Way::Managed { model });
    assert!(wait_until(60, || matches!(
        m.status().phase,
        Phase::Failed(_)
    )));
    assert_eq!(hits.load(Ordering::SeqCst), before);
    assert!(!m.status().retry_helps);
}
