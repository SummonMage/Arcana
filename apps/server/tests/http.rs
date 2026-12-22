//! Integration tests: build the router, serve it on an ephemeral port, and
//! do real HTTP round-trips through a tiny hand-rolled client (no extra HTTP
//! client dependency).

use arcana_server::{app, local_app_with_state, network_app_with_state, AppState};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

/// Bind the router on an ephemeral port and spawn it; returns the address.
async fn spawn_server() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        axum::serve(listener, app()).await.expect("serve");
    });
    addr
}

async fn spawn_durable(directory: &Path) -> (SocketAddr, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("local addr");
    let state = AppState::open(directory).expect("open state");
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            local_app_with_state(state).into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("serve");
    });
    (addr, server)
}

async fn stop_server(server: JoinHandle<()>) {
    server.abort();
    assert!(server.await.expect_err("abort server").is_cancelled());
}

/// A minimal HTTP/1.1 client: send one request, read the whole response.
async fn request(
    addr: std::net::SocketAddr,
    method: &str,
    path: &str,
    body: Option<&str>,
) -> (u16, Value) {
    let mut stream = TcpStream::connect(addr).await.expect("connect");
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\n");
    match body {
        Some(body) => {
            req.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        None => req.push_str("Content-Length: 0\r\n"),
    }
    req.push_str("Connection: close\r\n\r\n");
    if let Some(body) = body {
        req.push_str(body);
    }
    stream.write_all(req.as_bytes()).await.expect("write");
    stream.flush().await.expect("flush");

    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).await.expect("read response");
    let sep = resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("response has a header/body separator");
    let head = String::from_utf8_lossy(&resp[..sep]).to_string();
    let body_bytes = &resp[sep + 4..];
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .expect("parse status code");
    let value = if body_bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(body_bytes).expect("JSON response body")
    };
    (status, value)
}

