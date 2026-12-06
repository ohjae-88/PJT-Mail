//! Claude(Anthropic Messages API)의 요청·응답 모양.

use serde_json::{json, Value};

use crate::provider::{error_of, AiError, Ask, TokenUse};

pub(crate) const API_VERSION: &str = "2026-10-21";

/// 요청 본문. `tuned`면 생각을 끄고 가장 낮은 노력으로 묻는다(분류·정리는 짧은 판단이다).
/// 그 지정을 받지 않는 모델을 골랐을 때를 위해 지정 없는 모양도 있다.
pub(crate) fn body(model: &str, ask: &Ask<'_>, tuned: bool) -> Value {
    let format = json!({ "type": "json_schema", "schema": ask.schema });
    let mut body = json!({
        "model": model,
        "max_tokens": ask.max_tokens,
        "system": ask.system,
        "output_config": { "format": format },
        "messages": [{ "role": "user", "content": ask.user }],
    });
    if tuned {
        body["thinking"] = json!({ "type": "disabled" });
        body["output_config"]["effort"] = json!("low");
    }
    body
}

/// 응답을 읽어 답(JSON)과 쓴 토큰을 돌려준다.
pub(crate) fn read(status: u16, text: &str) -> (Result<Value, AiError>, TokenUse) {
    let body: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let count = |name: &str| body.pointer(&format!("/usage/{name}")).and_then(Value::as_u64).unwrap_or(0);
    let usage = TokenUse {
        input: count("input_tokens") + count("cache_creation_input_tokens") + count("cache_read_input_tokens"),
        output: count("output_tokens"),
    };
    let answer = if status == 200 { read_message(&body) } else { Err(error_of(status, &body)) };
    (answer, usage)
}

fn read_message(body: &Value) -> Result<Value, AiError> {
    match body.get("stop_reason").and_then(Value::as_str) {
        Some("refusal") => return Err(AiError::Refused),
        Some("max_tokens") => return Err(AiError::Truncated),
        _ => {}
    }
    let text = body
        .get("content")
        .and_then(Value::as_array)
        .and_then(|blocks| blocks.iter().find(|b| b.get("type").and_then(Value::as_str) == Some("text")))
        .and_then(|block| block.get("text"))
        .and_then(Value::as_str)
        .ok_or(AiError::Invalid)?;
    serde_json::from_str(text).map_err(|_| AiError::Invalid)
}
