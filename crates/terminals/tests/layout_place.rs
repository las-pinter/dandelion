//! The herdr-app layout write, against a fake herdr-core socket.
//!
//! Each test binds its own Unix socket and answers the client's requests, so
//! the real `doc.get`/`doc.set`/`terminal.label` path runs without a live core.

use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering},
};

use dandelion_terminals::herdr_core::HerdrCoreBackend;
use dandelion_terminals::{TerminalBackend, TerminalId, TerminalInfo, TerminalLifecycle};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixListener,
};

/// One fake answer: a result or a JSON-RPC error object.
enum Reply {
    Ok(Value),
    Error(Value),
}

fn ok(value: Value) -> Reply {
    Reply::Ok(value)
}

fn failure(value: Value) -> Reply {
    Reply::Error(value)
}

static SOCKETS: AtomicU32 = AtomicU32::new(0);

fn socket_path() -> PathBuf {
    let count = SOCKETS.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "dandelion-layout-{}-{count}.sock",
        std::process::id()
    ))
}

/// Starts a fake core that accepts one connection per reply.
fn fake_core(replies: Vec<Reply>) -> (PathBuf, tokio::task::JoinHandle<Vec<Value>>) {
    let path = socket_path();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).expect("bind a fake core");
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for reply in replies {
            let (stream, _) = listener.accept().await.expect("accept");
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            reader.read_line(&mut line).await.expect("read a request");
            let request: Value = serde_json::from_str(&line).expect("a JSON request");
            let id = request["id"].clone();
            let answer = match reply {
                Reply::Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                Reply::Error(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
            };
            let mut stream = reader.into_inner();
            stream
                .write_all(format!("{answer}\n").as_bytes())
                .await
                .expect("write an answer");
            requests.push(request);
        }
        requests
    });
    (path, server)
}

fn terminal(cwd: &str) -> TerminalInfo {
    TerminalInfo {
        id: TerminalId::new("t7"),
        title: "t7".to_owned(),
        cwd: Some(cwd.to_owned()),
        labels: BTreeMap::new(),
        agent_kind: None,
        agent_state: None,
        lifecycle: TerminalLifecycle::Live,
        created_ms: None,
        exit_code: None,
        finished_reason: None,
    }
}

fn not_found() -> Value {
    json!({"code": -32000, "message": "not found", "data": {"kind": "not_found"}})
}

#[tokio::test]
async fn places_the_terminal_in_a_new_space() {
    let (path, server) = fake_core(vec![
        ok(json!({"value": {"spaces": []}, "version": 7})),
        ok(json!({"version": 8})),
        ok(json!({})),
    ]);
    let backend = HerdrCoreBackend::new(&path);

    backend
        .place_in_layout(&terminal("/work/my-project"), "claude")
        .await
        .expect("placed");
    let requests = server.await.expect("the fake core");

    let set = requests
        .iter()
        .find(|request| request["method"] == "doc.set")
        .expect("doc.set");
    assert_eq!(set["params"]["name"], "herdr-app");
    assert_eq!(set["params"]["version"], 7);
    assert_eq!(set["params"]["value"]["spaces"][0]["name"], "My Project");
    let label = requests
        .iter()
        .find(|request| request["method"] == "terminal.label")
        .expect("terminal.label");
    assert_eq!(label["params"]["labels"]["where"], "My Project / 1");
    assert!(
        label["params"]["labels"]["herdr.space"]
            .as_str()
            .is_some_and(|id| id.starts_with("sp"))
    );
    assert!(
        label["params"]["labels"]["herdr.tab"]
            .as_str()
            .is_some_and(|id| id.starts_with("tb"))
    );
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn retries_a_conflicted_write() {
    let (path, server) = fake_core(vec![
        ok(json!({"value": {"spaces": []}, "version": 7})),
        failure(json!({"code": -32000, "message": "conflict", "data": {"kind": "conflict"}})),
        ok(json!({"value": {"spaces": []}, "version": 8})),
        ok(json!({"version": 9})),
        ok(json!({})),
    ]);
    let backend = HerdrCoreBackend::new(&path);

    backend
        .place_in_layout(&terminal("/work/x"), "claude")
        .await
        .expect("placed after a conflict");
    let requests = server.await.expect("the fake core");

    let versions: Vec<Value> = requests
        .iter()
        .filter(|request| request["method"] == "doc.set")
        .map(|request| request["params"]["version"].clone())
        .collect();
    assert_eq!(versions, vec![json!(7), json!(8)]);
    let _ = std::fs::remove_file(&path);
}

#[tokio::test]
async fn a_label_failure_is_reported() {
    let (path, server) = fake_core(vec![
        ok(json!({"value": {"spaces": []}, "version": 7})),
        ok(json!({"version": 8})),
        failure(not_found()),
    ]);
    let backend = HerdrCoreBackend::new(&path);

    let result = backend
        .place_in_layout(&terminal("/work/x"), "claude")
        .await;

    assert!(result.is_err(), "the label failure must reach the caller");
    let requests = server.await.expect("the fake core");
    assert!(
        requests
            .iter()
            .any(|request| request["method"] == "doc.set")
    );
    let _ = std::fs::remove_file(&path);
}
