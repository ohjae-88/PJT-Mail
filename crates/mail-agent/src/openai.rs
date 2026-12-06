//! Chat Completions 방식의 요청·응답 모양. ChatGPT(OpenAI)·Gemini·Grok·Kimi가 이 방식을 받는다.
//! 주소·모델·키만 서비스마다 다르다([`crate::provider::Preset`]).

use serde_json::{json, Value};

use crate::provider::{error_of, AiError, Ask, TokenUse};

/// 서비스마다 덧붙이는 값 (그 서비스의 문서에서 확인한 것만 넣는다).
pub(crate) struct Extras {
    /// 답의 길이를 묶는 항목의 이름
    pub max_field: Option<&'static str>,
    /// 생각을 끌 수 없는 모델에 주는 가장 낮은 노력
    pub reasoning_effort: Option<&'static str>,
}

/// 생각하는 모델은 생각에 쓴 토큰도 한도에 들어가므로 넉넉히 준다.
const MIN_MAX_TOKENS: u32 = 4000;

/// 요청 본문. `schema_mode`면 답의 모양을 서비스가 지키게 하고(json_schema),
/// 아니면 "JSON으로 답하라"만 시키고 모양은 지시문에 적는다(받은 답은 어차피 다시 확인한다).
pub(crate) fn body(model: &str, ask: &Ask<'_>, extras: Option<&Extras>, schema_mode: bool) -> Value {
    let (system, response_format) = if schema_mode {
        (
            ask.system.to_string(),
            json!({ "type": "json_schema", "json_schema": { "name": ask.schema_name, "strict": true, "schema": ask.schema } }),
        )
    } else {
        (
            format!("{}\n\n답은 아래 JSON Schema를 따르는 JSON 객체 하나만 쓴다. 다른 글은 쓰지 않는다.\n{}", ask.system, ask.schema),
            json!({ "type": "json_object" }),
        )
    };
    let mut body = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": ask.user },
        ],
        "response_format": response_format,
    });
    if let Some(extras) = extras {
        if let Some(field) = extras.max_field {
            body[field] = json!(ask.max_tokens.max(MIN_MAX_TOKENS));
        }
        if let Some(effort) = extras.reasoning_effort {
            body["reasoning_effort"] = json!(effort);
        }
    }
    body
}

/// 응답을 읽어 답(JSON)과 쓴 토큰을 돌려준다.
pub(crate) fn read(status: u16, text: &str) -> (Result<Value, AiError>, TokenUse) {
    let body: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let count = |name: &str| body.pointer(&format!("/usage/{name}")).and_then(Value::as_u64).unwrap_or(0);
    let usage = TokenUse { input: count("prompt_tokens"), output: count("completion_tokens") };
    let answer = if status == 200 { read_choice(&body) } else { Err(error_of(status, &body)) };
    (answer, usage)
}

fn read_choice(body: &Value) -> Result<Value, AiError> {
    let choice = body.pointer("/choices/0").ok_or(AiError::Invalid)?;
    let refusal = choice.pointer("/message/refusal").and_then(Value::as_str).unwrap_or("");
    match choice.get("finish_reason").and_then(Value::as_str) {
        Some("content_filter") => return Err(AiError::Refused),
        Some("length") => return Err(AiError::Truncated),
        _ if !refusal.is_empty() => return Err(AiError::Refused),
        _ => {}
    }
    let content = choice.pointer("/message/content").and_then(Value::as_str).ok_or(AiError::Invalid)?;
    // 모양을 강제하지 못한 서비스는 답을 ```로 싸 주기도 한다. 첫 { 부터 마지막 } 까지만 읽는다.
    let (start, end) = (content.find('{').ok_or(AiError::Invalid)?, content.rfind('}').ok_or(AiError::Invalid)?);
    if end < start {
        return Err(AiError::Invalid);
    }
    serde_json::from_str(&content[start..=end]).map_err(|_| AiError::Invalid)
}
