//! The translation memory under concurrent use: one writer and many readers,
//! as threads with their own handles, as threads sharing one handle, and as
//! separate processes on the same file.

use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Barrier};
use std::thread;

use iwr_store::{TmKey, TranslationMemory};

const GAME: &str = "exe:concurrency.exe";

fn key(i: u32) -> TmKey {
    // Japanese text with a confusable, so every lookup goes through folding.
    TmKey::new(&format!("台詞{i}ー号"), Some("Aoi"), GAME, "en")
}

fn translation(i: u32) -> String {
    format!("line {i} translated")
}

#[test]
fn threads_one_writer_many_readers_with_own_handles() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tm.sqlite3");
    const N: u32 = 400;
    const READERS: usize = 6;
    TranslationMemory::open(&path).unwrap();

    let done = Arc::new(AtomicBool::new(false));
    let start = Arc::new(Barrier::new(READERS + 1));
    let hits = Arc::new(AtomicU64::new(0));
    let mut handles = Vec::new();
    for r in 0..READERS {
        let (path, done, start, hits) = (path.clone(), done.clone(), start.clone(), hits.clone());
        handles.push(thread::spawn(move || {
            let tm = TranslationMemory::open(&path).unwrap();
            start.wait();
            let mut i = r as u32;
            let mut reads = 0u64;
            while !done.load(Ordering::Acquire) || reads < 200 {
                let k = key(i % N);
                // Alternate counted lookups (writes) and pure reads.
                let got = if reads.is_multiple_of(2) {
                    tm.get(&k).unwrap()
                } else {
                    tm.peek(&k).unwrap()
                };
                if let Some(e) = got {
                    assert_eq!(e.translation, translation(i % N), "torn or wrong value");
                    if reads.is_multiple_of(2) {
                        hits.fetch_add(1, Ordering::Relaxed);
                    }
                }
                reads += 1;
                i = i.wrapping_add(7);
            }
            reads
        }));
    }
    let writer = {
        let (path, done, start) = (path.clone(), done.clone(), start.clone());
        thread::spawn(move || {
            let tm = TranslationMemory::open(&path).unwrap();
            start.wait();
            for i in 0..N {
                tm.put(&key(i), &translation(i), "writer").unwrap();
            }
            done.store(true, Ordering::Release);
        })
    };
    writer.join().unwrap();
    let reads: u64 = handles.into_iter().map(|h| h.join().unwrap()).sum();

    let tm = TranslationMemory::open(&path).unwrap();
    assert_eq!(tm.len().unwrap(), u64::from(N));
    let stored_hits: u64 = (0..N)
        .map(|i| tm.peek(&key(i)).unwrap().unwrap().hits)
        .sum();
    assert_eq!(
        stored_hits,
        hits.load(Ordering::Relaxed),
        "every counted hit is stored exactly once"
    );
    println!(
        "threads: {READERS} readers did {reads} lookups, {stored_hits} counted hits, {N} writes, 0 errors"
    );
}

#[test]
fn threads_sharing_one_handle_count_every_hit() {
    let tm = Arc::new(TranslationMemory::open_in_memory().unwrap());
    tm.put(&key(1), &translation(1), "t").unwrap();
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let tm = tm.clone();
            thread::spawn(move || {
                for _ in 0..250 {
                    assert!(tm.get(&key(1)).unwrap().is_some());
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(tm.peek(&key(1)).unwrap().unwrap().hits, 2000);
}

#[test]
fn concurrent_writers_queue_instead_of_failing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tm.sqlite3");
    let start = Arc::new(Barrier::new(4));
    let handles: Vec<_> = (0..4u32)
        .map(|w| {
            let (path, start) = (path.clone(), start.clone());
            thread::spawn(move || {
                // Each writer opens the (possibly brand-new) file itself, so
                // schema creation races too.
                let tm = TranslationMemory::open(&path).unwrap();
                start.wait();
                for i in 0..200 {
                    // Overlapping keys: every writer writes 0..200.
                    tm.put(&key(i), &translation(i), &format!("writer-{w}"))
                        .unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    let tm = TranslationMemory::open(&path).unwrap();
    assert_eq!(tm.len().unwrap(), 200);
}

/// Real processes: one writer and three readers on the same file. The
/// children are this test binary re-run with `child_process_role`.
#[test]
fn processes_one_writer_many_readers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("tm.sqlite3");
    let exe = std::env::current_exe().unwrap();
    let spawn = |role: &str| {
        Command::new(&exe)
            .args([
                "--exact",
                "child_process_role",
                "--ignored",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("IWR_TM_CHILD_ROLE", role)
            .env("IWR_TM_CHILD_PATH", &path)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    // Readers first: they start against a file that does not exist yet.
    let readers: Vec<_> = (0..3).map(|_| spawn("reader")).collect();
    let writer = spawn("writer");

    let mut reader_hits = 0u64;
    let mut transcript = String::new();
    for child in readers.into_iter().chain(std::iter::once(writer)) {
        let out = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "child failed\nstdout:\n{stdout}\nstderr:\n{stderr}"
        );
        // libtest prints "test child_process_role ... " without a newline
        // before the child's own output, so look for the marker anywhere.
        for line in stdout
            .lines()
            .filter_map(|l| l.find("CHILD ").map(|i| &l[i..]))
        {
            transcript.push_str(line);
            transcript.push('\n');
            if let Some(n) = line.split("hits=").nth(1) {
                reader_hits += n.split_whitespace().next().unwrap().parse::<u64>().unwrap();
            }
        }
    }
    let tm = TranslationMemory::open(&path).unwrap();
    assert_eq!(tm.len().unwrap(), 301, "300 lines and the sentinel");
    let stored: u64 = (0..300)
        .map(|i| tm.peek(&key(i)).unwrap().unwrap().hits)
        .sum();
    assert_eq!(
        stored, reader_hits,
        "hits counted by readers == hits stored"
    );
    print!("{transcript}");
    println!("processes: 1 writer + 3 readers, {stored} hits stored, all children exited 0");
}

#[test]
#[ignore = "child process entry point for processes_one_writer_many_readers"]
fn child_process_role() {
    let Ok(role) = std::env::var("IWR_TM_CHILD_ROLE") else {
        return;
    };
    let path = std::env::var("IWR_TM_CHILD_PATH").unwrap();
    let sentinel = TmKey::new("終わり", None, GAME, "en");
    let tm = TranslationMemory::open(&path).unwrap();
    match role.as_str() {
        "writer" => {
            for i in 0..300 {
                tm.put(&key(i), &translation(i), "writer-process").unwrap();
            }
            tm.put(&sentinel, "done", "writer-process").unwrap();
            println!("CHILD writer pid={} puts=301", std::process::id());
        }
        "reader" => {
            let (mut lookups, mut hits, mut i) = (0u64, 0u64, std::process::id());
            loop {
                let finished = tm.peek(&sentinel).unwrap().is_some();
                let k = i % 300;
                if let Some(e) = tm.get(&key(k)).unwrap() {
                    assert_eq!(e.translation, translation(k));
                    hits += 1;
                }
                lookups += 1;
                i = i.wrapping_add(13);
                if finished && lookups >= 300 {
                    break;
                }
            }
            println!(
                "CHILD reader pid={} lookups={lookups} hits={hits}",
                std::process::id()
            );
        }
        other => panic!("unknown role {other}"),
    }
}
