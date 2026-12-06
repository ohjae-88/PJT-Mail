//! 원격 알림: 중요한 메일이 오면 Slack(수신 웹훅)이나 Telegram(봇)으로 한 줄을 보낸다.
//!
//! 나가는 것은 "계정 이름 · 보낸 사람 · 제목"뿐이다. 본문·첨부는 보내지 않는다.
//! 주소·토큰은 앱이 Keychain에서 꺼내 넘겨주고, 여기서는 어디에도 적지 않는다.

use std::time::Duration;

use serde_json::json;

/// Slack 수신 웹훅 주소는 이 주소로 시작해야 한다(다른 곳으로 메일 정보를 보내지 않도록).
pub const SLACK_PREFIX: &str = "https://hooks.slack.com/";
pub const TELEGRAM_BASE: &str = "https://api.telegram.org";
/// 한 줄의 최대 글자 수.
const MAX_CHARS: usize = 300;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RemoteError {
    #[error("Slack 웹훅 주소는 {SLACK_PREFIX} 로 시작해야 합니다")]
    BadSlackUrl,
    #[error("Telegram 봇 토큰이나 대화방 번호가 비어 있습니다")]
    MissingTelegram,
    #[error("알림 서비스에 연결하지 못했습니다: {0}")]
    Network(String),
    #[error("알림 서비스가 받아 주지 않았습니다({0}). 주소·토큰·대화방 번호를 확인해 주세요")]
    Rejected(u16),
}

/// 알릴 메일 한 통에서 나가는 것 전부.
pub struct Line<'a> {
    pub account: &'a str,
    pub sender: &'a str,
    pub subject: &'a str,
}

/// 보낼 한 줄을 만든다. 줄바꿈은 빈칸으로 바꾸고 길면 자른다.
pub fn line(l: &Line<'_>) -> String {
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let subject = flat(l.subject);
    let text = format!("[{}] {} · {}", flat(l.account), flat(l.sender), if subject.is_empty() { "(제목 없음)" } else { &subject });
    if text.chars().count() > MAX_CHARS {
        let cut: String = text.chars().take(MAX_CHARS - 1).collect();
        format!("{cut}…")
    } else {
        text
    }
}

/// Slack이 글 안의 `<...>`를 링크·호출로 바꾸지 않도록 바꿔 쓴다.
fn slack_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// 방해 금지 시간인가. `minute`은 자정부터의 분(0~1439). 시작과 끝이 같으면 꺼진 것으로 본다.
/// 밤을 넘기는 구간(22:00~07:00)도 된다.
pub fn is_quiet(minute: u32, from: u32, to: u32) -> bool {
    if from == to {
        false
    } else if from < to {
        (from..to).contains(&minute)
    } else {
        minute >= from || minute < to
    }
}

/// "22:30" → 1350. 모양이 다르면 `None`.
pub fn parse_clock(text: &str) -> Option<u32> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

pub struct Remote {
    http: reqwest::Client,
    telegram_base: String,
    /// 시험에서만 끈다: Slack 주소 검사
    check_slack_url: bool,
}

impl Default for Remote {
    fn default() -> Self {
        Self::new()
    }
}

