//! The llama-server the app runs itself: found, started on 127.0.0.1 with a
//! free port, watched, restarted once if it dies, and never left behind.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::{devices, http};

/// Overrides where llama-server is.
pub const SERVER_ENV: &str = "IWR_LLAMA_SERVER";

/// llama-server: `$IWR_LLAMA_SERVER`, then next to the running binary and in
/// `<prefix>/libexec/iwannaread/`, then the one the app downloaded
/// ([`crate::runtime`]: Windows and macOS), then `PATH`.
pub fn find_server() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(SERVER_ENV) {
        let p = PathBuf::from(p);
        return p.is_file().then_some(p);
    }
    let exe = std::env::current_exe().ok();
    find_server_in(exe.as_deref().and_then(Path::parent), None)
        .or_else(crate::runtime::installed)
        .or_else(|| find_server_in(None, std::env::var_os("PATH").as_deref()))
}

/// The search behind `find_server`: next to the binary (`exe_dir`), in
/// `<prefix>/libexec/iwannaread/`, then in the `path` directories.
pub fn find_server_in(exe_dir: Option<&Path>, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };
    if let Some(dir) = exe_dir {
        let mut spots = vec![dir.join(name)];
        if let Some(prefix) = dir.parent() {
            spots.push(prefix.join("libexec").join("iwannaread").join(name));
        }
        if let Some(p) = spots.into_iter().find(|p| p.is_file()) {
            return Some(p);
        }
    }
    path.and_then(|path| {
        std::env::split_paths(path)
            .map(|d| d.join(name))
            .find(|p| p.is_file())
    })
}

/// What to start.
#[derive(Debug, Clone)]
pub struct Spec {
    pub binary: PathBuf,
    pub model: PathBuf,
    /// The model name requests carry.
    pub alias: String,
    /// Lines translated at once; each gets a 4,096-token context.
    pub slots: u32,
    /// Where the server's output goes (appended).
    pub log: PathBuf,
    /// How long a start may take to answer `/health`.
    pub health_timeout: Duration,
    /// Run on the processor, not a graphics card (a PC with no usable card).
    pub processor: bool,
    /// Threads on the processor (`devices::processor_threads`).
    pub threads: u32,
}

impl Spec {
    pub fn new(binary: PathBuf, model: PathBuf, log: PathBuf) -> Self {
        let alias = model
            .file_stem()
            .map_or_else(|| "local".into(), |s| s.to_string_lossy().into_owned());
        Self {
            binary,
            model,
            alias,
            slots: 2,
            log,
            health_timeout: Duration::from_secs(300),
            processor: false,
            threads: 4,
        }
    }

    /// The same on the processor: no graphics device, no offloaded layers,
    /// `devices::processor_threads` of this PC's threads.
    pub fn on_processor(mut self) -> Self {
        self.processor = true;
        self.threads = devices::processor_threads(
            std::thread::available_parallelism().map_or(4, std::num::NonZero::get),
        );
        self
    }
}

