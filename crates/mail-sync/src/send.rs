//! 메일 만들기와 SMTP 발송.

use lettre::message::header::ContentType;
use base64::Engine as _;
use lettre::message::{Attachment, Mailbox, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::{Credentials, Mechanism};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use mail_core::model::{Address, Security, ServerEndpoint};

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error("받는 사람이 없습니다")]
    NoRecipient,
    #[error("주소를 읽을 수 없습니다: {0}")]
    BadAddress(String),
    #[error("메일을 만들지 못했습니다: {0}")]
    Build(String),
    #[error("보내는 서버({0})에서 보내지 못했습니다: {1}")]
    Smtp(String, String),
}

#[derive(Debug, Clone)]
pub struct OutAttachment {
    pub name: String,
    pub mime: String,
    pub data: Vec<u8>,
}

/// 보낼 메일.
#[derive(Debug, Clone, Default)]
pub struct Outgoing {
    pub from: Option<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub bcc: Vec<Address>,
    pub subject: String,
    /// 서식 있는 본문
    pub html: String,
    /// 같은 내용의 글만 있는 본문 (HTML을 못 보는 프로그램용)
    pub text: String,
    /// 답장일 때: 원래 메일의 Message-ID
    pub in_reply_to: Option<String>,
    /// 대화의 첫 메일 Message-ID (없으면 in_reply_to를 쓴다)
    pub thread_root: Option<String>,
    pub attachments: Vec<OutAttachment>,
}

fn mailbox(a: &Address) -> Result<Mailbox, SendError> {
    let email = a.email.trim().parse().map_err(|_| SendError::BadAddress(a.email.clone()))?;
    Ok(Mailbox::new(a.name.clone().filter(|n| !n.trim().is_empty()), email))
}

fn bracket(id: &str) -> String {
    format!("<{}>", id.trim().trim_matches(['<', '>']))
}

/// 보낼 수 있는 메일(RFC 5322)로 만든다. 숨은 참조는 봉투에만 남고 머리글에는 적히지 않는다.
pub fn build(mail: &Outgoing) -> Result<Message, SendError> {
    if mail.to.is_empty() && mail.cc.is_empty() && mail.bcc.is_empty() {
        return Err(SendError::NoRecipient);
    }
    let from = mail.from.as_ref().ok_or_else(|| SendError::Build("보내는 사람이 없습니다".into()))?;
    let mut builder = Message::builder().from(mailbox(from)?).subject(mail.subject.trim()).message_id(None);
    for a in &mail.to {
        builder = builder.to(mailbox(a)?);
    }
    for a in &mail.cc {
        builder = builder.cc(mailbox(a)?);
    }
    for a in &mail.bcc {
        builder = builder.bcc(mailbox(a)?);
    }
    if let Some(parent) = &mail.in_reply_to {
        let parent = bracket(parent);
        let references = match &mail.thread_root {
            Some(root) if bracket(root) != parent => format!("{} {parent}", bracket(root)),
            _ => parent.clone(),
        };
        builder = builder.in_reply_to(parent).references(references);
    }

    // 본문에 박힌 그림(서명 로고 등)은 메일 안에 따로 싣고 본문에서는 이름(cid)으로 가리킨다.
    // data: 주소 그대로 보내면 Gmail 등 여러 프로그램이 그림을 보여 주지 않는다.
    let (html, images) = lift_inline_images(&mail.html);
    let body = if images.is_empty() {
        MultiPart::alternative_plain_html(mail.text.clone(), html)
    } else {
        let mut related = MultiPart::related().singlepart(SinglePart::html(html));
        for (cid, mime, data) in images {
            let content_type = ContentType::parse(&mime).map_err(|e| SendError::Build(e.to_string()))?;
            related = related.singlepart(Attachment::new_inline(cid).body(data, content_type));
        }
        MultiPart::alternative().singlepart(SinglePart::plain(mail.text.clone())).multipart(related)
    };
    let message = if mail.attachments.is_empty() {
        builder.multipart(body)
    } else {
        let mut mixed = MultiPart::mixed().multipart(body);
        for file in &mail.attachments {
            let content_type = ContentType::parse(&file.mime)
                .unwrap_or_else(|_| ContentType::parse("application/octet-stream").expect("고정 값"));
            mixed = mixed.singlepart(Attachment::new(file.name.clone()).body(file.data.clone(), content_type));
        }
        builder.multipart(mixed)
    };
    message.map_err(|e| SendError::Build(e.to_string()))
}

