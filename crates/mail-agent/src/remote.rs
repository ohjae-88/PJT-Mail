//! 원격 알림: 중요한 메일이 오면 Slack(수신 웹훅)이나 Telegram(봇)으로 한 줄을 보낸다.
//!
//! 기본으로 나가는 것은 "계정 이름 · 보낸 사람 · 제목" 한 줄이다. 사용자가 설정에서 켜면
//! AI 요약, 본문 앞부분, 첨부 파일의 이름·크기를 덧붙인다. 첨부 파일 자체는 보내지 않는다.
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

/// 알릴 메일 한 통에서 나갈 수 있는 것 전부. 사용자가 고르지 않은 것은 `None`(첨부는 빈 목록)으로 온다.
#[derive(Default)]
pub struct Notice<'a> {
    pub account: Option<&'a str>,
    pub sender: Option<&'a str>,
    pub subject: Option<&'a str>,
    /// AI가 쓴 한 줄 요약
    pub summary: Option<&'a str>,
    /// 본문 글과 보낼 글자 수
    pub body: Option<(&'a str, usize)>,
    /// 첨부 파일의 이름과 크기(바이트)
    pub attachments: Vec<(&'a str, u64)>,
    /// 첨부가 있지만 이름을 아직 모른다
    pub has_attachments: bool,
}

/// 본문 앞부분으로 보낼 수 있는 글자 수의 범위.
pub const BODY_CHARS: std::ops::RangeInclusive<usize> = 50..=1000;
/// 알림에 적는 첨부 파일 수.
const MAX_FILES: usize = 5;

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() > max {
        let cut: String = text.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    } else {
        text.to_string()
    }
}

pub fn size_text(bytes: u64) -> String {
    match bytes {
        0..=1023 => format!("{bytes}B"),
        1024..=1_048_575 => format!("{}KB", bytes.div_ceil(1024)),
        _ => format!("{:.1}MB", bytes as f64 / 1_048_576.0),
    }
}

/// 보낼 글을 만든다. 첫 줄은 "[계정] 보낸 사람 · 제목"이고, 고른 것만 아래에 한 줄씩 붙는다.
pub fn notice(n: &Notice<'_>) -> String {
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut head = String::new();
    if let Some(account) = n.account.map(flat).filter(|a| !a.is_empty()) {
        head = format!("[{account}]");
    }
    let who_what: Vec<String> = [
        n.sender.map(flat).filter(|s| !s.is_empty()),
        n.subject.map(|s| Some(flat(s)).filter(|s| !s.is_empty()).unwrap_or_else(|| "(제목 없음)".into())),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !who_what.is_empty() {
        if !head.is_empty() {
            head.push(' ');
        }
        head.push_str(&who_what.join(" · "));
    }
    let mut lines = vec![if head.is_empty() { "중요한 메일이 왔습니다".to_string() } else { cut(&head, MAX_CHARS) }];
    if let Some(summary) = n.summary.map(flat).filter(|s| !s.is_empty()) {
        lines.push(format!("요약: {}", cut(&summary, MAX_CHARS)));
    }
    if let Some((body, chars)) = n.body {
        let body = flat(body);
        if !body.is_empty() {
            lines.push(format!("본문: {}", cut(&body, chars.clamp(*BODY_CHARS.start(), *BODY_CHARS.end()))));
        }
    }
    if !n.attachments.is_empty() {
        let mut files: Vec<String> =
            n.attachments.iter().take(MAX_FILES).map(|(name, size)| format!("{} ({})", cut(&flat(name), 60), size_text(*size))).collect();
        if n.attachments.len() > MAX_FILES {
            files.push(format!("외 {}개", n.attachments.len() - MAX_FILES));
        }
        lines.push(format!("첨부: {}", files.join(", ")));
    } else if n.has_attachments {
        lines.push("첨부: 있음".into());
    }
    lines.join("\n")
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
    fn only_the_picked_parts_go_out() {
        let all = Notice {
            account: Some("회사"),
            sender: Some("박세영"),
            subject: Some("변경안"),
            summary: Some("3동 설계를\n바꾸자는 제안"),
            body: Some((&"가".repeat(500), 50)),
            attachments: vec![("도면.pdf", 2_621_440), ("메모.txt", 300)],
            has_attachments: true,
        };
        let text = notice(&all);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "[회사] 박세영 · 변경안");
        assert_eq!(lines[1], "요약: 3동 설계를 바꾸자는 제안");
        assert_eq!(lines[2].chars().count(), "본문: ".chars().count() + 50);
        assert_eq!(lines[3], "첨부: 도면.pdf (2.5MB), 메모.txt (300B)");

        // 기본(계정·보낸 사람·제목)은 예전의 한 줄과 같다.
        let basic = Notice { account: Some("회사"), sender: Some("a@b.c"), subject: Some(" "), ..Default::default() };
        assert_eq!(notice(&basic), line(&Line { account: "회사", sender: "a@b.c", subject: " " }));
        // 요약만 고르면 요약만, 아무것도 고르지 않아도 빈 글은 보내지 않는다.
        assert_eq!(notice(&Notice { summary: Some("요약"), ..Default::default() }), "중요한 메일이 왔습니다\n요약: 요약");
        assert_eq!(notice(&Notice { has_attachments: true, ..Default::default() }), "중요한 메일이 왔습니다\n첨부: 있음");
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
