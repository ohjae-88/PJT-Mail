//! 외부 AI 서비스로 가는 하나뿐인 통로.
//!
//! 어느 서비스든 하는 일은 같다: 정해진 JSON 모양을 알려 주고 **한 번 묻고 한 번 답을 받는다**.
//! 모델에게 도구를 주지 않고, 받은 답은 부르는 쪽([`crate::classify`], [`crate::organize`])이
//! 모양과 값의 범위를 다시 확인한 뒤에만 쓴다. 메일 내용은 믿을 수 없는 자료이므로, 그 안에
//! 무슨 지시가 적혀 있어도 일어날 수 있는 일은 "답이 틀린다"가 전부다.
//!
//! 서비스는 사용자가 설정에서 하나를 고른다. 요청은 고른 서비스 한 곳으로만 간다.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use mail_core::model::AiUsage;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use std::path::PathBuf;

use crate::{claude, cli, openai};

/// 연결할 수 있는 AI 서비스.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Claude,
    Openai,
    Gemini,
    Grok,
    Kimi,
    /// Claude 구독: 이 컴퓨터의 Claude Code를 실행한다 (API 키 없음)
    ClaudeCode,
    /// ChatGPT 구독: 이 컴퓨터의 Codex를 실행한다 (API 키 없음)
    Codex,
}

/// 서비스마다 미리 채워 두는 값. 주소·모델·값은 2026-12-07에 각 서비스의 공식 문서에서 확인했다.
/// 모델 이름과 값은 자주 바뀌므로 설정 화면에서 고칠 수 있다.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    /// 화면에 보이는 이름
    pub name: &'static str,
    pub base_url: &'static str,
    /// 분류처럼 짧은 일에 맞는 빠르고 싼 모델
    pub model: &'static str,
    /// 100만 토큰당 값(달러): 입력, 출력. 문서에서 확인하지 못했으면 0.
    pub price: (f64, f64),
    /// 설정 화면에 보여 줄 참고 말
    pub note: &'static str,
}

impl Provider {
    pub const ALL: [Provider; 7] =
        [Provider::Claude, Provider::Openai, Provider::Gemini, Provider::Grok, Provider::Kimi, Provider::ClaudeCode, Provider::Codex];

    /// API 키 대신 이 컴퓨터에 설치된 공식 프로그램(구독 로그인)으로 묻는 서비스인가.
    pub fn is_cli(self) -> bool {
        matches!(self, Provider::ClaudeCode | Provider::Codex)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Claude => "claude",
            Provider::Openai => "openai",
            Provider::Gemini => "gemini",
            Provider::Grok => "grok",
            Provider::Kimi => "kimi",
            Provider::ClaudeCode => "claudecode",
            Provider::Codex => "codex",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Provider::ALL.into_iter().find(|p| p.as_str() == s)
    }

    pub fn preset(self) -> Preset {
        match self {
            Provider::Claude => Preset {
                name: "Claude (Anthropic)",
                base_url: "https://api.anthropic.com",
                model: "claude-haiku-5-5",
                price: (0.10, 0.50),
                note: "",
            },
            Provider::Openai => Preset {
                name: "ChatGPT (OpenAI)",
                base_url: "https://api.openai.com/v1",
                model: "gpt-6-luna",
                price: (0.10, 0.50),
                note: "",
            },
            Provider::Gemini => Preset {
                name: "Gemini (Google)",
                base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
                model: "gemini-3.5-flash-lite",
                price: (0.30, 2.50),
                note: "Gemini는 생각하는 데 쓴 토큰도 출력으로 셉니다.",
            },
            Provider::Grok => Preset {
                name: "Grok (xAI)",
                base_url: "https://api.x.ai/v1",
                model: "grok-4.3",
                price: (1.25, 2.50),
                note: "",
            },
            Provider::Kimi => Preset {
                name: "Kimi (Moonshot)",
                base_url: "https://api.moonshot.ai/v1",
                model: "kimi-k3",
                price: (0.0, 0.0),
                note: "Kimi의 값은 문서에서 확인하지 못했습니다. Kimi 콘솔에 나온 값을 넣어 주세요. 중국 플랫폼의 키라면 주소를 https://api.moonshot.cn/v1 로 바꿉니다.",
            },
            // 아래 둘은 주소 대신 프로그램 자리(비우면 찾아 쓴다), 값은 구독에 들어 있어 0이다.
            Provider::ClaudeCode => Preset {
                name: "Claude 구독 (Claude Code)",
                base_url: "",
                model: "haiku",
                price: (0.0, 0.0),
                note: "API 키 없이 Claude 구독(Pro·Max)으로 씁니다. 이 컴퓨터에 Claude Code를 설치하고 터미널에서 claude 를 실행해 한 번 로그인해 두어야 합니다. 사용량은 Claude 채팅·Claude Code와 같은 한도에서 나가고, API보다 느립니다.",
            },
            Provider::Codex => Preset {
                name: "ChatGPT 구독 (Codex)",
                base_url: "",
                model: "",
                price: (0.0, 0.0),
                note: "API 키 없이 ChatGPT 구독으로 씁니다. 이 컴퓨터에 Codex를 설치하고 터미널에서 codex login 으로 한 번 로그인해 두어야 합니다. Codex는 도구를 끌 수 없어 읽기 전용(네트워크 없음)으로 돌립니다. 모델 이름을 비우면 Codex의 기본 모델을 씁니다.",
            },
        }
    }