/// A unique temp directory for a test package.
fn temp_package_dir(name: &str) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("arcana-server-{}-{name}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

/// Write a minimal valid package (release.json + an entry scene) into `dir`.
fn write_package(dir: &Path, major: u32, minor: u32, patch: u32) {
    std::fs::create_dir_all(dir).expect("create package dir");
    let scene_dir = dir.join("scenes");
    std::fs::create_dir_all(&scene_dir).expect("create scene dir");
    std::fs::write(scene_dir.join("main.scene.json"), b"{}").expect("write scene");
    let release = json!({
        "name": "test-package",
        "version": { "major": major, "minor": minor, "patch": patch },
        "engine": { "major": 0, "minor": 1, "patch": 0 },
        "format_version": { "major": 0, "minor": 1, "patch": 0 },
        "entry_scene": "scenes/main.scene.json",
        "guest_profile": "native",
        "assets": []
    });
    std::fs::write(
        dir.join("release.json"),
        serde_json::to_string_pretty(&release).expect("serialize release"),
    )
    .expect("write release.json");
}

/// Build a minimal publish request body for the package at `dir`.
fn publish_body(dir: &Path) -> String {
    let body = json!({
        "package_dir": Value::String(dir.to_string_lossy().into_owned()),
        "permissions": [
            { "kind": "provider_terms", "source": "provider:test/terms-v1" }
        ]
    });
    body.to_string()
}

const RACE: &str = r#"{"track":{"checkpoints":[{"id":"cp-1","min_time_ms":100}]},"max_players":2}"#;
const JOIN_ALICE: &str = r#"{"player":"alice"}"#;
const FINISH_ALICE: &str = r#"{"player":"alice","crossed":["cp-1"],"elapsed_ms":5000}"#;

#[tokio::test]
async fn publishing_and_scoring_survive_restart() {
    let root = temp_package_dir("restart");
    let state = root.join("state");
    let first = root.join("first");
    let second = root.join("second");
    write_package(&first, 1, 0, 0);
    write_package(&second, 2, 0, 0);
    let (addr, server) = spawn_durable(&state).await;
    assert!(
        AppState::open(&state).is_err(),
        "second writer acquired lock"
    );

    for package in [&first, &second] {
        assert_eq!(
            request(addr, "POST", "/publish", Some(&publish_body(package)))
                .await
                .0,
            201
        );
    }
    assert_eq!(
        request(addr, "POST", "/releases/1.0.0/rollback", None)
            .await
            .0,
        200
    );
    assert_eq!(
        request(
            addr,
            "POST",
            "/releases/2.0.0/revoke",
            Some(r#"{"reason":"recalled"}"#)
        )
        .await
        .0,
        200
    );
    let (_, releases) = request(addr, "GET", "/releases", None).await;
    assert_eq!(
        releases["active"],
        json!({"major": 1, "minor": 0, "patch": 0})
    );
    let (_, report) = request(addr, "GET", "/releases/2.0.0/report", None).await;
    assert_eq!(report["revocation_reason"], json!("recalled"));

    let (status, race) = request(addr, "POST", "/races", Some(RACE)).await;
    assert_eq!(status, 201);
    let id = race["id"].as_str().unwrap();
    let route = format!("/races/{id}");
    assert_eq!(
        request(addr, "POST", &format!("{route}/join"), Some(JOIN_ALICE))
            .await
            .0,
        200
    );
    assert_eq!(
        request(
            addr,
            "POST",
            &format!("{route}/join"),
            Some(r#"{"player":"bob"}"#)
        )
        .await
        .0,
        200
    );
    assert_eq!(
        request(addr, "POST", &format!("{route}/start"), None)
            .await
            .0,
        200
    );
    assert_eq!(
        request(addr, "POST", &format!("{route}/finish"), Some(FINISH_ALICE))
            .await
            .0,
        200
    );
    let (_, race_state) = request(addr, "GET", &route, None).await;
    let (_, results) = request(addr, "GET", &format!("{route}/results"), None).await;
    assert_eq!(results["standings"][0]["player"], json!("alice"));
    stop_server(server).await;

    // Simulate an interruption after staging but before replacement.
    std::fs::write(state.join("state.json.tmp"), b"uncommitted").unwrap();
    let (addr, server) = spawn_durable(&state).await;
    assert!(!state.join("state.json.tmp").exists());
    assert_eq!(
        request(addr, "GET", "/releases", None).await,
        (200, releases)
    );
    assert_eq!(
        request(addr, "GET", "/releases/2.0.0/report", None).await,
        (200, report)
    );
    assert_eq!(request(addr, "GET", &route, None).await, (200, race_state));
    assert_eq!(
        request(addr, "GET", &format!("{route}/results"), None).await,
        (200, results)
    );
    assert_eq!(
        request(addr, "POST", &format!("{route}/finish"), Some(FINISH_ALICE))
            .await
            .0,
        422
    );
    let finish_bob = r#"{"player":"bob","crossed":["cp-1"],"elapsed_ms":4000}"#;
    assert_eq!(
        request(addr, "POST", &format!("{route}/finish"), Some(finish_bob))
            .await
            .0,
        200
    );
    let (_, results) = request(addr, "GET", &format!("{route}/results"), None).await;
    assert_eq!(results["standings"][0]["player"], json!("bob"));
    let (status, next) = request(addr, "POST", "/races", Some(RACE)).await;
    assert_eq!(status, 201);
    assert_ne!(next["id"], race["id"]);
    stop_server(server).await;
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn failed_writes_do_not_mutate_live_or_restarted_state() {
    let root = temp_package_dir("write-failure");
    let state = root.join("state");
    let package = root.join("release");
    write_package(&package, 1, 0, 0);
    let (addr, server) = spawn_durable(&state).await;
    let publish_body = publish_body(&package);
    assert_eq!(
        request(addr, "POST", "/publish", Some(&publish_body))
            .await
            .0,
        201
    );
    let (_, releases) = request(addr, "GET", "/releases", None).await;
    let (status, race) = request(addr, "POST", "/races", Some(RACE)).await;
    assert_eq!(status, 201);
    let route = format!("/races/{}", race["id"].as_str().unwrap());
    let snapshot = std::fs::read(state.join("state.json")).unwrap();

    // Block creation of the staging file, independent of UID or umask.
    let obstruction = state.join("state.json.tmp");
    std::fs::create_dir(&obstruction).unwrap();
    assert_eq!(
        request(addr, "POST", "/releases/1.0.0/revoke", None)
            .await
            .0,
        503
    );
    assert_eq!(
        request(addr, "POST", &format!("{route}/join"), Some(JOIN_ALICE))
            .await
            .0,
        503
    );
    assert_eq!(request(addr, "POST", "/races", Some(RACE)).await.0, 503);
    assert_eq!(
        request(addr, "GET", "/releases", None).await,
        (200, releases.clone())
    );
    assert_eq!(
        request(addr, "GET", &route, None).await,
        (200, race.clone())
    );
    assert_eq!(std::fs::read(state.join("state.json")).unwrap(), snapshot);
    std::fs::remove_dir(&obstruction).unwrap();
    stop_server(server).await;

    let (addr, server) = spawn_durable(&state).await;
    assert_eq!(
        request(addr, "GET", "/releases", None).await,
        (200, releases)
    );
    assert_eq!(request(addr, "GET", &route, None).await, (200, race));
    assert_eq!(
        request(addr, "POST", &format!("{route}/join"), Some(JOIN_ALICE))
            .await
            .0,
        200
    );
    let (status, next) = request(addr, "POST", "/races", Some(RACE)).await;
    assert_eq!(status, 201);
    assert_eq!(race_id_after_one_committed_create(&next), "race-1");
    stop_server(server).await;
    std::fs::remove_dir_all(root).unwrap();
}

fn race_id_after_one_committed_create(race: &Value) -> &str {
    race["id"].as_str().expect("race id")
}

#[tokio::test]
async fn filesystem_publishing_rejects_remote_forwarded_loopback() {
    let state = AppState::new();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let remote_peer = "192.0.2.10:12345".parse::<SocketAddr>().unwrap();
    let router = network_app_with_state(state)
        .layer(axum::Extension(axum::extract::ConnectInfo(remote_peer)));
    let server = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let body = r#"{"package_dir":"/tmp","permissions":[]}"#;
    let req = format!(
        "POST /publish HTTP/1.1\r\nHost: {addr}\r\nX-Forwarded-For: 127.0.0.1\r\n\
         Forwarded: for=127.0.0.1\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(req.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    assert!(response.starts_with("HTTP/1.1 403 "), "{response}");
    assert_eq!(request(addr, "GET", "/releases", None).await.0, 200);
    stop_server(server).await;
}

#[test]
fn corrupt_snapshot_does_not_start_an_empty_registry() {
    let root = temp_package_dir("corrupt-state");
    let state = root.join("state");
    drop(AppState::open(&state).unwrap());
    let path = state.join("state.json");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    options.open(&path).unwrap().write_all(b"{").unwrap();
    assert!(AppState::open(&state).is_err());
    assert_eq!(std::fs::read(path).unwrap(), b"{");
    std::fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn publish_list_compat_rollback_revoke_round_trip() {
    let addr = spawn_server().await;
    let dir = temp_package_dir("round-trip");
    write_package(&dir, 1, 0, 0);

    // publish
    let body = json!({
        "package_dir": Value::String(dir.to_string_lossy().into_owned()),
        "permissions": [
            { "kind": "provider_terms", "source": "provider:test/terms-v1" }
        ],
        "compatible_range": {
            "min": { "major": 1, "minor": 0, "patch": 0 },
            "max": { "major": 2, "minor": 0, "patch": 0 }
        }
    });
    let (status, record) = request(addr, "POST", "/publish", Some(&body.to_string())).await;
    assert_eq!(status, 201, "publish should create: {record}");
    assert_eq!(
        record["version"],
        json!({ "major": 1, "minor": 0, "patch": 0 })
    );
    assert_eq!(record["active"], json!(true));

    // list
    let (status, list) = request(addr, "GET", "/releases", None).await;
    assert_eq!(status, 200);
    assert_eq!(
        list["active"],
        json!({ "major": 1, "minor": 0, "patch": 0 })
    );
    assert_eq!(
        list["releases"].as_array().expect("releases array").len(),
        1
    );

    // compatibility check
    let (status, compat) = request(addr, "GET", "/releases/1.0.0/compat?player=1.5.0", None).await;
    assert_eq!(status, 200);
    assert_eq!(compat["compatible"], json!(true));
    let (status, compat_out) =
        request(addr, "GET", "/releases/1.0.0/compat?player=3.0.0", None).await;
    assert_eq!(status, 200);
    assert_eq!(compat_out["compatible"], json!(false));

    // rollback (still active; the call is idempotent and returns the record)
    let (status, rolled) = request(addr, "POST", "/releases/1.0.0/rollback", None).await;
    assert_eq!(status, 200);
    assert_eq!(rolled["active"], json!(true));

    // revoke
    let (status, revoked) = request(
        addr,
        "POST",
        "/releases/1.0.0/revoke",
        Some(r#"{"reason":"shipped a fix"}"#),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(revoked["status"], json!("revoked"));
    assert_eq!(revoked["revocation_reason"], json!("shipped a fix"));

    // the revoked release is no longer active
    let (status, list) = request(addr, "GET", "/releases", None).await;
    assert_eq!(status, 200);
    assert_eq!(list["active"], Value::Null);

    // report shows the counters
    let (status, report) = request(addr, "GET", "/releases/1.0.0/report", None).await;
    assert_eq!(status, 200);
    assert_eq!(report["status"], json!("revoked"));
}

#[tokio::test]
async fn scoring_round_trip_over_http() {
    let addr = spawn_server().await;

    // create a race session
    let create = json!({
        "track": {
            "checkpoints": [
                { "id": "cp-1", "min_time_ms": 1000 },
                { "id": "cp-2", "min_time_ms": 3000 }
            ],
            "max_time_ms": 60000
        },
        "max_players": 2
    });
    let (status, session) = request(addr, "POST", "/races", Some(&create.to_string())).await;
    assert_eq!(status, 201, "create race: {session}");
    let id = session["id"].as_str().expect("session id").to_string();
    assert_eq!(session["phase"], json!("lobby"));
    assert_eq!(session["max_players"], json!(2));

    // two players join
    let (status, _) = request(
        addr,
        "POST",
        &format!("/races/{id}/join"),
        Some(r#"{"player":"alice"}"#),
    )
    .await;
    assert_eq!(status, 200);
    let (status, joined) = request(
        addr,
        "POST",
        &format!("/races/{id}/join"),
        Some(r#"{"player":"bob"}"#),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(joined["players"], json!(["alice", "bob"]));

    // start
    let (status, started) = request(addr, "POST", &format!("/races/{id}/start"), None).await;
    assert_eq!(status, 200);
    assert_eq!(started["phase"], json!("running"));

    // a valid finish is accepted and recorded server-side
    let finish = json!({
        "player": "alice",
        "elapsed_ms": 5000,
        "crossed": ["cp-1", "cp-2"]
    });
    let (status, record) = request(
        addr,
        "POST",
        &format!("/races/{id}/finish"),
        Some(&finish.to_string()),
    )
    .await;
    assert_eq!(status, 200, "valid finish: {record}");
    assert_eq!(record["player"], json!("alice"));
    assert_eq!(record["elapsed_ms"], json!(5000));

    // a duplicate finish for the same player is rejected
    let (status, dup) = request(
        addr,
        "POST",
        &format!("/races/{id}/finish"),
        Some(&finish.to_string()),
    )
    .await;
    assert_eq!(status, 422, "duplicate finish: {dup}");
    assert!(dup["error"]
        .as_str()
        .expect("error message")
        .contains("already finished"));

    // a finish missing a checkpoint is rejected
    let missing = json!({
        "player": "bob",
        "elapsed_ms": 5000,
        "crossed": ["cp-1"]
    });
    let (status, err) = request(
        addr,
        "POST",
        &format!("/races/{id}/finish"),
        Some(&missing.to_string()),
    )
    .await;
    assert_eq!(status, 422);
    assert!(err["error"].as_str().expect("error").contains("cp-2"));

    // results come from server state: only alice has finished
    let (status, results) = request(addr, "GET", &format!("/races/{id}/results"), None).await;
    assert_eq!(status, 200);
    assert_eq!(results["phase"], json!("running"));
    let standings = results["standings"].as_array().expect("standings");
    assert_eq!(standings.len(), 1);
    assert_eq!(standings[0]["player"], json!("alice"));
    assert_eq!(standings[0]["place"], json!(1));
}

#[tokio::test]
async fn too_fast_finish_is_rejected_over_http() {
    let addr = spawn_server().await;
    let create = json!({
        "track": {
            "checkpoints": [ { "id": "cp-1", "min_time_ms": 3000 } ],
            "max_time_ms": null
        }
    });
    let (status, session) = request(addr, "POST", "/races", Some(&create.to_string())).await;
    assert_eq!(status, 201);
    let id = session["id"].as_str().expect("id").to_string();
    request(
        addr,
        "POST",
        &format!("/races/{id}/join"),
        Some(r#"{"player":"alice"}"#),
    )
    .await;
    request(addr, "POST", &format!("/races/{id}/start"), None).await;

    // elapsed below the 3000ms minimum
    let fast = json!({
        "player": "alice",
        "elapsed_ms": 1000,
        "crossed": ["cp-1"]
    });
    let (status, err) = request(
        addr,
        "POST",
        &format!("/races/{id}/finish"),
        Some(&fast.to_string()),
    )
    .await;
    assert_eq!(status, 422);
    assert!(err["error"].as_str().expect("error").contains("minimum"));
}

#[tokio::test]
async fn publish_duplicate_is_conflict() {
    let addr = spawn_server().await;
    let dir = temp_package_dir("dup");
    write_package(&dir, 1, 0, 0);
    let body = publish_body(&dir);
    let (first, _) = request(addr, "POST", "/publish", Some(&body)).await;
    assert_eq!(first, 201);
    let (second, err) = request(addr, "POST", "/publish", Some(&body)).await;
    assert_eq!(second, 409);
    assert!(err["error"]
        .as_str()
        .expect("error")
        .contains("already published"));
}

#[tokio::test]
async fn compat_validates_player_and_version() {
    let addr = spawn_server().await;
    let dir = temp_package_dir("compat");
    write_package(&dir, 1, 0, 0);
    let body = publish_body(&dir);
    request(addr, "POST", "/publish", Some(&body)).await;

    // missing player -> 400
    let (status, err) = request(addr, "GET", "/releases/1.0.0/compat", None).await;
    assert_eq!(status, 400);
    assert!(err["error"].as_str().expect("error").contains("player"));

    // unparseable player version -> 400
    let (status, err) = request(addr, "GET", "/releases/1.0.0/compat?player=abc", None).await;
    assert_eq!(status, 400);
    assert!(err["error"]
        .as_str()
        .expect("error")
        .contains("invalid player version"));

    // unknown release still returns a (incompatible) report, not an error
    let (status, report) = request(addr, "GET", "/releases/9.9.9/compat?player=1.0.0", None).await;
    assert_eq!(status, 200);
    assert_eq!(report["compatible"], json!(false));
}

#[tokio::test]
async fn report_unknown_release_is_not_found() {
    let addr = spawn_server().await;
    let (status, err) = request(addr, "GET", "/releases/9.9.9/report", None).await;
    assert_eq!(status, 404);
    assert!(err["error"].as_str().expect("error").contains("9.9.9"));
}

#[tokio::test]
async fn unknown_race_is_not_found() {
    let addr = spawn_server().await;
    let (status, err) = request(addr, "GET", "/races/nope/results", None).await;
    assert_eq!(status, 404);
    assert!(err["error"].as_str().expect("error").contains("nope"));
}

#[tokio::test]
async fn community_discover_install_launch_round_trip() {
    let addr = spawn_server().await;

    // List a release for discovery.
    let listing = json!({
        "id": "kart-racer",
        "release": {
            "name": "kart-racer",
            "version": { "major": 0, "minor": 1, "patch": 0 },
            "engine": { "major": 0, "minor": 1, "patch": 0 },
            "format_version": { "major": 0, "minor": 1, "patch": 0 },
            "entry_scene": "scenes/main.scene.json",
            "guest_profile": "native",
            "assets": []
        },
        "tags": ["racing"]
    });
    let (status, _) = request(
        addr,
        "POST",
        "/community/listings",
        Some(&listing.to_string()),
    )
    .await;
    assert_eq!(status, 201);

    // The catalog shows it.
    let (status, catalog) = request(addr, "GET", "/community/listings", None).await;
    assert_eq!(status, 200);
    assert_eq!(
        catalog["listings"]
            .as_array()
            .expect("listings array")
            .len(),
        1
    );

    // Discovery matches a compatible player (engine major 0, player engine
    // 0.2.0 >= release engine 0.1.0, matching format and guest profile).
    let discover = json!({
        "player": {
            "engine": { "major": 0, "minor": 2, "patch": 0 },
            "format_version": { "major": 0, "minor": 1, "patch": 0 },
            "guest_profile": "native"
        },
        "tags": ["racing"]
    });
    let (status, found) = request(
        addr,
        "POST",
        "/community/discover",
        Some(&discover.to_string()),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(found["matches"], json!(["kart-racer"]));

    // Install, then launch the install.
    let (status, install) = request(
        addr,
        "POST",
        "/community/install",
        Some(r#"{"id":"kart-racer"}"#),
    )
    .await;
    assert_eq!(status, 201);
    let install_id = install["install"]["id"].as_u64().expect("install id");
    let (status, launched) = request(
        addr,
        "POST",
        "/community/launch",
        Some(&json!({ "install_id": install_id }).to_string()),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(launched["manifest"]["name"], json!("kart-racer"));
}
