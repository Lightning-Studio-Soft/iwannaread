#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Hugging Face part of Local AI against `examples/fake-hf`: search, the file
//! list, downloads (pinned, resumed, rate limited, gated, corrupt), the
//! manifest and Remove, the OAuth code flow with PKCE and the device-code flow.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use iwr_local_ai::hf::{Hub, Repo, Token, block_on};
use iwr_local_ai::{hf_auth, hf_get};
use sha2::{Digest, Sha256};

struct Fake {
    child: Child,
    url: String,
    root: PathBuf,
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn fake_hf() -> PathBuf {
    common::fake_llama().with_file_name(format!("fake-hf{}", std::env::consts::EXE_SUFFIX))
}

/// A mirror with one repo `o/tiny`: `files` are (name, bytes); a wrong hash can be forced.
fn mirror(dir: &Path, files: &[(&str, Vec<u8>)], lie_about: Option<&str>) -> String {
    let sha = "b".repeat(40);
    let mut siblings = vec![serde_json::json!({"rfilename": "README.md", "size": 10})];
    for (name, bytes) in files {
        let p = dir.join("files/o/tiny").join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, bytes).unwrap();
        let h = if lie_about == Some(name) {
            "0".repeat(64)
        } else {
            hex(&Sha256::digest(bytes))
        };
        siblings.push(serde_json::json!({"rfilename": name, "size": bytes.len(),
            "lfs": {"sha256": h, "size": bytes.len(), "pointerSize": 134}}));
    }
    let repo = serde_json::json!({"id": "o/tiny", "sha": sha, "gated": false,
        "tags": ["gguf", "license:apache-2.0"], "siblings": siblings});
    std::fs::create_dir_all(dir.join("api/models/o")).unwrap();
    std::fs::write(dir.join("api/models/o/tiny.json"), repo.to_string()).unwrap();
    std::fs::write(
        dir.join("api/search.json"),
        serde_json::json!([
            {"id": "o/tiny", "downloads": 5, "likes": 1, "gated": false},
            {"id": "x/Other-GGUF", "downloads": 9, "likes": 0, "gated": "auto"},
        ])
        .to_string(),
    )
    .unwrap();
    sha
}

fn start(dir: &Path) -> Fake {
    let mut child = Command::new(fake_hf())
        .args(["--root", dir.to_str().unwrap()])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap())
        .read_line(&mut line)
        .unwrap();
    let url = line.trim().strip_prefix("listening ").unwrap().to_owned();
    Fake {
        child,
        url,
        root: dir.to_owned(),
    }
}

impl Fake {
    fn config(&self, v: serde_json::Value) {
        std::fs::write(self.root.join("fake.json"), v.to_string()).unwrap();
    }
    fn hub(&self, token: Option<&str>) -> Hub {
        Hub::new(&self.url, token.and_then(Token::new)).unwrap()
    }
    /// One plain HTTP request to `url`; returns the status line and the headers.
    fn raw(&self, url: &str) -> (String, String) {
        let hostport = url
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap()
            .to_owned();
        let path = &url.trim_start_matches("http://")[hostport.len()..];
        let mut s = TcpStream::connect(&hostport).unwrap();
        write!(
            s,
            "GET {path} HTTP/1.1\r\nhost: {hostport}\r\nconnection: close\r\n\r\n"
        )
        .unwrap();
        let mut raw = Vec::new();
        let _ = s.read_to_end(&mut raw); // the app may close first: keep what came
        let t = String::from_utf8_lossy(&raw).into_owned();
        let (head, _) = t.split_once("\r\n\r\n").unwrap_or((&t, ""));
        let (status, headers) = head.split_once("\r\n").unwrap_or((head, ""));
        (status.to_owned(), headers.to_owned())
    }
    fn stats(&self) -> serde_json::Value {
        let hub = self.hub(None);
        block_on(async {
            let t = hub
                .client()
                .get(format!("{}/__stats", self.url))
                .send()
                .await
                .unwrap()
                .text()
                .await
                .unwrap();
            serde_json::from_str(&t).unwrap()
        })
        .unwrap()
    }
    /// What a browser does with the sign-in address: ask the fake, follow its redirect back to the app.
    fn browser(&self, url: &str) -> (String, String) {
        let (status, headers) = self.raw(url);
        assert!(status.contains("302"), "{status}");
        let loc = headers
            .lines()
            .find_map(|l| l.strip_prefix("location: "))
            .unwrap()
            .to_owned();
        self.raw(&loc)
    }
}