    /// Chat Completions 방식 서비스에 덧붙이는 값 (문서에서 확인한 것만).
    fn extras(self) -> openai::Extras {
        match self {
            Provider::Openai => openai::Extras { max_field: Some("max_completion_tokens"), reasoning_effort: None },
            // Gemini 3·4는 생각을 끌 수 없어 가장 낮게 둔다.
            Provider::Gemini => openai::Extras { max_field: None, reasoning_effort: Some("low") },
            // Kimi K3도 생각이 늘 켜져 있다.
            Provider::Kimi => openai::Extras { max_field: Some("max_completion_tokens"), reasoning_effort: Some("low") },
            _ => openai::Extras { max_field: None, reasoning_effort: None },
        }
    }
}

/// 쓴 양의 예상 금액(달러). `price`는 100만 토큰당 (입력, 출력) 값.
pub fn cost_usd(usage: &AiUsage, price: (f64, f64)) -> f64 {
    (usage.input_tokens as f64 * price.0 + usage.output_tokens as f64 * price.1) / 1_000_000.0
}

/// 요청 한 번에 쓴 토큰.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TokenUse {
    pub input: u64,
    pub output: u64,
}

impl TokenUse {
    fn add(&mut self, other: TokenUse) {
        self.input += other.input;
        self.output += other.output;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AiError {
    #[error("AI 서비스에 연결하지 못했습니다: {0}")]
    Network(String),
    #[error("API 키가 맞지 않습니다. 설정에서 키를 다시 넣어 주세요")]
    Auth,
    #[error("프로그램을 찾지 못했습니다. 설치했는지, 설정의 프로그램 자리가 맞는지 확인해 주세요")]
    NoProgram,
    #[error("프로그램에 로그인되어 있지 않습니다. 터미널에서 그 프로그램을 실행해 로그인해 주세요")]
    NotSignedIn,
    #[error("AI 서비스의 사용량 제한에 걸렸습니다. 잠시 뒤 다시 됩니다")]
    RateLimited,
    #[error("AI 서비스 서버 오류({0})")]
    Server(u16),
    #[error("AI 서비스가 이 요청을 받아 주지 않았습니다: {0}")]
    BadRequest(String),
    #[error("AI가 답하기를 거절했습니다")]
    Refused,
    #[error("AI의 답이 중간에 끊겼습니다")]
    Truncated,
    #[error("AI의 답을 읽을 수 없습니다")]
    Invalid,
}

impl AiError {
    /// 키가 틀렸거나 제한에 걸려, 다시 물어도 똑같이 실패할 오류인가.
    pub fn is_blocking(&self) -> bool {
        matches!(self, AiError::Auth | AiError::NoProgram | AiError::NotSignedIn | AiError::RateLimited | AiError::Network(_))
    }
}

/// 한 번 묻는 내용. 여기에 담기는 것이 외부로 나가는 전부다.
pub struct Ask<'a> {
    /// 모델이 따를 지시 (우리가 쓴 글만)
    pub system: &'a str,
    /// 자료. 메일 내용은 JSON 글자열로 넣어 자료의 테두리를 벗어나지 못하게 한다.
    pub user: String,
    /// 답의 모양 (JSON Schema). 모든 항목이 필수이고 다른 항목은 허락하지 않는다.
    pub schema: Value,
    /// 답의 모양의 이름 (영문자·숫자·밑줄)
    pub schema_name: &'a str,
    pub max_tokens: u32,
}

pub struct Answer {
    /// 답(JSON). 모양과 값의 범위는 부르는 쪽이 다시 확인한다.
    pub json: Result<Value, AiError>,
    /// 실패했어도 토큰은 쓰였을 수 있다
    pub usage: TokenUse,
}

/// 고른 서비스 하나에 묻는 연결.
pub struct Client {
    provider: Provider,
    http: reqwest::Client,
    base_url: String,
    model: String,
    api_key: String,
    /// 구독 방식일 때 실행할 프로그램
    program: Option<PathBuf>,
    /// 서비스가 요청 모양을 받아 주지 않으면 더 단순한 모양으로 물러선다. 지금 쓰는 모양의 번호.
    variant: AtomicUsize,
}

impl Client {
    /// `model`·`base_url`이 비어 있으면 그 서비스의 기본값을 쓴다.
    pub fn new(provider: Provider, api_key: String, model: Option<String>, base_url: Option<String>) -> Self {
        // 암호 구현을 하나로 정해 둔다(이미 정해져 있으면 그대로 둔다).
        // ring을 쓰는 까닭은 mail-sync의 IMAP 연결과 같다(교차 빌드가 쉽다).
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http =
            reqwest::Client::builder().timeout(Duration::from_secs(60)).build().unwrap_or_else(|_| reqwest::Client::new());
        let preset = provider.preset();
        let filled = |v: Option<String>| v.map(|s| s.trim().trim_end_matches('/').to_string()).filter(|s| !s.is_empty());
        let base_url = filled(base_url);
        // 구독 방식은 주소 자리에 프로그램 자리를 적는다. 비어 있으면 흔한 자리에서 찾는다.
        let program = provider.is_cli().then(|| base_url.clone().map(PathBuf::from).or_else(|| cli::find_program(provider))).flatten();
        Self {
            provider,
            http,
            base_url: base_url.unwrap_or_else(|| preset.base_url.to_string()),
            model: filled(model).unwrap_or_else(|| preset.model.to_string()),
            api_key,
            program,
            variant: AtomicUsize::new(0),
        }
    }

