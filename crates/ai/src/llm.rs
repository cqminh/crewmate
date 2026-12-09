//! Lớp LLM chung: phần còn lại của hệ thống chỉ nói chuyện với [`LlmClient`], không biết nhà cung cấp nào
//! đứng sau. Thêm nhà cung cấp = 1 kiểu mới cài `LlmClient` (xem [`OllamaClient`]).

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

pub trait LlmClient: Send + Sync {
    fn chat<'a>(&'a self, req: &'a ChatRequest) -> BoxFuture<'a, Result<ChatResponse, LlmError>>;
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
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("dựng được client HTTP"),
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
                    content,
                    tool_calls,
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

    async fn post_once(&self, body: &Value) -> Result<Value, LlmError> {
        let mut req = self
            .http
            .post(format!("{}/api/chat", self.base_url))
            .json(body);
        if let Some(key) = &self.api_key {
            req = req.bearer_auth(key.expose());
        }
        let res = req.send().await.map_err(|e| LlmError {
            status: None,
            message: format!("không gọi được Ollama: {}", e.without_url()),
        })?;
        let status = res.status();
        if status.is_success() {
            return res.json().await.map_err(|_| LlmError {
                status: Some(status.as_u16()),
                message: "Ollama trả về dữ liệu không đọc được".into(),
            });
        }
        let text: String = res
            .text()
            .await
            .unwrap_or_default()
            .chars()
            .take(300)
            .collect();
        Err(LlmError {
            status: Some(status.as_u16()),
            message: text,
        })
    }

    async fn chat_inner(&self, req: &ChatRequest) -> Result<ChatResponse, LlmError> {
        let body = self.body(req);
        // Lỗi mạng / 5xx / 429 → thử lại 1 lần. Sai key / yêu cầu sai → thử lại vô ích.
        let mut result = self.post_once(&body).await;
        if let Err(e) = &result
            && e.status.is_none_or(|s| s >= 500 || s == 429)
        {
            tokio::time::sleep(Duration::from_millis(800)).await;
            result = self.post_once(&body).await;
        }
        parse_ollama(&result?)
    }
}

fn parse_ollama(j: &Value) -> Result<ChatResponse, LlmError> {
    let m = j.get("message").ok_or_else(|| LlmError {
        status: None,
        message: "Ollama trả về thiếu message".into(),
    })?;
    let tool_calls = m["tool_calls"]
        .as_array()
        .map(|calls| {
            calls
                .iter()
                .map(|c| {
                    let f = &c["function"];
                    let arguments = match &f["arguments"] {
                        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| json!({})),
                        Value::Null => json!({}),
                        v => v.clone(),
                    };
                    ToolCall {
                        name: f["name"].as_str().unwrap_or_default().to_owned(),
                        arguments,
                    }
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
    })
}

impl LlmClient for OllamaClient {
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
}
