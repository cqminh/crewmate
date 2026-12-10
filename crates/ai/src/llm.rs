//! Lớp LLM chung: phần còn lại của hệ thống chỉ nói chuyện với [`LlmClient`], không biết nhà cung cấp nào
//! đứng sau. Mỗi kiểu API là 1 client: [`OllamaClient`] (API gốc của Ollama), [`OpenAiClient`] (Chat Completions —
//! OpenAI, Gemini, DeepSeek, OpenRouter…), [`AnthropicClient`] (Messages API của Claude).
//! Client không tự thử lại: thử lại / đổi key / đổi nhà cung cấp do [`crate::Llm`] lo.

use std::{collections::VecDeque, future::Future, pin::Pin, sync::Mutex, time::Duration};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crewmate_kernel::SecretString;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Mô tả 1 công cụ cho LLM (JSON Schema của tham số).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ToolCall {
    pub name: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Message {
    System {
        content: String,
    },
    User {
        content: String,
    },
    Assistant {
        content: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        tool_calls: Vec<ToolCall>,
        /// Câu trả lời gốc của nhà cung cấp ([`ChatResponse::raw`]), gửi lại nguyên vẹn ở lượt sau
        /// (Claude cần giữ khối thinking + id công cụ). Lịch sử cũ / nhà cung cấp khác: `None`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raw: Option<Value>,
    },
    /// Kết quả 1 công cụ trả cho LLM.
    Tool {
        name: String,
        content: String,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatRequest {
    pub messages: Vec<Message>,
    pub tools: Vec<ToolSpec>,
    /// 0..1 — trả lời khách nên thấp để ổn định.
    pub temperature: f32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub tokens_in: i64,
    pub tokens_out: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatResponse {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: TokenUsage,
    /// Dữ liệu gốc cần gửi lại cùng tin assistant (xem [`Message::Assistant`]), dạng `{"anthropic": [...]}`.
    pub raw: Option<Value>,
}

impl ChatResponse {
    /// Câu trả lời chữ, không gọi công cụ.
    pub fn text(content: impl Into<String>) -> Self {
        Self {
            content: content.into(),
            ..Self::default()
        }
    }

    /// Gọi 1 công cụ.
    pub fn tool(name: impl Into<String>, arguments: Value) -> Self {
        Self {
            tool_calls: vec![ToolCall {
                name: name.into(),
                arguments,
            }],
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmError {
    /// Mã HTTP nếu có (401 = sai key, 429 = nhà cung cấp giới hạn).
    pub status: Option<u16>,
    /// Đã cắt ngắn, không chứa key.
    pub message: String,
}

impl std::fmt::Display for LlmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.status {
            Some(s) => write!(f, "HTTP {s}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for LlmError {}

impl LlmError {
    fn new(status: Option<u16>, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }

    /// Lỗi tạm (mạng, 5xx, 429): thử lại cùng chỗ có thể được.
    pub fn is_transient(&self) -> bool {
        self.status.is_none_or(|s| s >= 500 || s == 429)
    }

    /// Lỗi do key / model của chỗ đang gọi (sai key, hết quyền, không có model): chỗ khác có thể được.
    pub fn is_endpoint(&self) -> bool {
        matches!(self.status, Some(401..=404))
    }
}

pub trait LlmClient: Send + Sync {
    fn chat<'a>(&'a self, req: &'a ChatRequest) -> BoxFuture<'a, Result<ChatResponse, LlmError>>;
}

// ---------- HTTP chung ----------

fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(90))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("dựng được client HTTP")
}

/// POST JSON, trả JSON. Lỗi đã cắt ngắn và không chứa key.
async fn post_json(
    req: reqwest::RequestBuilder,
    body: &Value,
    who: &str,
) -> Result<Value, LlmError> {
    let res =
        req.json(body).send().await.map_err(|e| {
            LlmError::new(None, format!("không gọi được {who}: {}", e.without_url()))
        })?;
    let status = res.status();
    if status.is_success() {
        return res.json().await.map_err(|_| {
            LlmError::new(
                Some(status.as_u16()),
                format!("{who} trả về dữ liệu không đọc được"),
            )
        });
    }
    let text: String = res
        .text()
        .await
        .unwrap_or_default()
        .chars()
        .take(300)
        .collect();
    Err(LlmError::new(Some(status.as_u16()), text))
}

/// Id công cụ cho nhà cung cấp cần ghép lời gọi ↔ kết quả. Kết quả công cụ đến theo đúng thứ tự lời gọi
/// (vòng chạy agent đẩy lần lượt), nên ghép theo hàng đợi.
#[derive(Default)]
struct CallIds {
    pending: VecDeque<String>,
    seq: usize,
}

impl CallIds {
    fn fresh(&mut self) -> String {
        self.seq += 1;
        let id = format!("call_{}", self.seq);
        self.pending.push_back(id.clone());
        id
    }

    fn known(&mut self, id: &str) {
        self.pending.push_back(id.to_owned());
    }

    fn next_result(&mut self) -> String {
        self.pending.pop_front().unwrap_or_else(|| {
            self.seq += 1;
            format!("call_{}", self.seq)
        })
    }
}

fn parse_arguments(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
        Value::Null => json!({}),
        v => v.clone(),
    }
}

// ---------- Ollama (Cloud hoặc tự host) ----------

pub const OLLAMA_CLOUD_URL: &str = "https://ollama.com";

/// API gốc của Ollama: `POST /api/chat` (có tools). Ollama Cloud cần key; Ollama tự host thì không.
pub struct OllamaClient {
    http: reqwest::Client,
    base_url: String,
    model: String,
    api_key: Option<SecretString>,
}

impl OllamaClient {
    pub fn new(base_url: &str, model: &str, api_key: Option<SecretString>) -> Self {
        Self {
            http: http_client(),
            base_url: base_url.trim_end_matches('/').to_owned(),
            model: model.to_owned(),
            api_key,
        }
    }

    fn body(&self, req: &ChatRequest) -> Value {
        let messages: Vec<Value> = req
            .messages
            .iter()
            .map(|m| match m {
                Message::System { content } => json!({ "role": "system", "content": content }),
                Message::User { content } => json!({ "role": "user", "content": content }),
                Message::Assistant {
                    content, tool_calls, ..
                } => {
                    let mut v = json!({ "role": "assistant", "content": content });
                    if !tool_calls.is_empty() {
                        v["tool_calls"] = tool_calls
                            .iter()
                            .map(|c| json!({ "function": { "name": c.name, "arguments": c.arguments } }))
                            .collect();
                    }
                    v
                }
                Message::Tool { name, content } => {
                    json!({ "role": "tool", "tool_name": name, "content": content })
                }
            })
            .collect();
        let mut body = json!({
            "model": self.model,
            "messages": messages,
            "stream": false,
            // Trả lời chat bán hàng không cần suy luận dài → nhanh + rẻ hơn.
            "think": false,
            "options": { "temperature": req.temperature },
        });
        if !req.tools.is_empty() {
            body["tools"] = req
                .tools
                .iter()
                .map(|t| json!({ "type": "function", "function": t }))
                .collect();
        }
        body
    }

    async fn chat_inner(&self, req: &ChatRequest) -> Result<ChatResponse, LlmError> {
        let mut http = self.http.post(format!("{}/api/chat", self.base_url));
        if let Some(key) = &self.api_key {
            http = http.bearer_auth(key.expose());
        }
        parse_ollama(&post_json(http, &self.body(req), "Ollama").await?)
    }
}

fn parse_ollama(j: &Value) -> Result<ChatResponse, LlmError> {
    let m = j
        .get("message")
        .ok_or_else(|| LlmError::new(None, "Ollama trả về thiếu message"))?;
    let tool_calls = m["tool_calls"]
        .as_array()
        .map(|calls| {
            calls
                .iter()
                .map(|c| ToolCall {
                    name: c["function"]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    arguments: parse_arguments(&c["function"]["arguments"]),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(ChatResponse {
        content: m["content"].as_str().unwrap_or_default().to_owned(),
        tool_calls,
        usage: TokenUsage {
            tokens_in: j["prompt_eval_count"].as_i64().unwrap_or(0),
            tokens_out: j["eval_count"].as_i64().unwrap_or(0),
        },
        raw: None,
    })
}

impl LlmClient for OllamaClient {
    fn chat<'a>(&'a self, req: &'a ChatRequest) -> BoxFuture<'a, Result<ChatResponse, LlmError>> {
        Box::pin(self.chat_inner(req))
    }
}

// ---------- Chat Completions (OpenAI, Gemini, DeepSeek, OpenRouter, Groq…) ----------

/// `POST {base_url}/chat/completions`, key gửi dạng Bearer.
pub struct OpenAiClient {
    http: reqwest::Client,
    base_url: String,
    model: String,
    api_key: Option<SecretString>,
}

impl OpenAiClient {
    pub fn new(base_url: &str, model: &str, api_key: Option<SecretString>) -> Self {
        Self {
            http: http_client(),
            base_url: base_url.trim_end_matches('/').to_owned(),
            model: model.to_owned(),
            api_key,
        }
    }

    fn body(&self, req: &ChatRequest) -> Value {
        let mut ids = CallIds::default();
        let messages: Vec<Value> = req
            .messages
            .iter()
            .map(|m| match m {
                Message::System { content } => json!({ "role": "system", "content": content }),
                Message::User { content } => json!({ "role": "user", "content": content }),
                Message::Assistant {
                    content, tool_calls, ..
                } => {
                    let mut v = json!({ "role": "assistant", "content": content });
                    if !tool_calls.is_empty() {
                        v["tool_calls"] = tool_calls
                            .iter()
                            .map(|c| {
                                json!({
                                    "id": ids.fresh(),
                                    "type": "function",
                                    "function": { "name": c.name, "arguments": c.arguments.to_string() },
                                })
                            })
                            .collect();
                    }
                    v
                }
                Message::Tool { content, .. } => {
                    json!({ "role": "tool", "tool_call_id": ids.next_result(), "content": content })
                }
            })
            .collect();
        let mut body = json!({
            "model": self.model,
            "messages": messages,
            "temperature": req.temperature,
        });
        if !req.tools.is_empty() {
            body["tools"] = req
                .tools
                .iter()
                .map(|t| json!({ "type": "function", "function": t }))
                .collect();
        }
        body
    }

    async fn chat_inner(&self, req: &ChatRequest) -> Result<ChatResponse, LlmError> {
        let mut http = self
            .http
            .post(format!("{}/chat/completions", self.base_url));
        if let Some(key) = &self.api_key {
            http = http.bearer_auth(key.expose());
        }
        parse_openai(&post_json(http, &self.body(req), "nhà cung cấp AI").await?)
    }
}

fn parse_openai(j: &Value) -> Result<ChatResponse, LlmError> {
    let m = &j["choices"][0]["message"];
    if !m.is_object() {
        return Err(LlmError::new(
            None,
            "nhà cung cấp AI trả về thiếu choices[0].message",
        ));
    }
    let tool_calls = m["tool_calls"]
        .as_array()
        .map(|calls| {
            calls
                .iter()
                .map(|c| ToolCall {
                    name: c["function"]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    arguments: parse_arguments(&c["function"]["arguments"]),
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(ChatResponse {
        content: m["content"].as_str().unwrap_or_default().to_owned(),
        tool_calls,
        usage: TokenUsage {
            tokens_in: j["usage"]["prompt_tokens"].as_i64().unwrap_or(0),
            tokens_out: j["usage"]["completion_tokens"].as_i64().unwrap_or(0),
        },
        raw: None,
    })
}

impl LlmClient for OpenAiClient {
    fn chat<'a>(&'a self, req: &'a ChatRequest) -> BoxFuture<'a, Result<ChatResponse, LlmError>> {
        Box::pin(self.chat_inner(req))
    }
}

// ---------- Anthropic (Claude) — Messages API ----------

pub const ANTHROPIC_VERSION: &str = "2026-10-21";
/// Đủ cho 1 câu trả lời chat + phần suy nghĩ của model; câu trả lời bán hàng ngắn hơn nhiều.
const ANTHROPIC_MAX_TOKENS: u32 = 8192;

/// `POST {base_url}/v1/messages`. Không gửi `temperature` (API 2026-10-21 không nhận).
pub struct AnthropicClient {
    http: reqwest::Client,
    base_url: String,
    model: String,
    api_key: Option<SecretString>,
}

impl AnthropicClient {
    pub fn new(base_url: &str, model: &str, api_key: Option<SecretString>) -> Self {
        Self {
            http: http_client(),
            base_url: base_url.trim_end_matches('/').to_owned(),
            model: model.to_owned(),
            api_key,
        }
    }

    fn body(&self, req: &ChatRequest) -> Value {
        let mut ids = CallIds::default();
        let mut system = Vec::new();
        let mut messages: Vec<Value> = Vec::new();
        for m in &req.messages {
            match m {
                Message::System { content } => system.push(content.as_str()),
                Message::User { content } => {
                    messages.push(json!({ "role": "user", "content": content }));
                }
                Message::Assistant {
                    content,
                    tool_calls,
                    raw,
                } => {
                    // Có bản gốc của Claude: gửi lại nguyên vẹn (giữ khối thinking, id công cụ thật).
                    let blocks = match raw.as_ref().and_then(|r| r["anthropic"].as_array()) {
                        Some(blocks) => {
                            for b in blocks {
                                if b["type"] == "tool_use"
                                    && let Some(id) = b["id"].as_str()
                                {
                                    ids.known(id);
                                }
                            }
                            blocks.clone()
                        }
                        None => {
                            let mut blocks = Vec::new();
                            if !content.trim().is_empty() {
                                blocks.push(json!({ "type": "text", "text": content }));
                            }
                            for c in tool_calls {
                                blocks.push(json!({
                                    "type": "tool_use", "id": ids.fresh(), "name": c.name, "input": c.arguments,
                                }));
                            }
                            blocks
                        }
                    };
                    if !blocks.is_empty() {
                        messages.push(json!({ "role": "assistant", "content": blocks }));
                    }
                }
                Message::Tool { content, .. } => {
                    let block = json!({ "type": "tool_result", "tool_use_id": ids.next_result(), "content": content });
                    // Nhiều kết quả công cụ liền nhau gộp vào 1 tin user.
                    match messages.last_mut() {
                        Some(last)
                            if last["role"] == "user"
                                && last["content"].as_array().is_some_and(|a| {
                                    a.iter().all(|b| b["type"] == "tool_result")
                                }) =>
                        {
                            last["content"].as_array_mut().expect("đã kiểm").push(block);
                        }
                        _ => messages.push(json!({ "role": "user", "content": [block] })),
                    }
                }
            }
        }
        let mut body = json!({
            "model": self.model,
            "max_tokens": ANTHROPIC_MAX_TOKENS,
            "messages": messages,
        });
        if !system.is_empty() {
            body["system"] = json!(system.join("\n\n"));
        }
        if !req.tools.is_empty() {
            body["tools"] = req
                .tools
                .iter()
                .map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.parameters }))
                .collect();
        }
        body
    }

    async fn chat_inner(&self, req: &ChatRequest) -> Result<ChatResponse, LlmError> {
        let mut http = self
            .http
            .post(format!("{}/v1/messages", self.base_url))
            .header("anthropic-version", ANTHROPIC_VERSION);
        if let Some(key) = &self.api_key {
            http = http.header("x-api-key", key.expose());
        }
        parse_anthropic(&post_json(http, &self.body(req), "Anthropic").await?)
    }
}

fn parse_anthropic(j: &Value) -> Result<ChatResponse, LlmError> {
    let blocks = j["content"]
        .as_array()
        .ok_or_else(|| LlmError::new(None, "Anthropic trả về thiếu content"))?;
    let mut content = String::new();
    let mut tool_calls = Vec::new();
    for b in blocks {
        match b["type"].as_str() {
            Some("text") => content.push_str(b["text"].as_str().unwrap_or_default()),
            Some("tool_use") => tool_calls.push(ToolCall {
                name: b["name"].as_str().unwrap_or_default().to_owned(),
                arguments: parse_arguments(&b["input"]),
            }),
            _ => {}
        }
    }
    let u = &j["usage"];
    let n = |k: &str| u[k].as_i64().unwrap_or(0);
    Ok(ChatResponse {
        content,
        tool_calls,
        usage: TokenUsage {
            tokens_in: n("input_tokens")
                + n("cache_read_input_tokens")
                + n("cache_creation_input_tokens"),
            tokens_out: n("output_tokens"),
        },
        raw: Some(json!({ "anthropic": blocks })),
    })
}

impl LlmClient for AnthropicClient {
    fn chat<'a>(&'a self, req: &'a ChatRequest) -> BoxFuture<'a, Result<ChatResponse, LlmError>> {
        Box::pin(self.chat_inner(req))
    }
}

// ---------- LLM giả cho test ----------

/// LLM giả theo kịch bản (như `FakeLlm` của flowerstore): trả lần lượt các câu đã nạp, ghi lại mọi yêu cầu.
/// Hết kịch bản → lỗi.
#[derive(Default)]
pub struct FakeLlm {
    script: Mutex<VecDeque<Result<ChatResponse, LlmError>>>,
    requests: Mutex<Vec<ChatRequest>>,
}

impl FakeLlm {
    pub fn new(script: impl IntoIterator<Item = Result<ChatResponse, LlmError>>) -> Self {
        Self {
            script: Mutex::new(script.into_iter().collect()),
            requests: Mutex::default(),
        }
    }

    pub fn push(&self, step: Result<ChatResponse, LlmError>) {
        self.script.lock().unwrap().push_back(step);
    }

    /// Các yêu cầu đã nhận, theo thứ tự.
    pub fn requests(&self) -> Vec<ChatRequest> {
        self.requests.lock().unwrap().clone()
    }
}

impl LlmClient for FakeLlm {
    fn chat<'a>(&'a self, req: &'a ChatRequest) -> BoxFuture<'a, Result<ChatResponse, LlmError>> {
        self.requests.lock().unwrap().push(req.clone());
        let next = self.script.lock().unwrap().pop_front();
        Box::pin(async move {
            next.unwrap_or_else(|| {
                Err(LlmError {
                    status: None,
                    message: "FakeLlm: hết kịch bản".into(),
                })
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ollama_body_and_parse() {
        let c = OllamaClient::new("https://ollama.com/", "m1", None);
        let body = c.body(&ChatRequest {
            messages: vec![
                Message::System {
                    content: "s".into(),
                },
                Message::Assistant {
                    content: String::new(),
                    tool_calls: vec![ToolCall {
                        name: "tim".into(),
                        arguments: json!({ "q": "hoa" }),
                    }],
                    raw: None,
                },
                Message::Tool {
                    name: "tim".into(),
                    content: "[]".into(),
                },
            ],
            tools: vec![ToolSpec {
                name: "tim".into(),
                description: "Tìm".into(),
                parameters: json!({ "type": "object" }),
            }],
            temperature: 0.2,
        });
        assert_eq!(c.base_url, "https://ollama.com");
        assert_eq!(body["model"], "m1");
        assert_eq!(
            body["messages"][1]["tool_calls"][0]["function"]["name"],
            "tim"
        );
        assert_eq!(body["messages"][2]["tool_name"], "tim");
        assert_eq!(body["tools"][0]["type"], "function");

        let r = parse_ollama(&json!({
            "message": { "role": "assistant", "content": "", "tool_calls": [
                { "function": { "name": "tim", "arguments": "{\"q\":\"hồng\"}" } }
            ] },
            "prompt_eval_count": 12, "eval_count": 3
        }))
        .unwrap();
        assert_eq!(r.tool_calls[0].arguments["q"], "hồng");
        assert_eq!(
            r.usage,
            TokenUsage {
                tokens_in: 12,
                tokens_out: 3
            }
        );
        assert!(parse_ollama(&json!({})).is_err());
    }

    fn tool_turn() -> ChatRequest {
        ChatRequest {
            messages: vec![
                Message::System {
                    content: "s".into(),
                },
                Message::User {
                    content: "hoa hồng?".into(),
                },
                Message::Assistant {
                    content: String::new(),
                    tool_calls: vec![
                        ToolCall {
                            name: "tim".into(),
                            arguments: json!({ "q": "hồng" }),
                        },
                        ToolCall {
                            name: "gia".into(),
                            arguments: json!({}),
                        },
                    ],
                    raw: None,
                },
                Message::Tool {
                    name: "tim".into(),
                    content: "[1]".into(),
                },
                Message::Tool {
                    name: "gia".into(),
                    content: "[2]".into(),
                },
            ],
            tools: vec![ToolSpec {
                name: "tim".into(),
                description: "Tìm".into(),
                parameters: json!({ "type": "object" }),
            }],
            temperature: 0.2,
        }
    }

    #[test]
    fn openai_body_pairs_tool_ids() {
        let c = OpenAiClient::new("https://api.openai.com/v1/", "m", None);
        let b = c.body(&tool_turn());
        let msgs = b["messages"].as_array().unwrap();
        assert_eq!(msgs[2]["tool_calls"][0]["id"], "call_1");
        assert_eq!(msgs[2]["tool_calls"][1]["function"]["arguments"], "{}");
        assert_eq!(msgs[3]["tool_call_id"], "call_1");
        assert_eq!(msgs[4]["tool_call_id"], "call_2");
        assert_eq!(b["tools"][0]["function"]["name"], "tim");

        let r = parse_openai(&json!({
            "choices": [{ "message": { "content": null, "tool_calls": [
                { "id": "x", "type": "function", "function": { "name": "tim", "arguments": "{\"q\":\"a\"}" } }
            ] } }],
            "usage": { "prompt_tokens": 7, "completion_tokens": 2 }
        }))
        .unwrap();
        assert_eq!(r.content, "");
        assert_eq!(r.tool_calls[0].arguments["q"], "a");
        assert_eq!(r.usage.tokens_in, 7);
        assert!(parse_openai(&json!({})).is_err());
    }

    #[test]
    fn anthropic_body_and_parse() {
        let c = AnthropicClient::new("https://api.anthropic.com", "claude-opus-5-5", None);
        let b = c.body(&tool_turn());
        assert_eq!(b["system"], "s");
        assert!(b.get("temperature").is_none());
        let msgs = b["messages"].as_array().unwrap();
        assert_eq!(msgs.len(), 3, "2 kết quả công cụ gộp vào 1 tin user");
        assert_eq!(msgs[1]["content"][0]["type"], "tool_use");
        assert_eq!(msgs[2]["content"][1]["tool_use_id"], "call_2");
        assert_eq!(b["tools"][0]["input_schema"]["type"], "object");

        // Câu trả lời gốc có thinking + tool_use: gửi lại nguyên vẹn, ghép id thật.
        let r = parse_anthropic(&json!({
            "content": [
                { "type": "thinking", "thinking": "", "signature": "sig" },
                { "type": "text", "text": "Để em xem" },
                { "type": "tool_use", "id": "toolu_9", "name": "tim", "input": { "q": "hồng" } }
            ],
            "usage": { "input_tokens": 10, "cache_read_input_tokens": 5, "output_tokens": 3 }
        }))
        .unwrap();
        assert_eq!(r.content, "Để em xem");
        assert_eq!(r.usage.tokens_in, 15);
        let mut req = tool_turn();
        req.messages.truncate(2);
        req.messages.push(Message::Assistant {
            content: r.content,
            tool_calls: r.tool_calls,
            raw: r.raw,
        });
        req.messages.push(Message::Tool {
            name: "tim".into(),
            content: "[]".into(),
        });
        let b = c.body(&req);
        assert_eq!(b["messages"][1]["content"][0]["signature"], "sig");
        assert_eq!(b["messages"][2]["content"][0]["tool_use_id"], "toolu_9");
    }
}