fn repo_of(hub: &Hub) -> Repo {
    block_on(hub.repo("o/tiny")).unwrap().unwrap()
}

fn bytes(n: usize, seed: u8) -> Vec<u8> {
    (0..n)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

#[test]
fn search_and_the_file_list_with_plain_sizes() {
    let t = tempfile::tempdir().unwrap();
    mirror(
        t.path(),
        &[
            ("tiny-Q4_K_M.gguf", bytes(4000, 1)),
            ("tiny-Q8_0.gguf", bytes(9000, 2)),
            ("mmproj-F16.gguf", bytes(100, 3)),
        ],
        None,
    );
    let f = start(t.path());
    let hub = f.hub(None);
    let hits = block_on(hub.search("tiny", 10)).unwrap().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!((hits[0].id.as_str(), hits[0].downloads), ("o/tiny", 5));
    let all = block_on(hub.search("", 10)).unwrap().unwrap();
    assert!(all[1].gated, "gated: \"auto\" counts");
    let repo = repo_of(&hub);
    assert_eq!(repo.rev, "b".repeat(40));
    assert_eq!(repo.licence, "apache-2.0");
    let c: Vec<_> = repo
        .choices
        .iter()
        .map(|c| (c.label.as_str(), c.bytes))
        .collect();
    assert_eq!(
        c,
        [("Q4_K_M", 4000), ("Q8_0", 9000)],
        "README and the projector are not models"
    );
    assert!(
        block_on(hub.repo("o/missing"))
            .unwrap()
            .unwrap_err()
            .contains("does not have")
    );
    assert!(block_on(hub.repo("../etc")).unwrap().is_err());
}

#[test]
fn a_download_is_pinned_verified_listed_and_removed() {
    let t = tempfile::tempdir().unwrap();
    let data = bytes(300_000, 7);
    mirror(t.path(), &[("tiny-Q4_K_M.gguf", data.clone())], None);
    let f = start(t.path());
    let hub = f.hub(None);
    let repo = repo_of(&hub);
    let models = tempfile::tempdir().unwrap();
    let mut last = (0, 0);
    let path = block_on(hf_get::download(
        &hub,
        models.path(),
        &repo,
        &repo.choices[0],
        |e| {
            if let hf_get::Event::Bytes { done, total } = e {
                last = (done, total);
            }
        },
    ))
    .unwrap()
    .unwrap();
    assert_eq!(last, (300_000, 300_000));
    assert_eq!(std::fs::read(&path).unwrap(), data);
    assert_eq!(
        path,
        models
            .path()
            .join(format!("hf/o--tiny/{}/tiny-Q4_K_M.gguf", repo.rev))
    );
    let m = hf_get::models(models.path());
    assert_eq!(m.len(), 1);
    assert_eq!((m[0].repo.as_str(), m[0].size), ("o/tiny", 300_000));
    assert_eq!(m[0].sha256, hex(&Sha256::digest(&data)));
    assert_eq!(m[0].rev, repo.rev);
    // The manifest is one line; a second download of the same file is not a second line.
    block_on(hf_get::download(
        &hub,
        models.path(),
        &repo,
        &repo.choices[0],
        |_| {},
    ))
    .unwrap()
    .unwrap();
    let text = std::fs::read_to_string(models.path().join(hf_get::MANIFEST)).unwrap();
    assert_eq!(text.lines().count(), 1);
    assert_eq!(
        f.stats()["resolve"],
        1,
        "the second time it was already installed"
    );

    assert_eq!(hf_get::remove(models.path(), &path).unwrap(), 1);
    assert!(!path.exists());
    assert!(!models.path().join("hf").exists(), "no empty folders left");
    assert_eq!(
        std::fs::read_to_string(models.path().join(hf_get::MANIFEST)).unwrap(),
        ""
    );
    assert!(hf_get::models(models.path()).is_empty());
}

#[test]
fn a_split_model_is_downloaded_whole_and_removed_whole() {
    let t = tempfile::tempdir().unwrap();
    mirror(
        t.path(),
        &[
            ("big-Q8_0-00001-of-00002.gguf", bytes(5000, 1)),
            ("big-Q8_0-00002-of-00002.gguf", bytes(3000, 2)),
        ],
        None,
    );
    let f = start(t.path());
    let hub = f.hub(None);
    let repo = repo_of(&hub);
    assert_eq!(repo.choices.len(), 1);
    let models = tempfile::tempdir().unwrap();
    let mut last = 0;
    let path = block_on(hf_get::download(
        &hub,
        models.path(),
        &repo,
        &repo.choices[0],
        |e| {
            if let hf_get::Event::Bytes { done, total } = e {
                assert_eq!(total, 8000);
                last = done;
            }
        },
    ))
    .unwrap()
    .unwrap();
    assert_eq!(last, 8000);
    assert!(path.to_string_lossy().ends_with("00001-of-00002.gguf"));
    assert_eq!(hf_get::load(models.path()).len(), 2);
    assert_eq!(hf_get::models(models.path()).len(), 1, "one model");
    assert_eq!(hf_get::remove(models.path(), &path).unwrap(), 2);
    assert!(hf_get::load(models.path()).is_empty());
}

#[test]
fn a_cut_download_resumes_from_where_it_stopped() {
    let t = tempfile::tempdir().unwrap();
    let data = bytes(12 << 20, 9);
    mirror(t.path(), &[("tiny-Q4_K_M.gguf", data.clone())], None);
    let f = start(t.path());
    f.config(serde_json::json!({"chunk_ms": 200}));
    let hub = f.hub(None);
    let repo = repo_of(&hub);
    let models = tempfile::tempdir().unwrap();
    // Cut it after about a megabyte: stop polling the future.
    let cut = block_on(async {
        let dl = hf_get::download(&hub, models.path(), &repo, &repo.choices[0], |_| {});
        tokio::time::timeout(Duration::from_millis(1100), dl)
            .await
            .is_err()
    })
    .unwrap();
    assert!(cut, "it should still have been running");
    let partial = hf_get::Entry {
        repo: repo.id.clone(),
        rev: repo.rev.clone(),
        file: "tiny-Q4_K_M.gguf".into(),
        group: String::new(),
        size: 0,
        sha256: String::new(),
        path: format!("hf/o--tiny/{}/tiny-Q4_K_M.gguf.partial", repo.rev),
        at: 0,
    }
    .full_path(models.path());
    let have = std::fs::metadata(&partial).unwrap().len();
    assert!(have > 0 && have < data.len() as u64, "{have}");
    f.config(serde_json::json!({}));
    let path = block_on(hf_get::download(
        &hub,
        models.path(),
        &repo,
        &repo.choices[0],
        |_| {},
    ))
    .unwrap()
    .unwrap();
    assert_eq!(std::fs::read(path).unwrap(), data);
    assert!(
        f.stats()["ranged"].as_u64().unwrap() >= 1,
        "resumed with a Range request"
    );
}

#[test]
fn the_rate_limit_is_waited_out() {
    let t = tempfile::tempdir().unwrap();
    mirror(t.path(), &[("tiny-Q4_K_M.gguf", bytes(2000, 4))], None);
    let f = start(t.path());
    f.config(serde_json::json!({"rate_limit_first": 2}));
    let hub = f.hub(None);
    let repo = repo_of(&hub);
    let models = tempfile::tempdir().unwrap();
    let mut waits = Vec::new();
    let r = block_on(hf_get::download(
        &hub,
        models.path(),
        &repo,
        &repo.choices[0],
        |e| {
            if let hf_get::Event::Waiting { secs, rate_limited } = e {
                waits.push((secs, rate_limited));
            }
        },
    ))
    .unwrap();
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(f.stats()["rate_limited"], 2);
    assert!(!waits.is_empty() && waits.iter().all(|w| w.1), "{waits:?}");
}

#[test]
fn a_gated_repo_needs_the_token_and_the_token_is_sent() {
    let t = tempfile::tempdir().unwrap();
    mirror(t.path(), &[("tiny-Q4_K_M.gguf", bytes(2000, 5))], None);
    let f = start(t.path());
    f.config(serde_json::json!({"gated": ["o/tiny"], "token": "hf_fake_secret"}));
    let models = tempfile::tempdir().unwrap();
    let hub = f.hub(None);
    let repo = repo_of(&hub);
    let e = block_on(hf_get::download(
        &hub,
        models.path(),
        &repo,
        &repo.choices[0],
        |_| {},
    ))
    .unwrap()
    .unwrap_err();
    assert!(e.contains("signed in"), "{e}");
    assert!(!models.path().join(hf_get::MANIFEST).exists());
    let hub = f.hub(Some("hf_fake_secret"));
    let r = block_on(hf_get::download(
        &hub,
        models.path(),
        &repo,
        &repo.choices[0],
        |_| {},
    ))
    .unwrap();
    assert!(r.is_ok(), "{r:?}");
    assert!(f.stats()["bearer_ok"].as_u64().unwrap() >= 1);
    assert_eq!(
        block_on(hf_auth::whoami(&hub)).unwrap().unwrap(),
        "fake-user"
    );
    let bad = f.hub(Some("hf_wrong"));
    assert!(
        block_on(hf_auth::whoami(&bad))
            .unwrap()
            .unwrap_err()
            .contains("did not accept")
    );
    assert!(block_on(hf_auth::whoami(&f.hub(None))).unwrap().is_err());
}

#[test]
fn a_file_that_does_not_match_its_listed_hash_is_deleted() {
    let t = tempfile::tempdir().unwrap();
    mirror(
        t.path(),
        &[("tiny-Q4_K_M.gguf", bytes(2000, 6))],
        Some("tiny-Q4_K_M.gguf"),
    );
    let f = start(t.path());
    let hub = f.hub(None);
    let repo = repo_of(&hub);
    let models = tempfile::tempdir().unwrap();
    let e = block_on(hf_get::download(
        &hub,
        models.path(),
        &repo,
        &repo.choices[0],
        |_| {},
    ))
    .unwrap()
    .unwrap_err();
    assert!(e.contains("did not match"), "{e}");
    assert!(hf_get::models(models.path()).is_empty());
    let left: Vec<_> = walk(models.path())
        .into_iter()
        .filter(|p| p.to_string_lossy().contains("gguf"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

fn walk(p: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(p) {
        for e in rd.flatten() {
            if e.path().is_dir() {
                out.extend(walk(&e.path()));
            } else {
                out.push(e.path());
            }
        }
    }
    out
}

#[test]
fn oauth_code_flow_with_pkce_gives_a_token() {
    let t = tempfile::tempdir().unwrap();
    mirror(t.path(), &[], None);
    let f = start(t.path());
    f.config(serde_json::json!({"client_id": "cid-1", "token": "hf_oauth_token"}));
    let p = hf_auth::begin(&f.url, "cid-1").unwrap();
    assert!(p.url.contains("code_challenge_method=S256"));
    let url = p.url.clone();
    let cancel = AtomicBool::new(false);
    let waiter = std::thread::spawn(move || p.wait(Duration::from_secs(20), &cancel));
    // A stray request first (a favicon): ignored.
    let (status, _) = f.browser(&url);
    assert!(status.contains("200"), "{status}");
    let tokens = waiter.join().unwrap().unwrap();
    assert_eq!(tokens.access.expose(), "hf_oauth_token");
    assert!(tokens.refresh.is_some());
    let s = f.stats();
    assert_eq!(s["last_scope"], "openid profile gated-repos");
    assert!(
        s["last_redirect"]
            .as_str()
            .unwrap()
            .starts_with("http://127.0.0.1:")
    );
    assert!(s["last_redirect"].as_str().unwrap().ends_with("/callback"));
    let hub = f.hub(Some(tokens.access.expose()));
    assert_eq!(
        block_on(hf_auth::whoami(&hub)).unwrap().unwrap(),
        "fake-user"
    );
    let fresh = block_on(hf_auth::refresh(
        &hub,
        "cid-1",
        tokens.refresh.as_ref().unwrap(),
    ))
    .unwrap()
    .unwrap();
    assert_eq!(fresh.access.expose(), "hf_oauth_token");
}

#[test]
fn oauth_refused_wrong_state_and_wrong_client_end_in_plain_errors() {
    let t = tempfile::tempdir().unwrap();
    mirror(t.path(), &[], None);
    let f = start(t.path());
    // The user says no.
    f.config(serde_json::json!({"client_id": "cid-1", "deny": true}));
    let p = hf_auth::begin(&f.url, "cid-1").unwrap();
    let url = p.url.clone();
    let cancel = AtomicBool::new(false);
    let w = std::thread::spawn(move || p.wait(Duration::from_secs(20), &cancel));
    f.browser(&url);
    assert_eq!(w.join().unwrap().unwrap_err(), "Signing in was cancelled.");
    // An answer with someone else's state is refused.
    let p = hf_auth::begin(&f.url, "cid-1").unwrap();
    let port = p
        .url
        .split("127.0.0.1%3A")
        .nth(1)
        .unwrap()
        .split('%')
        .next()
        .unwrap()
        .to_owned();
    let cancel = AtomicBool::new(false);
    let w = std::thread::spawn(move || p.wait(Duration::from_secs(20), &cancel));
    f.raw(&format!(
        "http://127.0.0.1:{port}/callback?code=x&state=forged"
    ));
    assert!(w.join().unwrap().unwrap_err().contains("did not match"));
    // The wrong client id never gets to the redirect.
    f.config(serde_json::json!({"client_id": "someone-else"}));
    let p = hf_auth::begin(&f.url, "cid-1").unwrap();
    assert!(f.raw(&p.url).0.contains("400"));
    // Cancelled from the app.
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let w = std::thread::spawn(move || p.wait(Duration::from_secs(20), &c2));
    cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    assert!(w.join().unwrap().unwrap_err().contains("cancelled"));
}

#[test]
fn the_device_code_flow_polls_until_approved() {
    let t = tempfile::tempdir().unwrap();
    mirror(t.path(), &[], None);
    let f = start(t.path());
    f.config(
        serde_json::json!({"client_id": "cid-1", "token": "hf_device_token", "device_pending": 1}),
    );
    let hub = f.hub(None);
    let code = block_on(hf_auth::device_start(&hub, "cid-1"))
        .unwrap()
        .unwrap();
    assert_eq!(code.user_code, "ABCD-EFGH");
    assert!(code.verification_uri.starts_with("http://127.0.0.1:"));
    let tokens = hf_auth::device_wait(&f.url, "cid-1", &code, &AtomicBool::new(false)).unwrap();
    assert_eq!(tokens.access.expose(), "hf_device_token");
    assert_eq!(f.stats()["device_polls"], 2, "pending once, then approved");
}
