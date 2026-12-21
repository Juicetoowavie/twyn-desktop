//! Replay model responses over loopback. Never approve any tool in this test.
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use twyn::local::{self, Update};

async fn replay(question: &str, delta: Value) -> String {
    replay_choice(question, json!({"delta":delta}))
        .await
        .unwrap()
}

async fn replay_choice(question: &str, choice: Value) -> anyhow::Result<String> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = local::Endpoint {
        url: format!("http://{}", listener.local_addr().unwrap()),
        key: String::new(),
        model: "fixture".into(),
        context: 8192,
    };
    let server = tokio::spawn(async move {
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
            let body = format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices":[choice]}));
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
    while let Some(event) = rx.recv().await {
        match event {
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