/// llama-server's arguments, as `scripts/remote/local-model.sh` measured them:
/// - two slots of 4,096 tokens (its prompts are about 1,000 tokens plus ten
///   dialogue turns), so a screen's second line never waits for the first;
/// - `--swa-full` and no context checkpoints keep the prompt cache across
///   requests (first text 1.5 s to 0.3 s on Gemma 4);
/// - `--jinja` for the chat template, which carries the thinking switch;
/// - on the processor (a PC with no usable graphics card), `--device none -ngl 0
///   -t N` as the survey ran it (`docs/phase2/local-models-2026-12.md` "CPU only").
pub fn args(spec: &Spec, port: u16) -> Vec<String> {
    let place: Vec<String> = if spec.processor {
        [
            "--device",
            "none",
            "-ngl",
            "0",
            "-t",
            &spec.threads.to_string(),
        ]
        .map(str::to_owned)
        .to_vec()
    } else {
        ["-ngl", "999"].map(str::to_owned).to_vec()
    };
    let mut a: Vec<String> = [
        "-m",
        &spec.model.to_string_lossy(),
        "--alias",
        &spec.alias,
        "--host",
        "127.0.0.1",
        "--port",
        &port.to_string(),
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    a.extend(place);
    a.extend(
        [
            "-c",
            &(4096 * spec.slots).to_string(),
            "-np",
            &spec.slots.to_string(),
            "-fa",
            "auto",
            "--jinja",
            "--swa-full",
            "--ctx-checkpoints",
            "0",
        ]
        .map(str::to_owned),
    );
    a.shrink_to_fit();
    a
}

/// A free port on 127.0.0.1 (another process can take it before the server
/// does; the start then fails and is retried with a new one).
pub fn free_port() -> Result<u16, String> {
    let l = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    l.local_addr().map(|a| a.port()).map_err(|e| e.to_string())
}

/// What the supervisor tells its owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Answering `/health`; requests go to this base URL (`…/v1`).
    Ready { url: String },
    /// The server died and is being started again.
    Restarting { reason: String },
    /// It died twice (or never came up): give up.
    Failed { reason: String },
}

/// The running server and its watcher thread. Dropping it stops both.
pub struct Managed {
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
    watcher: Option<std::thread::JoinHandle<()>>,
    #[cfg(all(unix, not(target_os = "linux")))]
    pid_file: Option<PathBuf>,
}

