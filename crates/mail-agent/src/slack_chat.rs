//! Slack 채팅으로 메일 찾기: 사용자가 Slack 봇에게 보낸 1:1 메시지를 받아 답한다.
//!
//! Slack의 Socket Mode를 쓴다. 이 프로그램이 Slack으로 먼저 연결하므로(나가는 연결) 포트를 열지 않는다.
//! 여기서는 받기·보내기와 글 모양만 다룬다. 누구의 요청에 답할지, 무엇을 찾을지는 앱이 정한다.
//! 토큰은 앱이 OS 보안 저장소에서 꺼내 넘겨주고, 여기서는 어디에도 적지 않는다.

use std::future::Future;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

pub const SLACK_API: &str = "https://slack.com/api";
/// 봇 토큰과 앱 수준 토큰의 앞머리. 다른 값을 잘못 넣는 일을 막는다.
pub const BOT_PREFIX: &str = "xoxb-";
pub const APP_PREFIX: &str = "xapp-";
/// 한 번에 보내는 답의 최대 글자 수 (Slack은 4,000자 안쪽을 권한다).
const MAX_REPLY_CHARS: usize = 3500;
/// 이만큼 아무 소식이 없으면 연결이 죽은 것으로 보고 다시 잇는다 (Slack은 주기적으로 ping을 보낸다).
const SILENCE: Duration = Duration::from_secs(120);

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ChatError {
    #[error("Slack에 연결하지 못했습니다: {0}")]
    Network(String),
    #[error("Slack이 토큰을 받아 주지 않았습니다({0}). 토큰과 Slack 앱 설정을 확인해 주세요")]
    Refused(String),
    #[error("Slack의 답을 읽을 수 없습니다")]
    Invalid,
}

/// 사용자가 봇에게 보낸 1:1 메시지 한 건.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dm {
    /// 보낸 사람의 Slack 멤버 ID (U…)
    pub user: String,
    /// 답할 대화방
    pub channel: String,
    pub text: String,
}

/// Slack이 연결로 보내는 것.
#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    /// 받았다고 알려야 하는 묶음. 사람이 보낸 1:1 메시지면 `dm`이 있다
    Event { envelope_id: String, dm: Option<Dm> },
    /// Slack이 곧 이 연결을 닫는다. 새로 이어야 한다
    Disconnect,
    /// 인사 등 답할 것이 없는 것
    Other,
}

/// 연결로 온 글 한 건을 읽는다.
pub fn incoming(text: &str) -> Incoming {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return Incoming::Other };
    if v["type"] == "disconnect" {
        return Incoming::Disconnect;
    }
    let Some(envelope_id) = v["envelope_id"].as_str() else { return Incoming::Other };
    let event = &v["payload"]["event"];
    let field = |name: &str| event[name].as_str().map(str::to_string).filter(|s| !s.is_empty());
    // 사람이 직접 쓴 1:1 메시지만 받는다. 봇의 글, 고친 글·지운 글 알림(subtype)은 받지 않는다.
    let dm = (v["type"] == "events_api"
        && event["type"] == "message"
        && event["channel_type"] == "im"
        && event.get("subtype").is_none()
        && event.get("bot_id").is_none())
    .then(|| Some(Dm { user: field("user")?, channel: field("channel")?, text: field("text")? }))
    .flatten();
    Incoming::Event { envelope_id: envelope_id.to_string(), dm }
}

/// 사용자가 한 말의 뜻.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    Help,
    /// 방금 찾은 목록의 몇 번째 메일을 읽는다 (1부터)
    Read(usize),
    /// 메일을 찾는다
    Search(String),
}

/// 한 말을 가린다. "2번 읽어줘", "2", "3번 메일 보여줘"는 읽기, "도움말"은 안내, 나머지는 찾기다.
pub fn request(text: &str) -> Request {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let lower = line.to_lowercase();
    if lower.is_empty() || ["도움말", "도움", "help", "사용법", "?"].contains(&lower.as_str()) {
        return Request::Help;
    }
    let digits: String = lower.chars().take_while(char::is_ascii_digit).collect();
    if let Ok(n) = digits.parse::<usize>() {
        let rest = lower[digits.len()..].trim_start();
        let rest = rest.strip_prefix('번').unwrap_or(rest).trim();
        const READ_WORDS: [&str; 10] = ["", "읽어줘", "읽어 줘", "보여줘", "보여 줘", "열어줘", "열어 줘", "본문", "내용", "메일"];
        let plain = rest.trim_start_matches("메일").trim().trim_start_matches("본문").trim().trim_start_matches("내용").trim().trim_end_matches(['.', '!', '?']);
        if (1..=99).contains(&n) && (READ_WORDS.contains(&rest) || READ_WORDS.contains(&plain) || plain.starts_with("읽") || plain.starts_with("보여") || plain.starts_with("열어") || plain.starts_with("알려")) {
            return Request::Read(n);
        }
    }
    Request::Search(line)
}