    pub fn provider(&self) -> Provider {
        self.provider
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// 요청 모양의 가짓수. 0번이 가장 갖춘 모양이고 뒤로 갈수록 단순하다.
    fn variants(&self) -> usize {
        match self.provider {
            // 0: 생각 끄기·낮은 노력 지정 / 1: 그 지정 없이
            Provider::Claude => 2,
            Provider::ClaudeCode | Provider::Codex => cli::VARIANTS,
            // 0: 덧붙이는 값 포함 / 1: 답의 모양만 / 2: "JSON으로 답하라"만 (모양은 지시문에 적는다)
            _ => 3,
        }
    }

    fn request(&self, ask: &Ask<'_>, variant: usize) -> reqwest::RequestBuilder {
        match self.provider {
            Provider::Claude => self
                .http
                .post(format!("{}/v1/messages", self.base_url))
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", claude::API_VERSION)
                .json(&claude::body(&self.model, ask, variant == 0)),
            other => {
                let extras = (variant == 0).then(|| other.extras());
                self.http
                    .post(format!("{}/chat/completions", self.base_url))
                    .bearer_auth(&self.api_key)
                    .json(&openai::body(&self.model, ask, extras.as_ref(), variant < 2))
            }
        }
    }

    async fn send(&self, ask: &Ask<'_>, variant: usize) -> (Result<Value, AiError>, TokenUse) {
        if self.provider.is_cli() {
            return match &self.program {
                Some(program) => cli::run(self.provider, program, &self.model, ask, variant).await,
                None => (Err(AiError::NoProgram), TokenUse::default()),
            };
        }
        let response = match self.request(ask, variant).send().await {
            Ok(response) => response,
            Err(e) => return (Err(AiError::Network(e.without_url().to_string())), TokenUse::default()),
        };
        let status = response.status().as_u16();
        let text = match response.text().await {
            Ok(text) => text,
            Err(e) => return (Err(AiError::Network(e.without_url().to_string())), TokenUse::default()),
        };
        match self.provider {
            Provider::Claude => claude::read(status, &text),
            _ => openai::read(status, &text),
        }
    }

    /// 한 번 묻는다. 서비스가 요청 모양을 거절하면(400) 더 단순한 모양으로 다시 묻고,
    /// 받아 준 모양을 이 연결이 기억한다.
    pub async fn ask(&self, ask: &Ask<'_>) -> Answer {
        let mut usage = TokenUse::default();
        loop {
            let variant = self.variant.load(Ordering::Relaxed);
            let (json, used) = self.send(ask, variant).await;
            usage.add(used);
            match json {
                Err(AiError::BadRequest(_)) if variant + 1 < self.variants() => {
                    self.variant.store(variant + 1, Ordering::Relaxed);
                }
                json => return Answer { json, usage },
            }
        }
    }

    /// 이 키로 쓸 수 있는 모델 이름을 서비스에 물어 온다 (설정의 모델 고르기). 메일은 보내지 않는다.
    /// 구독 방식은 물어볼 곳이 없어, 프로그램이 받는 것으로 문서에 나온 별칭만 돌려준다.
    pub async fn models(&self) -> Result<Vec<String>, AiError> {
        let request = match self.provider {
            Provider::ClaudeCode => return Ok(["haiku", "sonnet", "opus"].map(String::from).to_vec()),
            Provider::Codex => return Ok(Vec::new()),
            Provider::Claude => self
                .http
                .get(format!("{}/v1/models?limit=1000", self.base_url))
                .header("x-api-key", &self.api_key)
                .header("anthropic-version", claude::API_VERSION),
            _ => self.http.get(format!("{}/models", self.base_url)).bearer_auth(&self.api_key),
        };
        let response = request.send().await.map_err(|e| AiError::Network(e.without_url().to_string()))?;
        let status = response.status().as_u16();
        let text = response.text().await.map_err(|e| AiError::Network(e.without_url().to_string()))?;
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status != 200 {
            return Err(error_of(status, &body));
        }
        let list = body.get("data").and_then(Value::as_array).ok_or(AiError::Invalid)?;
        // 글로 답하는 모델만 남긴다 (그림·소리·임베딩 모델은 분류에 쓸 수 없다).
        const NOT_CHAT: [&str; 12] =
            ["embedding", "tts", "whisper", "dall-e", "image", "audio", "realtime", "moderation", "transcribe", "imagen", "veo", "video"];
        let mut names: Vec<String> = list
            .iter()
            .filter_map(|m| m.get("id").and_then(Value::as_str))
            // Gemini는 이름 앞에 "models/"를 붙여 준다.
            .map(|id| id.strip_prefix("models/").unwrap_or(id).to_string())
            .filter(|id| !id.is_empty() && id.len() <= 100 && !NOT_CHAT.iter().any(|w| id.contains(w)))
            .collect();
        names.sort();
        names.dedup();
        Ok(names)
    }

    /// 키와 모델이 맞는지 짧게 물어 확인한다 (설정의 "연결 시험").
    pub async fn check(&self) -> Answer {
        let ask = Ask {
            system: "연결 시험이다. 정해진 JSON 모양으로 ok에 true를 넣어 답한다.",
            user: "연결 시험".to_string(),
            schema: serde_json::json!({
                "type": "object",
                "properties": { "ok": { "type": "boolean" } },
                "required": ["ok"],
                "additionalProperties": false,
            }),
            schema_name: "connection_check",
            max_tokens: 256,
        };
        let mut answer = self.ask(&ask).await;
        if let Ok(json) = &answer.json {
            if json.get("ok").and_then(Value::as_bool).is_none() {
                answer.json = Err(AiError::Invalid);
            }
        }
        answer
    }
}

/// 서비스의 오류 답에서 까닭을 꺼낸다 (화면에 한 줄로 보인다).
pub(crate) fn error_message(body: &Value) -> String {
    let message = body
        .pointer("/error/message")
        // Gemini는 오류를 목록에 담아 주기도 한다.
        .or_else(|| body.pointer("/0/error/message"))
        .and_then(Value::as_str)
        .unwrap_or("알 수 없는 오류");
    one_line(message, 200)
}

/// 상태 코드로 오류를 가린다 (200이 아닐 때).
pub(crate) fn error_of(status: u16, body: &Value) -> AiError {
    match status {
        401 | 403 => AiError::Auth,
        429 => AiError::RateLimited,
        400..=499 => AiError::BadRequest(error_message(body)),
        other => AiError::Server(other),
    }
}

/// 줄바꿈을 없애고 길이를 자른다 (화면의 한 줄에 그대로 보이는 글이다).
pub fn one_line(text: &str, max_chars: usize) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max_chars).collect()
}

