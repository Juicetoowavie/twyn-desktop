use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use twyn::{abilities, local, research::Depth};

// Run with an isolated search provider and preferences. Neither the model
// nor the search engine needs a network connection beyond loopback.
#[tokio::test]
async fn research_requests() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    if std::env::var_os("TWYN_TEST_RESEARCH_CHILD").is_none() {
        let server = tokio::spawn(async move {
            let mut searches = 0;
            loop {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                let mut buf = [0; 4096];
                loop {
                    let n = stream.read(&mut buf).await.unwrap();
                    assert_ne!(n, 0);
                    request.extend_from_slice(&buf[..n]);
                    let header = String::from_utf8_lossy(&request);
                    if let Some((head, body)) = header.split_once("\r\n\r\n") {
                        let size = head
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length: "))
                            .and_then(|n| n.parse().ok())
                            .unwrap_or(0usize);
                        if body.len() >= size {
                            break;
                        }
                    }
                }
                let request = String::from_utf8_lossy(&request);
                let body = if request.starts_with("GET /search?") {
                    searches += 1;
                    // The first deep round returns only snippets. The model
                    // requests a fourth query before a page can be opened.
                    let link = if (3..=5).contains(&searches) {
                        "http://source.example/article"
                    } else {
                        "https://source.example/article"
                    };
                    json!({"results":[{"title":"Example","url":link,"content":"sample"}]})
                        .to_string()
                } else {
                    let delta = if request.contains("Answer my original request naturally") {
                        assert!(request.contains("Declined:"));
                        assert!(!request.contains("\"tools\":[{"));
                        json!({"content":"You declined to open the page, so I only have the search snippets."})
                    } else if request.contains("3 searches attempted") {
                        assert!(request.contains("focused new queries"));
                        json!({"tool_calls":[{"index":0,"id":"gap","function":{"name":"web_search","arguments":"{\"query\":\"sample alternative evidence\"}"}}]})
                    } else if request.contains("\"role\":\"tool\"") {
                        json!({"content":"sample"})
                    } else {
                        json!({"tool_calls":[{"index":0,"id":"s","function":{"name":"web_search","arguments":"{\"query\":\"sample\"}"}}]})
                    };
                    format!(
                        "data: {}\n\ndata: [DONE]\n\n",
                        json!({"choices":[{"delta":delta}]})
                    )
                };
                stream.write_all(format!("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",body.len()).as_bytes()).await.unwrap();
                if request.contains("Answer my original request naturally") {
                    assert!(matches!(searches, 2 | 6));
                } else if request.contains("\"role\":\"tool\"") {
                    assert!(matches!(searches, 1 | 5));
                }
                if searches == 6 && request.contains("Answer my original request naturally") {
                    return searches;
                }
            }
        });
        let root = std::env::temp_dir().join(format!(
            "twyn-research-{}-{}",
            std::process::id(),
            twyn::now()
        ));
        std::fs::create_dir(&root).unwrap();
        let mut child = tokio::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "research_requests"])
            .env("TWYN_SEARXNG", &url)
            .env("TWYN_TEST_RESEARCH_CHILD", "1")
            .env("TWYN_HOME", &root)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(10), child.wait())
                .await
                .unwrap()
                .unwrap()
                .success()
        );
        assert_eq!(
            tokio::time::timeout(std::time::Duration::from_secs(1), server)
                .await
                .unwrap()
                .unwrap(),
            6
        );
        std::fs::remove_dir_all(root).unwrap();
        return;
    }
    assert!(
        twyn::engine::data_dir()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("twyn-research-")
    );
    let db = twyn::store::open().unwrap();
    abilities::set(&db, "fetch_url", abilities::Mode::Ask).unwrap();
    for depth in [Depth::Quick, Depth::Standard, Depth::Deep] {
        twyn::research::save(&db, depth).unwrap();
        let endpoint = local::Endpoint {
            url: std::env::var("TWYN_SEARXNG").unwrap(),
            key: String::new(),
            model: "test".into(),
            context: 8192,
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let agent = tokio::spawn(async move {
            local::agent(
                reqwest::Client::builder().no_proxy().build().unwrap(),
                endpoint,
                vec![json!({"role":"user","content":"sample"})],
                &tx,
            )
            .await
        });
        let (mut queries, mut approvals) = (0, 0);
        while let Some(event) = rx.recv().await {
            match event {
                local::Update::Activity(twyn::tools::Activity::Visit { .. }) => queries += 1,
                local::Update::Ask { reply, label, .. } => {
                    assert!(label.contains("source.example"));
                    approvals += 1;
                    reply.send(false).unwrap();
                }
                _ => {}
            }
        }
        agent.await.unwrap().unwrap();
        assert_eq!(queries, if depth == Depth::Deep { 4 } else { 1 });
        assert_eq!(approvals, usize::from(depth != Depth::Quick));
    }
}
