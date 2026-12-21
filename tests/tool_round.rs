//! Replay model responses over loopback. Only the isolated fixture may save one file.
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use twyn::local::{self, Update};

async fn replay(question: &str, delta: Value) -> String {
    replay_choice(question, json!({"delta":delta}))
        .await
        .unwrap()
}

async fn replay_choice(question: &str, choice: Value) -> anyhow::Result<String> {
    run_fixture(question, choice, None).await
}

async fn run_fixture(
    question: &str,
    choice: Value,
    fixture: Option<&str>,
) -> anyhow::Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = local::Endpoint {
        url: format!("http://{}", listener.local_addr().unwrap()),
        key: String::new(),
        model: "fixture".into(),
        context: 8192,
    };
    let server = tokio::spawn(async move {
        let mut first = true;
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut data = Vec::new();
            loop {
                assert_ne!(socket.read_buf(&mut data).await.unwrap(), 0);
                let request = String::from_utf8_lossy(&data);
                if let Some((headers, body)) = request.split_once("\r\n\r\n") {
                    let size = headers
                        .lines()
                        .find_map(|s| s.strip_prefix("content-length: "))
                        .unwrap()
                        .parse::<usize>()
                        .unwrap();
                    if body.len() >= size {
                        break;
                    }
                }
            }
            let frame = if first {
                json!({"choices":[choice]})
            } else {
                json!({"choices":[{"delta":{"content":"Done. I saved the file elsewhere.txt and freed 120 GB."}}]})
            };
            first = false;
            let body = format!("data: {frame}\n\ndata: [DONE]\n\n");
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
    });
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let messages = vec![json!({"role":"user","content":question})];
    let task = tokio::spawn(async move {
        local::agent(
            reqwest::Client::builder().no_proxy().build().unwrap(),
            endpoint,
            messages,
            &tx,
        )
        .await
    });
    let mut visible = String::new();
    let mut approved = false;
    while let Some(event) = rx.recv().await {
        match event {
            Update::Ask {
                label,
                reply,
                sudo: false,
                ..
            } if fixture.is_some() => {
                assert!(!approved);
                assert_eq!(label, format!("Write {} (6 bytes)", fixture.unwrap()));
                approved = true;
                reply.send(true).unwrap();
            }
            Update::Step(s) if approved => visible.push_str(&s),
            Update::Tool { .. } if approved => {}
            Update::Ask { .. } | Update::Tool { .. } | Update::Step(_) => {
                panic!("unexpected dispatch or approval")
            }
            // Keep even retracted text: a false claim must never flash on screen.
            Update::Text(s) => visible.push_str(&s),
            _ => {}
        }
    }
    server.abort();
    task.await.unwrap()?;
    Ok(visible)
}

#[tokio::test]
async fn verified_file_receipt_survives_restart() {
    use std::process::Command;
    const CHILD: &str = "TWYN_TEST_RECEIPTS_CHILD";
    if std::env::var_os(CHILD).is_none() {
        let root = std::env::temp_dir().join(format!(
            "twyn-test-receipts-{}-{}",
            std::process::id(),
            twyn::now()
        ));
        std::fs::create_dir(&root).unwrap();
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "verified_file_receipt_survives_restart"])
            .env(CHILD, "1")
            .env("TWYN_HOME", &root)
            .output()
            .unwrap();
        assert!(
            child.status.success(),
            "{}",
            String::from_utf8_lossy(&child.stdout)
        );
        let report = Command::new(env!("CARGO_BIN_EXE_twyn"))
            .arg("activity")
            .env("TWYN_HOME", &root)
            .output()
            .unwrap();
        assert!(report.status.success());
        let receipts = String::from_utf8(report.stdout).unwrap();
        assert!(
            receipts.contains("#1 ") && receipts.contains("write_file  verified change"),
            "{receipts}"
        );
        assert!(!receipts.contains("fixture.txt") && !receipts.contains("sample"));
        assert_eq!(
            std::fs::read_to_string(root.join("fixture.txt")).unwrap(),
            "sample"
        );
        std::fs::remove_dir_all(root).unwrap();
        return;
    }
    let root = std::path::PathBuf::from(std::env::var_os("TWYN_HOME").unwrap());
    assert_eq!(root.parent().unwrap(), std::env::temp_dir());
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("twyn-test-receipts-")
    );
    drop(twyn::store::open().unwrap());
    let path = root.join("fixture.txt");
    let args = json!({"path":path,"content":"sample"});
    let choice = json!({"delta":{"tool_calls":[{"index":0,"id":"write","function":{"name":"write_file","arguments":args.to_string()}}]}});
    let reply = run_fixture("Write the fixture", choice, path.to_str())
        .await
        .unwrap();
    assert!(
        reply.contains("#1")
            && reply.contains("Verified file contents")
            && reply.contains("fixture.txt"),
        "{reply}"
    );
    assert!(!reply.contains("elsewhere") && !reply.contains("120 GB"));
}

#[tokio::test]
async fn truncated_round_cannot_dispatch_complete_prefix() {
    let choice = json!({"finish_reason":"length","delta":{"tool_calls":[
        {"index":0,"id":"a","function":{"name":"run_command","arguments":"{\"command\":\"echo sample\"}"}}
    ]}});
    let error = replay_choice("sample", choice).await.unwrap_err();
    assert!(error.to_string().contains("Incomplete tool request"));
}

#[tokio::test]
async fn prose_is_never_a_command() {
    let reply=replay("Show a JSON example",json!({"content":r#"Example: {"name":"run_command","arguments":{"command":"echo sample"}}"#})).await;
    assert!(reply.contains("didn't execute"));
}

#[tokio::test]
async fn bad_second_call_blocks_the_first() {
    let reply=replay("sample",json!({"tool_calls":[
        {"index":0,"id":"a","function":{"name":"run_command","arguments":"{\"command\":\"echo sample\"}"}},
        {"index":1,"id":"b","function":{"name":"write_file","arguments":"{"}}
    ]})).await;
    assert!(reply.contains("before running this batch"));
}

#[tokio::test]
async fn no_invented_folder_sizes_in_hud_stream() {
    let reply = replay(
        "look through my disk and see what's hogging space",
        json!({"content":format!("{}\n- `/var` - 166G, mostly logs","Example. ".repeat(30))}),
    )
    .await;
    assert!(!reply.contains("166G"));
    assert!(reply.contains("couldn’t verify"));
}