/// `<img src="data:image/png;base64,…">`를 `cid:` 참조로 바꾸고 그림 내용을 따로 돌려준다: (cid, mime, 내용).
fn lift_inline_images(html: &str) -> (String, Vec<(String, String, Vec<u8>)>) {
    const MARK: &str = "src=\"data:image/";
    let mut out = String::with_capacity(html.len());
    let mut images = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find(MARK) {
        let after = &rest[start + MARK.len()..];
        // "png;base64,AAAA…" 다음의 닫는 따옴표까지가 그림 하나다.
        let parsed = after.find('"').and_then(|end| {
            let (kind, data) = after[..end].split_once(";base64,")?;
            let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?;
            Some((end, kind.to_string(), bytes))
        });
        match parsed {
            Some((end, kind, bytes)) => {
                let cid = format!("img{}@pjt-email", images.len() + 1);
                out.push_str(&rest[..start]);
                out.push_str(&format!("src=\"cid:{cid}\""));
                images.push((cid, format!("image/{kind}"), bytes));
                rest = &after[end + 1..];
            }
            None => {
                // 읽을 수 없는 것은 그대로 둔다.
                out.push_str(&rest[..start + MARK.len()]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    (out, images)
}

/// SMTP 서버로 보낸다.
pub async fn send(endpoint: &ServerEndpoint, username: &str, password: &str, message: Message) -> Result<(), SendError> {
    let host = endpoint.host.as_str();
    let fail = |e: lettre::transport::smtp::Error| SendError::Smtp(host.to_string(), e.to_string());
    let builder = match endpoint.security {
        Security::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(host),
        Security::StartTls => AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(host),
    }
    .map_err(fail)?;
    // 접근 토큰이면 XOAUTH2로, 아니면 비밀번호로 로그인한다.
    let builder = match crate::auth::parse(password) {
        crate::auth::Auth::Password(password) => builder.credentials(Credentials::new(username.to_string(), password.to_string())),
        crate::auth::Auth::Bearer(token) => {
            builder.credentials(Credentials::new(username.to_string(), token.to_string())).authentication(vec![Mechanism::Xoauth2])
        }
    };
    let transport = builder
        .port(endpoint.port)
        .timeout(Some(std::time::Duration::from_secs(60)))
        .build();
    transport.send(message).await.map_err(fail)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn addr(name: Option<&str>, email: &str) -> Address {
        Address { name: name.map(str::to_string), email: email.to_string() }
    }

    #[test]
    fn builds_a_reply_with_korean_text_and_attachment() {
        let mail = Outgoing {
            from: Some(addr(Some("김현장"), "me@example.com")),
            to: vec![addr(Some("박서연"), "park@example.com")],
            bcc: vec![addr(None, "hidden@example.com")],
            subject: "Re: 설계 변경안".into(),
            html: "<p>확인했습니다.</p>".into(),
            text: "확인했습니다.".into(),
            in_reply_to: Some("m2@example.com".into()),
            thread_root: Some("<m1@example.com>".into()),
            attachments: vec![OutAttachment { name: "견적서.pdf".into(), mime: "application/pdf".into(), data: b"%PDF".to_vec() }],
            ..Default::default()
        };
        let message = build(&mail).unwrap();
        let raw = message.formatted();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("In-Reply-To: <m2@example.com>"));
        assert!(text.contains("References: <m1@example.com> <m2@example.com>"));
        assert!(!text.contains("hidden@example.com"), "숨은 참조가 머리글에 남았다");
        assert_eq!(message.envelope().to().len(), 2);

        // 받는 쪽에서 읽은 것처럼 다시 풀어 본다.
        let header = parse::parse_header(&raw);
        assert_eq!(header.subject, "Re: 설계 변경안");
        assert_eq!(header.from.unwrap().name.as_deref(), Some("김현장"));
        let body = parse::parse_body(&raw);
        assert_eq!(body.text.as_deref().map(str::trim), Some("확인했습니다."));
        assert!(body.html.unwrap().contains("확인했습니다."));
        assert_eq!(body.attachments[0].name, "견적서.pdf");
        assert_eq!(parse::extract_attachment(&raw, 0).unwrap().1, b"%PDF");
    }

    #[test]
    fn embedded_images_travel_inside_the_mail_and_are_not_listed_as_attachments() {
        let (html, images) = lift_inline_images("<p>a</p><img src=\"data:image/png;base64,iVBORw==\" width=\"96\"><img src=\"data:image/png;base64,***\"><img src=\"https://x/y.png\">");
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].1, "image/png");
        assert_eq!(images[0].2, [0x89, b'P', b'N', b'G']);
        assert!(html.contains("src=\"cid:img1@pjt-email\" width=\"96\""));
        assert!(html.contains("data:image/png;base64,***"), "읽을 수 없는 것은 그대로");
        assert!(html.contains("https://x/y.png"));

        let mail = Outgoing {
            from: Some(addr(None, "me@example.com")),
            to: vec![addr(None, "you@example.com")],
            subject: "서명".into(),
            html: "<p>본문</p><img src=\"data:image/png;base64,iVBORw==\">".into(),
            text: "본문".into(),
            ..Default::default()
        };
        let raw = build(&mail).unwrap().formatted();
        let text = String::from_utf8_lossy(&raw);
        assert!(text.contains("multipart/related"));
        assert!(text.contains("Content-ID: <img1@pjt-email>"));
        assert!(!text.contains("data:image"));
        let body = parse::parse_body(&raw);
        assert!(body.attachments.is_empty(), "서명 그림이 첨부로 보이면 안 된다");
        assert!(body.html.unwrap().contains("cid:img1@pjt-email"));
    }

    #[test]
    fn refuses_mail_without_recipients_or_with_bad_address() {
        let mut mail = Outgoing { from: Some(addr(None, "me@example.com")), ..Default::default() };
        assert!(matches!(build(&mail), Err(SendError::NoRecipient)));
        mail.to = vec![addr(None, "not an address")];
        assert!(matches!(build(&mail), Err(SendError::BadAddress(_))));
    }
}
