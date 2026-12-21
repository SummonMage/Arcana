//! Arcana local server binary.
//!
//! Binds to `ARCANA_BIND` (default localhost) on the port selected by
//! `--port` or `ARCANA_PORT` (default 8080), serves the
//! publishing registry and the authoritative scoring API, and shuts down
//! gracefully on Ctrl-C. (PLAN.md box 90: the server actually runs and
//! serves.)

use arcana_server::app;
use std::error::Error;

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

#[tokio::main(flavor = "multi_thread")]
async fn main() -> Result<(), Box<dyn Error>> {
    let port = resolve_port();
    // These local APIs include unauthenticated mutations and host file access.
    let bind: std::net::IpAddr = std::env::var("ARCANA_BIND")
        .unwrap_or_else(|_| "127.0.0.1".into())
        .parse()?;
    let listener = tokio::net::TcpListener::bind((bind, port)).await?;
    let addr = listener.local_addr()?;
    println!("arcana-server listening on http://{addr}");

    axum::serve(listener, app())
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;

    println!("arcana-server shut down");
    Ok(())
}
