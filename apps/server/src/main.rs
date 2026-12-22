//! Arcana local server binary.
//!
//! Binds to `ARCANA_BIND` (default localhost) on the port selected by
//! `--port` or `ARCANA_PORT` (default 8080), serves the
//! publishing registry and the authoritative scoring API, and shuts down
//! gracefully on Ctrl-C. It stores local state under `ARCANA_STATE_DIR`
//! (default `$XDG_STATE_HOME/arcana-server` or `$HOME/.local/state/arcana-server`).

use arcana_server::{network_app_with_state, AppState};
use std::error::Error;
use std::io;
use std::net::SocketAddr;
use std::path::PathBuf;

/// Resolve the port to bind: `--port <N>` / `--port=N` first, then the
/// `ARCANA_PORT` environment variable, then 8080.
fn resolve_port() -> u16 {
    const DEFAULT_PORT: u16 = 8080;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--port" {
            if let Some(port) = args.get(i + 1).and_then(|v| v.parse().ok()) {
                return port;
            }
        } else if let Some(port) = arg.strip_prefix("--port=").and_then(|v| v.parse().ok()) {
            return port;
        }
        i += 1;
    }
    if let Some(port) = std::env::var("ARCANA_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        return port;
    }
    DEFAULT_PORT
}

fn state_directory() -> io::Result<PathBuf> {
    if let Some(path) = std::env::var_os("ARCANA_STATE_DIR") {
        if path.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "ARCANA_STATE_DIR is empty",
            ));
        }
        return Ok(path.into());
    }
    if let Some(state_home) = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Ok(state_home.join("arcana-server"));
    }
    if let Some(home) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Ok(home.join(".local/state/arcana-server"));
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "set ARCANA_STATE_DIR to a private data directory",
    ))
}

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let port = resolve_port();
    // These local APIs include unauthenticated mutations and host file access.
    let bind: std::net::IpAddr = std::env::var("ARCANA_BIND")
        .unwrap_or_else(|_| "127.0.0.1".into())
        .parse()?;
    let directory = state_directory()?;
    let state = AppState::open(&directory).map_err(|err| {
        io::Error::new(
            err.kind(),
            format!(
                "unable to open local state in {}: {err}",
                directory.display()
            ),
        )
    })?;
    let listener = tokio::net::TcpListener::bind((bind, port)).await?;
    let addr = listener.local_addr()?;
    println!("arcana-server listening on http://{addr}");

    axum::serve(
        listener,
        network_app_with_state(state).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;

    println!("arcana-server shut down");
    Ok(())
}