fn spawn(spec: &Spec, port: u16) -> Result<Child, String> {
    let log = File::options()
        .create(true)
        .append(true)
        .open(&spec.log)
        .map_err(|e| format!("cannot open {}: {e}", spec.log.display()))?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    let mut cmd = Command::new(&spec.binary);
    cmd.args(args(spec, port))
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(err);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        // SAFETY: only async-signal-safe prctl between fork and exec. The
        // server then dies with this process, however it ends.
        unsafe {
            cmd.pre_exec(|| {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    no_window(&mut cmd);
    let child = cmd
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", spec.binary.display()))?;
    #[cfg(windows)]
    if let Err(e) = job::adopt(&child) {
        tracing::warn!("llama-server is not tied to this process: {e}");
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        let _ = std::fs::write(pid_file(spec), format!("{}\n", child.id()));
    }
    Ok(child)
}

/// No console window for a child on Windows (the app has none, so the child
/// would open one).
pub(crate) fn no_window(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

/// Windows: the server lives in a job object that ends it when this process
/// does, however this one ends (what `PR_SET_PDEATHSIG` does on Linux).
#[cfg(windows)]
mod job {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
        SetInformationJobObject,
    };

    struct Job(HANDLE);
    // SAFETY: a job handle is a process-wide kernel handle, usable from any thread.
    unsafe impl Send for Job {}
    // SAFETY: as above; it is only passed by value to Win32 calls.
    unsafe impl Sync for Job {}

    static JOB: OnceLock<Result<Job, String>> = OnceLock::new();

    fn make() -> Result<Job, String> {
        // SAFETY: plain Win32 calls; `info` is zeroed plain data of the size the call is told,
        // and Windows closes the handle when this process ends (that is the point).
        unsafe {
            let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {
                return Err(format!(
                    "CreateJobObject: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                u32::try_from(std::mem::size_of_val(&info)).unwrap_or(0),
            );
            if ok == 0 {
                return Err(format!(
                    "SetInformationJobObject: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(Job(h))
        }
    }

    pub fn adopt(child: &std::process::Child) -> Result<(), String> {
        let job = JOB.get_or_init(make).as_ref().map_err(Clone::clone)?;
        // SAFETY: the job lives for the process and the child's handle is owned by `child`.
        let ok = unsafe { AssignProcessToJobObject(job.0, child.as_raw_handle() as HANDLE) };
        if ok == 0 {
            return Err(format!(
                "AssignProcessToJobObject: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }
}

/// Where the server's process id is kept (macOS: no parent-death signal).
#[cfg(all(unix, not(target_os = "linux")))]
fn pid_file(spec: &Spec) -> PathBuf {
    spec.log.with_extension("pid")
}

/// macOS has no parent-death signal: a server left by an app that crashed is
/// ended before the next start, when its pid file names a process that still
/// runs this very binary.
#[cfg(all(unix, not(target_os = "linux")))]
fn reap_stale(spec: &Spec) {
    let Some(pid) = std::fs::read_to_string(pid_file(spec))
        .ok()
        .and_then(|t| t.trim().parse::<i32>().ok())
        .filter(|p| *p > 1)
    else {
        return;
    };
    let Ok(out) = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "comm="])
        .output()
    else {
        return;
    };
    let comm = String::from_utf8_lossy(&out.stdout);
    if Path::new(comm.trim()) == spec.binary {
        tracing::warn!(pid, "ending a llama-server an earlier run left behind");
        // SAFETY: kill(2) on a process just confirmed to run our own server binary.
        unsafe { libc::kill(pid, libc::SIGTERM) };
        std::thread::sleep(Duration::from_millis(500));
    }
    let _ = std::fs::remove_file(pid_file(spec));
}

/// The last lines of the log, to say why a start failed.
fn log_tail(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .take(2)
        .collect();
    lines.into_iter().rev().collect::<Vec<_>>().join(" / ")
}

fn healthy(port: u16) -> bool {
    http::get(
        &format!("http://127.0.0.1:{port}/health"),
        None,
        Duration::from_secs(2),
    )
    .is_ok_and(|r| r.status == 200)
}

impl Managed {
    /// Starts the server and returns at once; `on_event` is told what
    /// happens, from the watcher thread.
    pub fn start(spec: Spec, on_event: impl Fn(Event) + Send + 'static) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let child: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));
        #[cfg(all(unix, not(target_os = "linux")))]
        let pid_file = Some(pid_file(&spec));
        let (s, c) = (stop.clone(), child.clone());
        let watcher = std::thread::Builder::new()
            .name("iwr-llama-watch".into())
            .spawn(move || watch(&spec, &s, &c, &on_event))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            stop,
            child,
            watcher: Some(watcher),
            #[cfg(all(unix, not(target_os = "linux")))]
            pid_file,
        })
    }

    /// Kills the server and waits for it and the watcher.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        kill(&self.child);
        if let Some(w) = self.watcher.take() {
            let _ = w.join();
        }
        #[cfg(all(unix, not(target_os = "linux")))]
        if let Some(p) = self.pid_file.take() {
            let _ = std::fs::remove_file(p);
        }
    }

    /// The server's process id, while it runs.
    pub fn pid(&self) -> Option<u32> {
        self.child.lock().ok()?.as_ref().map(Child::id)
    }
}

impl Drop for Managed {
    fn drop(&mut self) {
        self.stop();
    }
}

fn kill(child: &Mutex<Option<Child>>) {
    if let Ok(mut g) = child.lock()
        && let Some(c) = g.as_mut()
    {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// Start, wait for health, watch; one restart.
fn watch(spec: &Spec, stop: &AtomicBool, slot: &Mutex<Option<Child>>, on_event: &dyn Fn(Event)) {
    #[cfg(all(unix, not(target_os = "linux")))]
    reap_stale(spec);
    let mut restarts = 0;
    loop {
        let port = match free_port() {
            Ok(p) => p,
            Err(e) => return on_event(Event::Failed { reason: e }),
        };
        match spawn(spec, port) {
            Ok(c) => {
                if let Ok(mut g) = slot.lock() {
                    *g = Some(c);
                }
            }
            Err(e) => return on_event(Event::Failed { reason: e }),
        }
        tracing::info!(port, model = %spec.model.display(), "llama-server started");
        let began = Instant::now();
        let mut ready = false;
        let died = loop {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            let exited = slot
                .lock()
                .ok()
                .and_then(|mut g| g.as_mut().and_then(|c| c.try_wait().ok().flatten()));
            if let Some(status) = exited {
                // Killed from outside (no exit code): the log says nothing new.
                break if status.code().is_none() {
                    format!("llama-server stopped ({status})")
                } else {
                    format!("llama-server stopped ({status}): {}", log_tail(&spec.log))
                };
            }
            if !ready {
                if healthy(port) {
                    ready = true;
                    on_event(Event::Ready {
                        url: format!("http://127.0.0.1:{port}/v1"),
                    });
                } else if began.elapsed() > spec.health_timeout {
                    kill(slot);
                    break format!(
                        "llama-server did not answer in {} s: {}",
                        spec.health_timeout.as_secs(),
                        log_tail(&spec.log)
                    );
                }
            }
            std::thread::sleep(Duration::from_millis(if ready { 250 } else { 100 }));
        };
        if stop.load(Ordering::SeqCst) {
            return;
        }
        if restarts >= 1 {
            return on_event(Event::Failed { reason: died });
        }
        restarts += 1;
        tracing::warn!(reason = %died, "llama-server died; starting it once more");
        on_event(Event::Restarting { reason: died });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arguments_are_the_measured_ones() {
        let spec = Spec::new(
            "/x/llama-server".into(),
            "/m/Qwen3-0.6B-Q4_K_M.gguf".into(),
            "/l".into(),
        );
        let a = args(&spec, 40123);
        assert_eq!(spec.alias, "Qwen3-0.6B-Q4_K_M");
        let joined = a.join(" ");
        assert_eq!(
            joined,
            "-m /m/Qwen3-0.6B-Q4_K_M.gguf --alias Qwen3-0.6B-Q4_K_M --host 127.0.0.1 --port 40123 \
             -ngl 999 -c 8192 -np 2 -fa auto --jinja --swa-full --ctx-checkpoints 0"
        );
    }

    #[test]
    fn on_the_processor_it_gets_no_device_no_layers_and_some_threads() {
        let mut spec = Spec::new(
            "/x/llama-server".into(),
            "/m/Hy-MT3-1.8B-Q4_K_M.gguf".into(),
            "/l".into(),
        )
        .on_processor();
        spec.threads = 3;
        assert_eq!(
            args(&spec, 40123).join(" "),
            "-m /m/Hy-MT3-1.8B-Q4_K_M.gguf --alias Hy-MT3-1.8B-Q4_K_M --host 127.0.0.1 --port 40123 \
             --device none -ngl 0 -t 3 -c 8192 -np 2 -fa auto --jinja --swa-full --ctx-checkpoints 0"
        );
        assert!(
            (2..=4).contains(
                &Spec::new("b".into(), "m.gguf".into(), "l".into())
                    .on_processor()
                    .threads
            )
        );
    }

    #[test]
    fn the_server_is_found_next_to_the_binary_then_in_libexec_then_on_path() {
        let d = tempfile::tempdir().unwrap();
        let mk = |p: &Path| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"").unwrap();
        };
        let name = if cfg!(windows) {
            "llama-server.exe"
        } else {
            "llama-server"
        };
        let bin = d.path().join("prefix/bin");
        let path = d.path().join("elsewhere");
        let path_var = std::env::join_paths([&path]).unwrap();
        assert_eq!(find_server_in(Some(&bin), Some(&path_var)), None);
        mk(&path.join(name));
        assert_eq!(
            find_server_in(Some(&bin), Some(&path_var)),
            Some(path.join(name))
        );
        let libexec = d.path().join("prefix/libexec/iwannaread").join(name);
        mk(&libexec);
        assert_eq!(find_server_in(Some(&bin), Some(&path_var)), Some(libexec));
        mk(&bin.join(name));
        assert_eq!(
            find_server_in(Some(&bin), Some(&path_var)),
            Some(bin.join(name))
        );
    }
}
