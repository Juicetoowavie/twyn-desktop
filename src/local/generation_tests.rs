use super::*;

struct Fixture<'a>(Option<std::slice::Chunks<'a, u8>>);

impl ReplyReader for Fixture<'_> {
    async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>> {
        match &mut self.0 {
            Some(chunks) => Ok(chunks.next().map(<[u8]>::to_vec)),
            None => std::future::pending().await,
        }
    }
}

async fn fixture(s: &str) -> Result<(String, Vec<Value>, bool)> {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    read_stream(
        Fixture(Some(s.as_bytes().chunks(7))),
        Show::Never,
        &tx,
        IDLE_LIMIT,
    )
    .await
}

const TEXT: &str = "data: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}]}\r\n\r\n";
const CALL: &str = r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"abc","function":{"name":"read_file","arguments":"{\"path\":\"fixture\"}"}}]}}]}

"#;

#[tokio::test]
async fn rejects_abnormal_finishes_even_after_valid_json() {
    for prefix in [TEXT, CALL] {
        assert!(fixture(prefix).await.is_err());
        for reason in ["length", "content_filter", "error", "cancelled"] {
            let end = json!({"choices":[{"delta":{},"finish_reason":reason}]});
            let input = format!("{prefix}data: {end}\n\ndata: [DONE]\n\n");
            assert!(fixture(&input).await.is_err());
        }
    }
}

#[tokio::test]
async fn rejects_partial_siblings_and_unterminated_reasoning() {
    let part = json!({"choices":[{"delta":{"tool_calls":[{"index":1,
        "function":{"name":"read_file","arguments":"{"}}]},"finish_reason":"tool_calls"}]});
    let input = format!("{CALL}data: {part}\ndata: [DONE]\n");
    assert!(fixture(&input).await.is_err());
    let thinking = format!("{}data: [DONE]\n", TEXT.replace("hello", "<think>hmm"));
    assert!(fixture(&thinking).await.is_err());
}

#[tokio::test]
async fn accepts_done_or_successful_finish_and_usage_trailers() {
    let done = format!(": ping\r\n\r\n{TEXT}data:[DONE]");
    assert_eq!(fixture(&done).await.unwrap().0, "hello");
    let end = json!({"choices":[{"finish_reason":"tool_calls","delta":{}}]});
    let stats = json!({"choices":[],"usage":{"completion_tokens":10}});
    let input = format!("{CALL}data: {end}\n\ndata: {stats}\n");
    let calls = fixture(&input).await.unwrap().1;
    assert_eq!(calls[0]["function"]["arguments"]["path"], "fixture");
}

#[tokio::test]
async fn split_arguments_and_terminal_delta_are_assembled_before_dispatch() {
    let start = json!({"choices":[{"delta":{"tool_calls":[{
        "index":0, "function":{"name":"read_file","arguments":"{\"pa"}
    }]}, "finish_reason":null}]});
    let end = json!({"choices":[{"delta":{"tool_calls":[{
        "index":0, "function":{"arguments":"th\":\"fixture\"}"}
    }]}, "finish_reason":"tool_calls"}]});
    let input = format!("data: {start}\n\ndata: {end}\n\ndata: [DONE]\n");
    let calls = fixture(&input).await.unwrap().1;
    assert_eq!(calls[0]["function"]["arguments"], json!({"path":"fixture"}));
    let extra = format!("data: {start}\ndata: {end}\n{TEXT}data: [DONE]\n");
    assert!(fixture(&extra).await.is_err());
}

#[tokio::test]
async fn stalled_reader_times_out() {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let result = read_stream(Fixture(None), Show::Never, &tx, Duration::from_millis(1)).await;
    assert!(result.unwrap_err().to_string().contains("idle timeout"));
}

#[test]
fn context_keeps_pairs_and_rejects_irreducible_requests() {
    let mut body = json!({"max_tokens":400,"tools":[],"messages":[
        {"role":"user","content":"fixture"},
        {"role":"assistant","tool_calls":[{"id":"a"},{"id":"b"}]},
        {"role":"tool","tool_call_id":"a","content":"界".repeat(5000)},
        {"role":"tool","tool_call_id":"b","content":"recent"},
    ]});
    let original = body.clone();
    fit_request(&mut body, 1024).unwrap();
    assert_eq!(body["messages"][1], original["messages"][1]);
    assert_eq!(body["messages"][2]["tool_call_id"], "a");
    assert_eq!(body["messages"][3], original["messages"][3]);
    assert!(request_tokens(&body) + body["max_tokens"].as_u64().unwrap() <= 1024);
    body["tools"] = json!(["x".repeat(4000)]);
    assert!(fit_request(&mut body, 1024).is_err());
}

#[test]
fn older_results_are_shortened_first_and_reply_budget_can_shrink() {
    let mut messages = vec![json!({"role":"tool","content":"x".repeat(2000)}); 3];
    let recent = messages[1..].to_vec();
    assert_eq!(shorten_results(&mut messages, 9000, 2), 1);
    assert_eq!(messages[1..], recent);
    let mut body = json!({"max_tokens":400,"messages":[{"role":"user","content":"input"}]});
    fit_request(&mut body, 300).unwrap();
    assert_eq!(
        request_tokens(&body) + body["max_tokens"].as_u64().unwrap(),
        300
    );
}