impl Remote {
    pub fn new() -> Self {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).build().unwrap_or_else(|_| reqwest::Client::new());
        Self { http, telegram_base: TELEGRAM_BASE.to_string(), check_slack_url: true }
    }

    async fn post(&self, url: &str, body: serde_json::Value) -> Result<(), RemoteError> {
        // 오류 글에 주소(비밀 값)가 섞이지 않게 주소는 뺀다.
        let response = self.http.post(url).json(&body).send().await.map_err(|e| RemoteError::Network(e.without_url().to_string()))?;
        let status = response.status();
        if status.is_success() {
            Ok(())
        } else {
            Err(RemoteError::Rejected(status.as_u16()))
        }
    }

    pub async fn slack(&self, webhook_url: &str, text: &str) -> Result<(), RemoteError> {
        let url = webhook_url.trim();
        if self.check_slack_url && !url.starts_with(SLACK_PREFIX) {
            return Err(RemoteError::BadSlackUrl);
        }
        self.post(url, json!({ "text": slack_escape(text) })).await
    }

    pub async fn telegram(&self, token: &str, chat_id: &str, text: &str) -> Result<(), RemoteError> {
        let (token, chat_id) = (token.trim(), chat_id.trim());
        if token.is_empty() || chat_id.is_empty() {
            return Err(RemoteError::MissingTelegram);
        }
        // parse_mode를 주지 않는다: 제목 안의 기호가 서식으로 읽히지 않는다.
        self.post(&format!("{}/bot{token}/sendMessage", self.telegram_base), json!({ "chat_id": chat_id, "text": text, "disable_web_page_preview": true })).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::testing::{fake_server, parts};

    fn remote(base: &str) -> Remote {
        Remote { telegram_base: base.to_string(), check_slack_url: false, ..Remote::new() }
    }

    #[test]
    fn only_account_sender_and_subject_go_out_on_one_line() {
        let text = line(&Line { account: "회사", sender: "박세영 팀장", subject: "[회신 요망]\n3동 설계 변경안" });
        assert_eq!(text, "[회사] 박세영 팀장 · [회신 요망] 3동 설계 변경안");
        assert_eq!(line(&Line { account: "회사", sender: "a@b.c", subject: "  " }), "[회사] a@b.c · (제목 없음)");
        let long = line(&Line { account: "회사", sender: "a", subject: &"가".repeat(1000) });
        assert_eq!(long.chars().count(), MAX_CHARS);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn quiet_hours_may_cross_midnight() {
        let (from, to) = (parse_clock("22:00").unwrap(), parse_clock("07:00").unwrap());
        assert!(is_quiet(23 * 60, from, to));
        assert!(is_quiet(6 * 60 + 59, from, to));
        assert!(!is_quiet(7 * 60, from, to));
        assert!(!is_quiet(12 * 60, from, to));
        assert!(is_quiet(13 * 60, 12 * 60, 14 * 60));
        assert!(!is_quiet(0, 600, 600), "시작과 끝이 같으면 꺼진 것");
        assert_eq!(parse_clock("24:00"), None);
        assert_eq!(parse_clock("7시"), None);
    }

    #[tokio::test]
    async fn slack_gets_escaped_text_only() {
        let (url, seen) = fake_server(vec![(200, json!({}))]).await;
        remote("").slack(&url, "[회사] <!channel> & 제목").await.unwrap();
        let (_, body) = parts(&seen.lock().unwrap()[0]);
        assert_eq!(body, json!({ "text": "[회사] &lt;!channel&gt; &amp; 제목" }));
    }

    #[tokio::test]
    async fn slack_address_must_be_slack() {
        let err = Remote::new().slack("https://example.com/hook", "x").await.unwrap_err();
        assert_eq!(err, RemoteError::BadSlackUrl);
    }

    #[tokio::test]
    async fn telegram_sends_plain_text_to_the_chat() {
        let (url, seen) = fake_server(vec![(200, json!({ "ok": true })), (401, json!({ "ok": false }))]).await;
        let r = remote(&url);
        r.telegram("123:abc", "-1001", "[회사] *굵게* 아님").await.unwrap();
        let (head, body) = parts(&seen.lock().unwrap()[0]);
        assert!(head.starts_with("post /bot123:abc/sendmessage "));
        assert_eq!(body["chat_id"], "-1001");
        assert_eq!(body["text"], "[회사] *굵게* 아님");
        assert!(body.get("parse_mode").is_none());
        assert_eq!(r.telegram("bad", "-1001", "x").await.unwrap_err(), RemoteError::Rejected(401));
        assert_eq!(r.telegram("", "-1001", "x").await.unwrap_err(), RemoteError::MissingTelegram);
    }
}
