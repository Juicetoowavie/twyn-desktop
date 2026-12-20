//! Model servers the user already runs on this computer (TabbyAPI, Ollama, LM Studio). Twyn
//! can use their models directly: no second download, no second copy in memory, and formats
//! Twyn's own engine can't run (like EXL3 on TabbyAPI) at their full speed.
use crate::models::CatalogModel;
use reqwest::Client;
use serde_json::Value;
use std::{sync::Mutex, time::Duration};

/// A model served by another app on this computer.
#[derive(Debug, Clone)]
pub struct Found {
    /// Twyn's id for it, like "tabbyapi:qwen4-35b-a3b-exl3".
    pub id: String,
    /// The name the server knows it by.
    pub api_model: String,
    pub url: String,
    /// The app serving it, like "TabbyAPI".
    pub app: &'static str,
    /// Size on disk when the server reports it.
    pub bytes: u64,
    /// Whether the server is on this computer, rather than somewhere on the network.
    pub local: bool,
    /// How many tokens it holds at once, when the server says; a safe default otherwise.
    pub context: u32,
}

/// Whether a server address belongs to this computer: only one of its own addresses can be
/// claimed for a local socket. (A Tailscale address of this machine counts; another's doesn't.)
fn is_local(url: &str) -> bool {
    let host = url
        .split("://")
        .last()
        .unwrap_or(url)
        .rsplit_once(':')
        .map_or(url, |(h, _)| h)
        .trim_matches(['[', ']']);
    host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback() || std::net::UdpSocket::bind((ip, 0)).is_ok())
}

#[test]
fn local_addresses() {
    assert!(is_local("http://127.0.0.1:5000"));
    assert!(is_local("http://localhost:11434"));
    assert!(!is_local("http://203.0.113.9:5000"));
}

static FOUND: Mutex<Vec<Found>> = Mutex::new(Vec::new());

pub fn found() -> Vec<Found> {
    FOUND.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

pub fn get(id: &str) -> Option<Found> {
    found().into_iter().find(|f| f.id == id)
}

/// Where to look: the usual local addresses, plus TabbyAPI's own config if it has one.
fn candidates() -> Vec<(String, &'static str)> {
    let mut out = vec![
        ("http://127.0.0.1:5000".to_string(), "TabbyAPI"),
        ("http://127.0.0.1:11434".to_string(), "Ollama"),
        ("http://127.0.0.1:1234".to_string(), "LM Studio"),
    ];
    if let Ok(host) = std::env::var("OLLAMA_HOST") {
        let host = host.trim_start_matches("http://").trim_end_matches('/');
        out.push((format!("http://{host}"), "Ollama"));
    }
    // TabbyAPI may listen on another address (for example a Tailscale IP).
    let config = dirs::home_dir()
        .unwrap_or_default()
        .join("tabbyAPI/config.yml");
    if let Ok(text) = std::fs::read_to_string(config) {
        let field = |name: &str| {
            text.lines()
                .find_map(|l| l.trim().strip_prefix(&format!("{name}:")))
                .map(|v| v.trim().trim_matches(['"', '\'']).to_string())
        };
        if let (Some(host), Some(port)) = (field("host"), field("port")) {
            let host = if host == "0.0.0.0" {
                "127.0.0.1".into()
            } else {
                host
            };
            out.push((format!("http://{host}:{port}"), "TabbyAPI"));
        }
    }
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// Look for running servers and the chat models they offer. Quick: each check gives up
/// within a second. Models that run in someone else's cloud are skipped, since Twyn keeps
/// conversations on this computer.
pub async fn detect(http: &Client) -> Vec<Found> {
    // All checks run at once; each gives up within a second.
    let checks: Vec<_> = candidates()
        .into_iter()
        .map(|(url, app)| {
            let http = http.clone();
            tokio::spawn(async move {
                let reply = http
                    .get(format!("{url}/v1/models"))
                    .timeout(Duration::from_millis(900))
                    .send()
                    .await
                    .ok()?;
                let v: Value = reply.error_for_status().ok()?.json().await.ok()?;
                Some((url, app, v))
            })
        })
        .collect();
    let mut replies = vec![];
    for c in checks {
        replies.push(c.await.ok().flatten());
    }
    let mut out = vec![];
    for (url, app, v) in replies.into_iter().flatten() {
        for m in v["data"].as_array().into_iter().flatten() {
            let Some(name) = m["id"].as_str() else {
                continue;
            };
            let low = name.to_lowercase();
            if low.contains("embed") || low.contains("cloud") || low.contains("rerank") {
                continue;
            }
            let id = format!("{}:{name}", app.to_lowercase().replace(' ', ""));
            if out.iter().any(|f: &Found| f.id == id) {
                continue;
            }
            out.push(Found {
                id,
                api_model: name.to_string(),
                url: url.clone(),
                app,
                bytes: m["meta"]["size"].as_u64().unwrap_or(0),
                local: is_local(&url),
                context: ["max_model_len", "context_length"]
                    .iter()
                    .find_map(|k| m[k].as_u64())
                    .or(m["meta"]["n_ctx"].as_u64())
                    .map_or(4_096, |c| c.min(u32::MAX as u64) as u32),
            });
        }
    }
    *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = out.clone();
    out
}

/// The model the user already runs that Twyn should suggest first: the biggest one, which
/// on a machine like this is usually the one they chose to keep loaded.
pub fn best() -> Option<Found> {
    found().into_iter().max_by_key(|f| f.bytes)
}

/// How a found model is shown among Twyn's own choices.
pub fn as_choice(f: &Found) -> CatalogModel {
    CatalogModel {
        id: f.id.clone(),
        label: format!("{} · {}", f.api_model, f.app),
        title: "The Resident".into(),
        blurb: if f.local {
            format!(
                "Already running on this computer through {}. Ready right now with no download, \
                 at the speed you tuned it for, and shared with your other apps instead of loaded twice.",
                f.app
            )
        } else {
            format!(
                "Served by {} on another computer ({}). Ready with no download, but your messages \
                 and Me page travel over your network to it.",
                f.app,
                f.url.split("://").last().unwrap_or(&f.url)
            )
        },
        shape: "icosahedron".into(),
        color: "#9fe0ff".into(),
        bytes: f.bytes,
        sources: format!("Served by {}. Handiness: Twyn's own tool tests.", f.app),
        ..Default::default()
    }
}
