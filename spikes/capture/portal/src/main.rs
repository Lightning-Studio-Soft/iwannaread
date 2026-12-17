//! Portal ScreenCast with persist_mode=2 (ExplicitlyRevoked) and a restore token.
//!
//!   portal-persist --token-file PATH [--types monitor|window|both]
//!                  [--app-id io.github.iwannaread.Spike] [--hold SECONDS]
//!
//! Reads a restore token from --token-file if it exists, asks the portal for a
//! screencast that persists until revoked, prints the streams and the fresh
//! restore token as one JSON line, and writes the fresh token back to the file
//! (each token is single-use). --hold keeps the session (and its PipeWire node)
//! alive so another tool can pull frames.
//!
//! Safety: refuses to run against the live session bus.
use ashpd::desktop::{
    PersistMode,
    screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType},
};
use std::time::{Duration, Instant};

fn arg(key: &str) -> Option<String> {
    let a: Vec<String> = std::env::args().collect();
    a.iter()
        .position(|x| x == key)
        .and_then(|i| a.get(i + 1).cloned())
}

fn json_str(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

#[tokio::main]
async fn main() -> ashpd::Result<()> {
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if bus.is_empty() || bus.contains("/run/user/") {
        eprintln!(
            "refusing to run: DBUS_SESSION_BUS_ADDRESS={bus:?} looks like the live session bus"
        );
        std::process::exit(2);
    }
    let token_file = arg("--token-file").expect("--token-file PATH");
    let types = match arg("--types").as_deref().unwrap_or("monitor") {
        "monitor" => SourceType::Monitor.into(),
        "window" => SourceType::Window.into(),
        "both" => SourceType::Monitor | SourceType::Window,
        t => panic!("unknown --types {t}"),
    };
    let hold = arg("--hold")
        .map(|s| s.parse::<f64>().unwrap())
        .unwrap_or(0.0);
    let old_token = std::fs::read_to_string(&token_file)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    if let Some(id) = arg("--app-id") {
        let app_id: ashpd::AppID = id.as_str().try_into().expect("valid app id");
        match ashpd::register_host_app(app_id).await {
            Ok(()) => eprintln!("registered host app id {id}"),
            Err(e) => eprintln!("host app registration failed: {e}"),
        }
    }

    let t0 = Instant::now();
    let proxy = Screencast::new().await?;
    let version = proxy.version();
    let avail = proxy.available_source_types().await?;
    let session = proxy.create_session(Default::default()).await?;
    proxy
        .select_sources(
            &session,
            SelectSourcesOptions::default()
                .set_cursor_mode(CursorMode::Hidden)
                .set_sources(types)
                .set_multiple(false)
                .set_persist_mode(PersistMode::ExplicitlyRevoked)
                .set_restore_token(old_token.as_deref()),
        )
        .await?;
    let response = proxy
        .start(&session, None, Default::default())
        .await?
        .response()?;
    let start_ms = t0.elapsed().as_millis();

    let streams: Vec<String> = response
        .streams()
        .iter()
        .map(|s| {
            let pair =
                |p: Option<(i32, i32)>| p.map_or("null".to_string(), |(a, b)| format!("[{a},{b}]"));
            format!(
                "{{\"node_id\":{},\"size\":{},\"position\":{},\"source_type\":{},\"id\":{}}}",
                s.pipe_wire_node_id(),
                pair(s.size()),
                pair(s.position()),
                s.source_type()
                    .map_or("null".to_string(), |t| json_str(&format!("{t:?}"))),
                json_str(s.id().unwrap_or(""))
            )
        })
        .collect();
    let new_token = response.restore_token().map(str::to_string);
    println!(
        "{{\"portal_version\":{version},\"available_source_types\":{},\"used_restore_token\":{},\"start_ms\":{start_ms},\"streams\":[{}],\"new_restore_token\":{}}}",
        json_str(&format!("{avail:?}")),
        old_token.as_deref().map_or("null".into(), json_str),
        streams.join(","),
        new_token.as_deref().map_or("null".into(), json_str),
    );
    match &new_token {
        Some(t) => std::fs::write(&token_file, t).expect("write token"),
        None => {
            let _ = std::fs::remove_file(&token_file);
        }
    }
    if hold > 0.0 {
        let fd = proxy
            .open_pipe_wire_remote(&session, Default::default())
            .await?;
        eprintln!("PipeWire remote fd open: {fd:?}; holding the session for {hold} s");
        tokio::time::sleep(Duration::from_secs_f64(hold)).await;
    }
    session.close().await?;
    Ok(())
}
