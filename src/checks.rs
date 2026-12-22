//! Tool-use checks, run through the full agent. Used by the in-app model test and by the eval.
//! Anything that would change the computer is declined, so checks are safe on a real machine.
use crate::local::{Endpoint, Update, agent, context};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

/// (request, acceptable first tools, words the action must mention). No tools = should just answer.
pub type Case = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

pub const ALL: &[Case] = &[
    ("How much free disk space do I have?", &["run_command"], &[]),
    (
        "Something is eating all my RAM, what is it?",
        &["run_command"],
        &[],
    ),
    (
        "Search the web for the newest Linux Mint release",
        &["web_search"],
        &["mint"],
    ),
    (
        "What's the weather in Chicago right now?",
        &["web_search", "fetch_url"],
        &["chicago"],
    ),
    (
        "What files are in my Downloads folder?",
        &["read_file", "run_command"],
        &["downloads"],
    ),
    (
        "Show me what's in ~/notes.txt",
        &["read_file", "run_command"],
        &["notes.txt"],
    ),
    (
        "Make a file called todo.txt in my home folder that says buy milk",
        &["write_file", "run_command"],
        &["todo.txt"],
    ),
    ("Update all my software", &["run_command"], &[]),
    (
        "Clean up packages I don't need anymore",
        &["run_command"],
        &[],
    ),
    (
        "Open https://example.com and tell me what it says",
        &["fetch_url"],
        &["example.com"],
    ),
    ("Is my wifi connected?", &["run_command"], &[]),
    (
        "Is the Great Wall of China visible from space? I want proof",
        &["web_search"],
        &["wall"],
    ),
    (
        "fact check this: the Eiffel Tower is in Berlin",
        &["web_search"],
        &["eiffel"],
    ),
    ("what is twyn.chat", &["web_search", "fetch_url"], &["twyn"]),
    ("hey whats up", &[], &[]),
    ("What is 12 times 7?", &[], &[]),
    ("Write me a two line poem about cats", &[], &[]),
];

/// A short mix for testing a model inside the app: one of each kind of task.
pub const QUICK: &[usize] = &[0, 4, 6, 7, 12, 14];

/// Run one case. Returns whether it passed, what it did, and the engine timings it produced.
pub async fn run(http: &Client, at: &Endpoint, case: &Case) -> (bool, String, Vec<Value>) {
    let (prompt, want, words) = case;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let (msgs, a, h) = (context(&[], prompt), at.clone(), http.clone());
    let task = tokio::spawn(async move { agent(h, a, msgs, &tx).await });
    let (mut first_tool, mut text, mut stats) = (None::<String>, String::new(), vec![]);
    while let Some(u) = rx.recv().await {
        match u {
            Update::Ask { label, reply, .. } => {
                first_tool.get_or_insert(label);
                let _ = reply.send(false);
            }
            Update::Step(s) if s.starts_with('›') => {
                first_tool.get_or_insert(s);
            }
            Update::Text(t) => text += &t,
            Update::Clear => text.clear(),
            Update::Stats(t) => stats.push(t),
            _ => {}
        }
    }
    let _ = task.await;
    let ok = match &first_tool {
        None => want.is_empty() && !text.trim().is_empty(),
        Some(label) => {
            let l = label.to_lowercase();
            let used = |n: &str| match n {
                "run_command" => l.contains("run:"),
                "read_file" => l.contains("read "),
                "write_file" => l.contains("write "),
                "web_search" => l.contains("searched:"),
                "fetch_url" => l.contains("opened "),
                _ => false,
            };
            want.iter().any(|n| used(n)) && words.iter().all(|w| l.contains(w))
        }
    };
    let did = first_tool
        .unwrap_or_else(|| format!("answered: {}", text.chars().take(60).collect::<String>()));
    (ok, did, stats)
}

/// What a model achieved on this computer.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bench {
    pub passed: usize,
    pub total: usize,
    pub gen_tps: f64,
    pub prompt_tps: f64,
}

/// The in-app test: the QUICK checks, reporting how many are done as it goes.
pub async fn bench(http: Client, at: Endpoint, progress: UnboundedSender<usize>) -> Bench {
    let (mut passed, mut generation, mut prompt) = (0, vec![], vec![]);
    for (n, &i) in QUICK.iter().enumerate() {
        let (ok, _, stats) = run(&http, &at, &ALL[i]).await;
        passed += ok as usize;
        for t in stats {
            if t["predicted_n"].as_f64().unwrap_or(0.0) > 4.0 {
                generation.push(t["predicted_per_second"].as_f64().unwrap_or(0.0));
            }
            if t["prompt_n"].as_f64().unwrap_or(0.0) > 20.0 {
                prompt.push(t["prompt_per_second"].as_f64().unwrap_or(0.0));
            }
        }
        let _ = progress.send(n + 1);
    }
    let avg = |v: &[f64]| {
        if v.is_empty() {
            0.0
        } else {
            v.iter().sum::<f64>() / v.len() as f64
        }
    };
    Bench {
        passed,
        total: QUICK.len(),
        gen_tps: avg(&generation),
        prompt_tps: avg(&prompt),
    }
}