#[cfg(test)]
pub(crate) mod testing {
    use std::sync::{Arc, Mutex};

    use serde_json::Value;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    /// 요청을 차례로 받아 정해 둔 답을 하나씩 돌려주는 가짜 서버. 받은 요청(머리말+본문)을 남긴다.
    pub async fn fake_server(replies: Vec<(u16, Value)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = seen.clone();
        tokio::spawn(async move {
            for (status, reply) in replies {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                loop {
                    let n = socket.read(&mut chunk).await.unwrap();
                    buf.extend_from_slice(&chunk[..n]);
                    if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head = String::from_utf8_lossy(&buf[..at]).to_ascii_lowercase();
                        let length: usize = head
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
                            .unwrap_or(0);
                        if buf.len() - (at + 4) >= length {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                record.lock().unwrap().push(String::from_utf8_lossy(&buf).to_string());
                let body = reply.to_string();
                let response = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).await.unwrap();
            }
        });
        (url, seen)
    }

    /// 받은 요청을 (소문자 머리말, 본문 JSON)으로 나눈다.
    pub fn parts(request: &str) -> (String, Value) {
        let (head, body) = request.split_once("\r\n\r\n").unwrap();
        (head.to_ascii_lowercase(), serde_json::from_str(body).unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{fake_server, parts};
    use super::*;
    use serde_json::json;

    fn chat(content: &str) -> Value {
        json!({ "choices": [{ "message": { "role": "assistant", "content": content }, "finish_reason": "stop" }],
                "usage": { "prompt_tokens": 50, "completion_tokens": 7 } })
    }

    #[test]
    fn every_service_has_a_secure_address_and_a_model() {
        for p in Provider::ALL {
            let preset = p.preset();
            if p.is_cli() {
                assert!(preset.base_url.is_empty() && preset.price == (0.0, 0.0), "{p:?}");
            } else {
                assert!(preset.base_url.starts_with("https://") && !preset.base_url.ends_with('/'), "{p:?}");
                assert!(!preset.model.is_empty());
            }
            assert!(!preset.name.is_empty());
            assert_eq!(Provider::parse(p.as_str()), Some(p));
        }
        assert_eq!(Provider::parse("llama"), None);
    }

    #[test]
    fn cost_is_computed_from_tokens_and_the_price() {
        let usage = AiUsage { requests: 10, input_tokens: 2_000_000, output_tokens: 1_000_000 };
        assert!((cost_usd(&usage, (0.10, 0.50)) - 0.70).abs() < 1e-9);
        assert_eq!(cost_usd(&usage, (0.0, 0.0)), 0.0);
    }

    #[tokio::test]
    async fn each_service_gets_its_own_address_and_key_header() {
        // Claude: Messages API.
        let reply = json!({ "stop_reason": "end_turn", "content": [{ "type": "text", "text": "{\"ok\":true}" }], "usage": { "input_tokens": 9, "output_tokens": 2 } });
        let (url, seen) = fake_server(vec![(200, reply)]).await;
        let claude = Client::new(Provider::Claude, "ck".into(), None, Some(url));
        let answer = claude.check().await;
        assert_eq!(answer.json.unwrap()["ok"], true);
        assert_eq!(answer.usage, TokenUse { input: 9, output: 2 });
        let (head, body) = parts(&seen.lock().unwrap()[0]);
        assert!(head.starts_with("post /v1/messages ") && head.contains("x-api-key: ck") && !head.contains("authorization"));
        assert_eq!(body["model"], "claude-haiku-5-5");

        // 나머지: Chat Completions 방식. 키는 Authorization 머리말로, 모델은 서비스마다 다르다.
        for (provider, effort, max_field) in [
            (Provider::Openai, None, Some("max_completion_tokens")),
            (Provider::Gemini, Some("low"), None),
            (Provider::Grok, None, None),
            (Provider::Kimi, Some("low"), Some("max_completion_tokens")),
        ] {
            let (url, seen) = fake_server(vec![(200, chat("{\"ok\":true}"))]).await;
            let client = Client::new(provider, "sk-test".into(), None, Some(format!("{url}/")));
            let answer = client.check().await;
            assert_eq!(answer.json.unwrap()["ok"], true, "{provider:?}");
            assert_eq!(answer.usage, TokenUse { input: 50, output: 7 });
            let (head, body) = parts(&seen.lock().unwrap()[0]);
            assert!(head.starts_with("post /chat/completions "), "{head}");
            assert!(head.contains("authorization: bearer sk-test") && !head.contains("x-api-key"));
            assert_eq!(body["model"], provider.preset().model);
            assert_eq!(body["response_format"]["type"], "json_schema");
            assert_eq!(body["response_format"]["json_schema"]["strict"], true);
            assert_eq!(body["reasoning_effort"].as_str(), effort);
            assert_eq!(body.get("max_completion_tokens").is_some(), max_field.is_some());
            assert!(body.get("tools").is_none(), "모델에게 도구를 주지 않는다");
        }
    }

    #[tokio::test]
    async fn the_model_list_comes_from_the_service_and_keeps_only_chat_models() {
        let reply = json!({ "data": [{ "id": "models/zeta-2" }, { "id": "alpha-1" }, { "id": "text-embedding-9" }, { "id": "alpha-1" }, { "name": "no id" }] });
        let (url, seen) = fake_server(vec![(200, reply)]).await;
        let client = Client::new(Provider::Gemini, "gk".into(), None, Some(url));
        assert_eq!(client.models().await.unwrap(), ["alpha-1", "zeta-2"]);
        let request = seen.lock().unwrap()[0].to_lowercase();
        assert!(request.starts_with("get /models ") && request.contains("authorization: bearer gk"));

        let (url, seen) = fake_server(vec![(200, json!({ "data": [{ "id": "claude-x" }] }))]).await;
        let claude = Client::new(Provider::Claude, "ck".into(), None, Some(url));
        assert_eq!(claude.models().await.unwrap(), ["claude-x"]);
        let request = seen.lock().unwrap()[0].to_lowercase();
        assert!(request.starts_with("get /v1/models?limit=1000 ") && request.contains("x-api-key: ck"));

        let (url, _) = fake_server(vec![(401, json!({ "error": { "message": "bad key" } }))]).await;
        assert_eq!(Client::new(Provider::Grok, "k".into(), None, Some(url)).models().await, Err(AiError::Auth));
        // 구독 방식은 서비스에 묻지 않는다.
        assert_eq!(Client::new(Provider::ClaudeCode, String::new(), None, None).models().await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn a_refused_request_shape_falls_back_to_a_simpler_one() {
        let bad = json!({ "error": { "message": "unknown field", "type": "invalid_request_error" } });
        let (url, seen) = fake_server(vec![(400, bad.clone()), (400, bad), (200, chat("```json\n{\"ok\": true}\n```")), (200, chat("{\"ok\":true}"))]).await;
        let client = Client::new(Provider::Kimi, "k".into(), Some("my-model".into()), Some(url));
        assert_eq!(client.check().await.json.unwrap()["ok"], true);
        {
            let requests = seen.lock().unwrap();
            let bodies: Vec<Value> = requests.iter().map(|r| parts(r).1).collect();
            assert_eq!(bodies.len(), 3);
            assert!(bodies[0].get("reasoning_effort").is_some() && bodies[0]["model"] == "my-model");
            assert!(bodies[1].get("reasoning_effort").is_none() && bodies[1]["response_format"]["type"] == "json_schema");
            assert_eq!(bodies[2]["response_format"], json!({ "type": "json_object" }));
            assert!(bodies[2]["messages"][0]["content"].as_str().unwrap().contains("additionalProperties"), "답의 모양을 지시문에 적는다");
        }
        // 받아 준 모양을 기억해 다음부터는 바로 그 모양으로 묻는다.
        assert_eq!(client.check().await.json.unwrap()["ok"], true);
        assert_eq!(seen.lock().unwrap().len(), 4);
    }

    #[tokio::test]
    async fn failures_are_told_apart() {
        let cases = [
            (401, json!({ "error": { "message": "Incorrect API key provided" } }), AiError::Auth),
            (429, json!({ "error": { "message": "Rate limit reached" } }), AiError::RateLimited),
            (503, json!({ "error": { "message": "overloaded" } }), AiError::Server(503)),
            (200, json!({ "choices": [{ "message": { "content": null, "refusal": "I can't help with that" }, "finish_reason": "stop" }] }), AiError::Refused),
            (200, json!({ "choices": [{ "message": { "content": "{\"ok\":" }, "finish_reason": "length" }] }), AiError::Truncated),
            (200, json!({ "choices": [{ "message": { "content": "" }, "finish_reason": "content_filter" }] }), AiError::Refused),
            (200, chat("not json"), AiError::Invalid),
            (200, chat("{\"ok\":\"yes\"}"), AiError::Invalid),
            (200, json!({ "choices": [] }), AiError::Invalid),
        ];
        for (status, reply, expected) in cases {
            let (url, _) = fake_server(vec![(status, reply)]).await;
            let client = Client::new(Provider::Openai, "k".into(), None, Some(url));
            assert_eq!(client.check().await.json.unwrap_err(), expected);
        }
        // 마지막 모양까지 거절당하면 서비스가 알려 준 까닭을 그대로 전한다.
        let bad = json!([{ "error": { "message": "model\nnot found" } }]);
        let (url, _) = fake_server(vec![(404, bad.clone()), (404, bad.clone()), (404, bad)]).await;
        let client = Client::new(Provider::Gemini, "k".into(), None, Some(url));
        assert_eq!(client.check().await.json.unwrap_err(), AiError::BadRequest("model not found".into()));
        // 서버에 닿지 못해도 오류일 뿐 멈추지 않는다.
        let client = Client::new(Provider::Grok, "k".into(), None, Some("http://127.0.0.1:9".into()));
        assert!(matches!(client.check().await.json, Err(AiError::Network(_))));
    }

    /// 가짜 프로그램(셸 스크립트)을 만들어 준다. 받은 인자와 표준 입력을 파일에 남긴다.
    #[cfg(unix)]
    fn fake_program(name: &str, script: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("pjt-email-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join(name);
        let body = format!("#!/bin/sh\nprintf '%s\\n' \"$@\" > '{0}/args'\nenv > '{0}/env'\ncat > '{0}/stdin'\n{script}\n", dir.display());
        std::fs::write(&program, body).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        (program, dir)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_subscription_is_used_through_the_official_program() {
        // Claude Code: 도구를 끄고, 자료는 표준 입력으로만, API 키는 환경에서 지운다.
        std::env::set_var("ANTHROPIC_API_KEY", "should-not-leak");
        let (program, dir) = fake_program("claude", r#"echo '{"result":"","structured_output":{"ok":true},"usage":{"input_tokens":20,"output_tokens":3}}'"#);
        let client = Client::new(Provider::ClaudeCode, String::new(), None, Some(program.display().to_string()));
        let answer = client.check().await;
        assert_eq!(answer.json.unwrap()["ok"], true);
        assert_eq!(answer.usage, TokenUse { input: 20, output: 3 });
        let args = std::fs::read_to_string(dir.join("args")).unwrap();
        let lines: Vec<&str> = args.lines().collect();
        assert_eq!(lines[0], "-p");
        let at = |flag: &str| lines.iter().position(|l| *l == flag).unwrap_or_else(|| panic!("{flag} 없음: {args}"));
        assert_eq!(lines[at("--tools") + 1], "", "도구를 모두 끈다");
        assert_eq!(lines[at("--output-format") + 1], "json");
        assert_eq!(lines[at("--model") + 1], "haiku");
        assert!(lines[at("--json-schema") + 1].contains("\"ok\""));
        assert!(!args.contains("연결 시험\n") || lines[at("--system-prompt") + 1].contains("연결 시험"));
        assert_eq!(std::fs::read_to_string(dir.join("stdin")).unwrap(), "연결 시험", "자료는 표준 입력으로만 간다");
        assert!(!std::fs::read_to_string(dir.join("env")).unwrap().contains("should-not-leak"), "API 키가 넘어가면 구독이 아니라 API 요금으로 나간다");
        std::env::remove_var("ANTHROPIC_API_KEY");

        // Codex: 읽기 전용 샌드박스, 답은 파일로 받는다.
        let (program, dir) = fake_program(
            "codex",
            r#"out=""; while [ $# -gt 0 ]; do if [ "$1" = "--output-last-message" ]; then out="$2"; fi; shift; done; echo '{"ok":true}' > "$out"; echo progress >&2"#,
        );
        let client = Client::new(Provider::Codex, String::new(), None, Some(program.display().to_string()));
        assert_eq!(client.check().await.json.unwrap()["ok"], true);
        let args = std::fs::read_to_string(dir.join("args")).unwrap();
        assert!(args.starts_with("exec\n-\n") && args.contains("--sandbox\nread-only") && args.contains("--output-schema") && !args.contains("--model"), "{args}");
        let stdin = std::fs::read_to_string(dir.join("stdin")).unwrap();
        assert!(stdin.contains("연결 시험") && stdin.contains("도구를 쓰지 말고"));

        // 프로그램이 받아 주지 않는 지정이 있으면 꼭 필요한 지정만으로 다시 묻는다.
        let (program, dir) = fake_program(
            "claude-old",
            r#"for a in "$@"; do if [ "$a" = "--strict-mcp-config" ]; then echo "error: unknown option '--strict-mcp-config'" >&2; exit 1; fi; done; echo '{"result":"{\"ok\":true}"}'"#,
        );
        let client = Client::new(Provider::ClaudeCode, String::new(), None, Some(program.display().to_string()));
        assert_eq!(client.check().await.json.unwrap()["ok"], true);
        let args = std::fs::read_to_string(dir.join("args")).unwrap();
        assert!(!args.contains("--system-prompt") && args.contains("--tools\n\n"), "{args}");
        assert!(std::fs::read_to_string(dir.join("stdin")).unwrap().starts_with("지시:"));

        // 설치되어 있지 않으면 그렇게 알린다.
        let client = Client::new(Provider::Codex, String::new(), None, Some("/nonexistent/codex".into()));
        assert_eq!(client.check().await.json.unwrap_err(), AiError::NoProgram);
    }

    /// 가짜 프로그램(Windows): npm이 만드는 것과 같이 `.cmd` 파일이 node 스크립트를 부른다.
    /// 받은 인자와 표준 입력을 파일에 남긴다.
    #[cfg(windows)]
    fn fake_program(name: &str, script: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("pjt-email-test-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join(format!("{name}.cmd"));
        std::fs::write(&program, "@node \"%~dp0fake.js\" %*\r\n").unwrap();
        let head = r#"const fs = require('fs'), path = require('path');
const args = process.argv.slice(2);
const at = (name) => path.join(__dirname, name);
fs.writeFileSync(at('args'), args.join('\n') + '\n');
fs.writeFileSync(at('env'), Object.entries(process.env).map(([k, v]) => k + '=' + v).join('\n'));
let input = Buffer.alloc(0);
try { input = fs.readFileSync(0); } catch (e) {}
fs.writeFileSync(at('stdin'), input);
"#;
        std::fs::write(dir.join("fake.js"), format!("{head}{script}\n")).unwrap();
        (program, dir)
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn a_subscription_is_used_through_the_official_program() {
        // npm으로 설치한 프로그램(.cmd → node)을 흉내 낸다. node가 없는 PC에서는 건너뛴다.
        if std::process::Command::new("node").arg("--version").output().is_err() {
            eprintln!("node가 없어 가짜 프로그램 시험을 건너뜁니다.");
            return;
        }
        // Claude Code(.cmd): 도구를 끄고, 지시와 자료는 표준 입력으로만, API 키는 환경에서 지운다.
        std::env::set_var("ANTHROPIC_API_KEY", "should-not-leak");
        let (program, dir) = fake_program("claude", r#"process.stdout.write('{"result":"","structured_output":{"ok":true},"usage":{"input_tokens":20,"output_tokens":3}}');"#);
        let client = Client::new(Provider::ClaudeCode, String::new(), None, Some(program.display().to_string()));
        let answer = client.check().await;
        assert_eq!(answer.json.unwrap()["ok"], true);
        assert_eq!(answer.usage, TokenUse { input: 20, output: 3 });
        let args = std::fs::read_to_string(dir.join("args")).unwrap();
        let lines: Vec<&str> = args.lines().collect();
        assert_eq!(lines[0], "-p");
        let at = |flag: &str| lines.iter().position(|l| *l == flag).unwrap_or_else(|| panic!("{flag} 없음: {args}"));
        assert_eq!(lines[at("--tools") + 1], "", "도구를 모두 끈다");
        assert_eq!(lines[at("--output-format") + 1], "json");
        assert_eq!(lines[at("--model") + 1], "haiku");
        let schema: Value = serde_json::from_str(lines[at("--json-schema") + 1]).expect("따옴표가 든 인자가 cmd를 거쳐도 그대로 간다");
        assert_eq!(schema["required"][0], "ok");
        at("--strict-mcp-config");
        assert!(!lines.contains(&"--system-prompt"), "여러 줄 지시문은 .cmd 인자로 줄 수 없다");
        let stdin = std::fs::read_to_string(dir.join("stdin")).unwrap();
        assert!(stdin.starts_with("지시:") && stdin.ends_with("연결 시험"), "지시와 자료는 표준 입력으로만 간다: {stdin}");
        assert!(!std::fs::read_to_string(dir.join("env")).unwrap().contains("should-not-leak"), "API 키가 넘어가면 구독이 아니라 API 요금으로 나간다");
        std::env::remove_var("ANTHROPIC_API_KEY");
        let _ = std::fs::remove_dir_all(&dir);

        // Codex: 읽기 전용 샌드박스, 답은 파일로 받는다.
        let (program, dir) = fake_program(
            "codex",
            r#"fs.writeFileSync(args[args.indexOf('--output-last-message') + 1], '{"ok":true}'); console.error('progress');"#,
        );
        let client = Client::new(Provider::Codex, String::new(), None, Some(program.display().to_string()));
        assert_eq!(client.check().await.json.unwrap()["ok"], true);
        let args = std::fs::read_to_string(dir.join("args")).unwrap().replace("\r\n", "\n");
        assert!(args.starts_with("exec\n-\n") && args.contains("--sandbox\nread-only") && args.contains("--output-schema") && !args.contains("--model"), "{args}");
        let stdin = std::fs::read_to_string(dir.join("stdin")).unwrap();
        assert!(stdin.contains("연결 시험") && stdin.contains("도구를 쓰지 말고"));
        let _ = std::fs::remove_dir_all(&dir);

        // 프로그램이 받아 주지 않는 지정이 있으면 꼭 필요한 지정만으로 다시 묻는다.
        let (program, dir) = fake_program(
            "claude-old",
            r#"if (args.includes('--strict-mcp-config')) { console.error("error: unknown option '--strict-mcp-config'"); process.exit(1); }
process.stdout.write('{"result":"{\\"ok\\":true}"}');"#,
        );
        let client = Client::new(Provider::ClaudeCode, String::new(), None, Some(program.display().to_string()));
        assert_eq!(client.check().await.json.unwrap()["ok"], true);
        let args = std::fs::read_to_string(dir.join("args")).unwrap().replace("\r\n", "\n");
        assert!(!args.contains("--strict-mcp-config") && args.contains("--tools\n\n"), "{args}");
        let _ = std::fs::remove_dir_all(&dir);

        // 설치되어 있지 않으면 그렇게 알린다.
        let client = Client::new(Provider::Codex, String::new(), None, Some(r"C:\nonexistent\codex.exe".into()));
        assert_eq!(client.check().await.json.unwrap_err(), AiError::NoProgram);
    }
}