/// AI를 쓰지 못할 때: 부탁하는 말을 걷어 내고 찾을 낱말만 남긴다.
pub fn plain_words(text: &str) -> String {
    const NOISE: [&str; 16] = [
        "찾아줘", "찾아", "찾아봐", "검색해줘", "검색", "보여줘", "알려줘", "메일", "이메일", "편지", "줘", "좀", "관련", "온", "에서", "있어?",
    ];
    text.split_whitespace().filter(|w| !NOISE.contains(&w.trim_end_matches(['.', '!', '?']))).collect::<Vec<_>>().join(" ")
}

/// 목록의 한 줄에 담는 것.
pub struct Row<'a> {
    pub date: &'a str,
    pub sender: &'a str,
    pub subject: &'a str,
    /// AI 요약 (없으면 빈 글)
    pub summary: &'a str,
    pub has_attachments: bool,
}

fn flat(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(text: &str, max: usize) -> String {
    if text.chars().count() > max {
        let cut: String = text.chars().take(max.saturating_sub(1)).collect();
        format!("{cut}…")
    } else {
        text.to_string()
    }
}

/// 찾은 결과를 답으로 쓴다. `more`는 다 보여 주지 못한 것이 있다는 뜻이다.
pub fn list_reply(what: &str, rows: &[Row<'_>], more: bool) -> String {
    if rows.is_empty() {
        return format!("{what}: 찾은 메일이 없습니다. 낱말을 바꾸거나 기간을 넓혀 보세요.");
    }
    let mut out = format!("{what}: {}통{}", rows.len(), if more { " (최근 것만)" } else { "" });
    for (i, r) in rows.iter().enumerate() {
        let subject = flat(r.subject);
        out.push_str(&format!(
            "\n{}. {} · {} · {}{}",
            i + 1,
            r.date,
            cut(&flat(r.sender), 40),
            cut(if subject.is_empty() { "(제목 없음)" } else { &subject }, 80),
            if r.has_attachments { " [첨부]" } else { "" }
        ));
        let summary = flat(r.summary);
        if !summary.is_empty() {
            out.push_str(&format!("\n    요약: {}", cut(&summary, 120)));
        }
    }
    out.push_str("\n본문을 보려면 \"2번 읽어줘\"처럼 번호로 말해 주세요.");
    cut(&out, MAX_REPLY_CHARS)
}

/// 메일 한 통을 답으로 쓴다. 본문은 `body_chars`자까지.
pub fn mail_reply(row: &Row<'_>, to: &str, body: &str, body_chars: usize, files: &[(&str, u64)]) -> String {
    let subject = flat(row.subject);
    let mut out = format!("{}\n보낸 사람: {}\n받는 사람: {}\n날짜: {}", if subject.is_empty() { "(제목 없음)" } else { &subject }, flat(row.sender), cut(&flat(to), 200), row.date);
    if !files.is_empty() {
        let names: Vec<String> = files.iter().take(5).map(|(name, size)| format!("{} ({})", cut(&flat(name), 60), crate::remote::size_text(*size))).collect();
        out.push_str(&format!("\n첨부: {}{}", names.join(", "), if files.len() > 5 { format!(" 외 {}개", files.len() - 5) } else { String::new() }));
    }
    let summary = flat(row.summary);
    if !summary.is_empty() {
        out.push_str(&format!("\n요약: {}", cut(&summary, 200)));
    }
    // 본문은 줄바꿈을 살리되 빈 줄은 줄인다.
    let body: String = body.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n");
    if !body.is_empty() {
        out.push_str(&format!("\n\n{}", cut(&body, body_chars)));
    }
    cut(&out, MAX_REPLY_CHARS)
}

pub const HELP: &str = "PJT Email에 받아 둔 메일을 찾아 드립니다.\n\
· 찾기: \"지난주 법원에서 온 메일\", \"안 읽은 청구서\", \"박세영 첨부 있는 메일\"\n\
· 읽기: 찾은 목록의 번호로 \"2번 읽어줘\"\n\
찾기와 읽기만 합니다. 지우기·보내기는 하지 않습니다.";

/// Slack 서버와 이야기하는 통로.
pub struct Slack {
    http: reqwest::Client,
    base: String,
}

impl Default for Slack {
    fn default() -> Self {
        Self::new()
    }
}

impl Slack {
    pub fn new() -> Self {
        Self::at(SLACK_API)
    }

    /// 시험에서는 가짜 서버 주소를 준다.
    pub fn at(base: &str) -> Self {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = reqwest::Client::builder().timeout(Duration::from_secs(20)).build().unwrap_or_else(|_| reqwest::Client::new());
        Self { http, base: base.trim_end_matches('/').to_string() }
    }

    async fn call(&self, method: &str, token: &str, body: Value) -> Result<Value, ChatError> {
        let response = self
            .http
            .post(format!("{}/{method}", self.base))
            .bearer_auth(token.trim())
            .json(&body)
            .send()
            .await
            .map_err(|e| ChatError::Network(e.without_url().to_string()))?;
        let v: Value = response.json().await.map_err(|_| ChatError::Invalid)?;
        if v["ok"] == true {
            Ok(v)
        } else {
            // Slack은 까닭을 짧은 영문 낱말로 준다(invalid_auth, missing_scope 등). 토큰은 들어 있지 않다.
            Err(ChatError::Refused(crate::provider::one_line(v["error"].as_str().unwrap_or("unknown"), 60)))
        }
    }

    /// 앱 수준 토큰으로 연결 주소(wss)를 받는다.
    pub async fn socket_url(&self, app_token: &str) -> Result<String, ChatError> {
        let v = self.call("apps.connections.open", app_token, json!({})).await?;
        v["url"].as_str().filter(|u| u.starts_with("wss://") || u.starts_with("ws://")).map(str::to_string).ok_or(ChatError::Invalid)
    }

    /// 봇 토큰이 맞는지 본다. 봇이 속한 워크스페이스 이름을 돌려준다.
    pub async fn who(&self, bot_token: &str) -> Result<String, ChatError> {
        let v = self.call("auth.test", bot_token, json!({})).await?;
        Ok(v["team"].as_str().unwrap_or_default().to_string())
    }

    /// 대화방에 글을 쓴다. 서식 없이 보낸다(메일 제목 속 기호가 서식·호출로 읽히지 않게).
    pub async fn say(&self, bot_token: &str, channel: &str, text: &str) -> Result<(), ChatError> {
        let text = text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        self.call("chat.postMessage", bot_token, json!({ "channel": channel, "text": text, "mrkdwn": false, "unfurl_links": false, "unfurl_media": false })).await.map(|_| ())
    }

    /// 연결 하나로 메시지를 받아 답한다. 연결이 끝나면(Slack이 닫음·끊김) 돌아온다. 다시 잇는 것은 부르는 쪽이 한다.
    /// `on_ready`는 연결이 맺어졌을 때 한 번 불린다. `answer`가 `None`을 주면 답하지 않는다.
    pub async fn serve<F, Fut>(&self, app_token: &str, bot_token: &str, on_ready: impl FnOnce(), answer: F) -> Result<(), ChatError>
    where
        F: Fn(Dm) -> Fut,
        Fut: Future<Output = Option<String>>,
    {
        let url = self.socket_url(app_token).await?;
        let (mut socket, _) = tokio_tungstenite::connect_async(url.as_str()).await.map_err(|e| ChatError::Network(net_error(&e)))?;
        on_ready();
        loop {
            let message = match tokio::time::timeout(SILENCE, socket.next()).await {
                Err(_) => return Err(ChatError::Network("한동안 소식이 없어 다시 잇습니다".into())),
                Ok(None) => return Ok(()),
                Ok(Some(Err(e))) => return Err(ChatError::Network(net_error(&e))),
                Ok(Some(Ok(message))) => message,
            };
            let text = match message {
                Message::Text(text) => text.to_string(),
                Message::Close(_) => return Ok(()),
                // ping에는 라이브러리가 알아서 답한다.
                _ => continue,
            };
            match incoming(&text) {
                Incoming::Disconnect => return Ok(()),
                Incoming::Other => {}
                Incoming::Event { envelope_id, dm } => {
                    // 먼저 받았다고 알린다. 늦으면 Slack이 같은 메시지를 다시 보낸다.
                    let ack = json!({ "envelope_id": envelope_id }).to_string();
                    socket.send(Message::text(ack)).await.map_err(|e| ChatError::Network(net_error(&e)))?;
                    if let Some(dm) = dm {
                        let channel = dm.channel.clone();
                        if let Some(reply) = answer(dm).await {
                            // 답을 보내지 못해도 연결은 이어 간다.
                            let _ = self.say(bot_token, &channel, &reply).await;
                        }
                    }
                }
            }
        }
    }
}

/// 연결 오류를 한 줄로. 주소(일회용 표가 들어 있다)는 싣지 않는다.
fn net_error(e: &tokio_tungstenite::tungstenite::Error) -> String {
    use tokio_tungstenite::tungstenite::Error;
    match e {
        Error::ConnectionClosed | Error::AlreadyClosed => "연결이 닫혔습니다".into(),
        Error::Io(io) => format!("입출력 오류({})", io.kind()),
        Error::Tls(_) => "보안 연결(TLS) 오류".into(),
        Error::Http(response) => format!("연결 거절({})", response.status().as_u16()),
        _ => "웹소켓 오류".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::testing::{fake_server, parts};

    fn envelope(event: Value) -> String {
        json!({ "envelope_id": "e1", "type": "events_api", "payload": { "event": event } }).to_string()
    }

    #[test]
    fn only_a_persons_direct_message_is_taken() {
        let dm = envelope(json!({ "type": "message", "channel_type": "im", "user": "U1", "channel": "D1", "text": "법원 메일" }));
        assert_eq!(
            incoming(&dm),
            Incoming::Event { envelope_id: "e1".into(), dm: Some(Dm { user: "U1".into(), channel: "D1".into(), text: "법원 메일".into() }) }
        );
        // 채널의 글, 봇의 글, 고친 글 알림, 글 없는 메시지는 받았다고만 알리고 답하지 않는다.
        for event in [
            json!({ "type": "message", "channel_type": "channel", "user": "U1", "channel": "C1", "text": "x" }),
            json!({ "type": "message", "channel_type": "im", "user": "U1", "bot_id": "B1", "channel": "D1", "text": "x" }),
            json!({ "type": "message", "channel_type": "im", "subtype": "message_changed", "channel": "D1" }),
            json!({ "type": "message", "channel_type": "im", "user": "U1", "channel": "D1", "text": "" }),
            json!({ "type": "app_mention", "user": "U1", "channel": "C1", "text": "x" }),
        ] {
            assert_eq!(incoming(&envelope(event)), Incoming::Event { envelope_id: "e1".into(), dm: None });
        }
        assert_eq!(incoming(r#"{"type":"hello"}"#), Incoming::Other);
        assert_eq!(incoming(r#"{"type":"disconnect","reason":"refresh_requested"}"#), Incoming::Disconnect);
        assert_eq!(incoming("not json"), Incoming::Other);
    }

    #[test]
    fn a_number_reads_and_anything_else_searches() {
        for text in ["2번 읽어줘", "2", "2번", " 2번  메일 보여줘 ", "2번 본문 알려줘", "2번 열어줘."] {
            assert_eq!(request(text), Request::Read(2), "{text}");
        }
        assert_eq!(request("도움말"), Request::Help);
        assert_eq!(request("  "), Request::Help);
        // 숫자로 시작해도 읽으라는 말이 아니면 찾는다.
        for text in ["2026가합7651 사건 메일", "12월 청구서", "3동 설계 변경안", "0번 읽어줘", "지난주 법원에서 온 메일 찾아줘"] {
            assert!(matches!(request(text), Request::Search(_)), "{text}");
        }
        assert_eq!(plain_words("법원 메일 좀 찾아줘"), "법원");
        assert_eq!(plain_words("현대캐피탈 해지 확인서"), "현대캐피탈 해지 확인서");
    }

    #[test]
    fn replies_are_plain_and_bounded() {
        let rows = [
            Row { date: "12-07", sender: "박세영\n팀장", subject: "변경안", summary: "금요일까지 검토 요청", has_attachments: true },
            Row { date: "12-06", sender: "a@b.c", subject: " ", summary: "", has_attachments: false },
        ];
        let text = list_reply("\"변경안\"", &rows, true);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "\"변경안\": 2통 (최근 것만)");
        assert_eq!(lines[1], "1. 12-07 · 박세영 팀장 · 변경안 [첨부]");
        assert_eq!(lines[2], "    요약: 금요일까지 검토 요청");
        assert_eq!(lines[3], "2. 12-06 · a@b.c · (제목 없음)");
        assert!(list_reply("\"x\"", &[], false).contains("찾은 메일이 없습니다"));

        let mail = mail_reply(&rows[0], "me@my.example", &"가나다\n\n\n라마바\n".repeat(2000), 100, &[("도면.pdf", 2_621_440)]);
        assert!(mail.contains("첨부: 도면.pdf (2.5MB)") && mail.contains("요약: 금요일까지 검토 요청"));
        let body = mail.split("\n\n").nth(1).unwrap();
        assert_eq!(body.chars().count(), 100);
        assert!(!body.contains("\n\n") && body.ends_with('…'));
    }

    #[tokio::test]
    async fn slack_calls_carry_the_right_token_and_escape_text() {
        let (url, seen) = fake_server(vec![
            (200, json!({ "ok": true, "url": "wss://example.invalid/link" })),
            (200, json!({ "ok": true, "team": "우리 회사" })),
            (200, json!({ "ok": true })),
            (200, json!({ "ok": false, "error": "invalid_auth" })),
        ])
        .await;
        let slack = Slack::at(&url);
        assert_eq!(slack.socket_url("xapp-1").await.unwrap(), "wss://example.invalid/link");
        assert_eq!(slack.who("xoxb-1").await.unwrap(), "우리 회사");
        slack.say("xoxb-1", "D1", "<!channel> & 제목").await.unwrap();
        assert_eq!(slack.who("xoxb-bad").await.unwrap_err(), ChatError::Refused("invalid_auth".into()));

        let requests = seen.lock().unwrap();
        let (head, _) = parts(&requests[0]);
        assert!(head.starts_with("post /apps.connections.open ") && head.contains("authorization: bearer xapp-1"));
        let (head, body) = parts(&requests[2]);
        assert!(head.starts_with("post /chat.postmessage ") && head.contains("authorization: bearer xoxb-1"));
        assert_eq!(body["text"], "&lt;!channel&gt; &amp; 제목");
        assert_eq!((body["channel"].as_str(), body["mrkdwn"].as_bool()), (Some("D1"), Some(false)));
    }

    #[tokio::test]
    async fn a_message_is_acknowledged_answered_and_the_link_ends_on_disconnect() {
        // 가짜 Slack: 연결되면 인사, 메시지 한 건, (받았다는 답을 기다린 뒤) 끊겠다는 알림을 보낸다.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws_url = format!("ws://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            ws.send(Message::text(r#"{"type":"hello"}"#)).await.unwrap();
            ws.send(Message::text(envelope(json!({ "type": "message", "channel_type": "im", "user": "U1", "channel": "D1", "text": "법원 메일" })))).await.unwrap();
            let ack = ws.next().await.unwrap().unwrap().to_string();
            ws.send(Message::text(r#"{"type":"disconnect"}"#)).await.unwrap();
            ack
        });
        let (url, seen) = fake_server(vec![(200, json!({ "ok": true, "url": ws_url })), (200, json!({ "ok": true }))]).await;
        let ready = std::sync::atomic::AtomicBool::new(false);
        let result = Slack::at(&url)
            .serve("xapp-1", "xoxb-1", || ready.store(true, std::sync::atomic::Ordering::SeqCst), |dm| async move { Some(format!("{}에게: {} 찾음", dm.user, dm.text)) })
            .await;
        assert_eq!(result, Ok(()));
        assert!(ready.load(std::sync::atomic::Ordering::SeqCst));
        assert_eq!(serde_json::from_str::<Value>(&server.await.unwrap()).unwrap(), json!({ "envelope_id": "e1" }));
        let (head, body) = parts(&seen.lock().unwrap()[1]);
        assert!(head.starts_with("post /chat.postmessage "));
        assert_eq!((body["channel"].as_str(), body["text"].as_str()), (Some("D1"), Some("U1에게: 법원 메일 찾음")));
    }
}
