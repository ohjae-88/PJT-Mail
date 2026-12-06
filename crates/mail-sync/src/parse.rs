//! 받은 메일(RFC 5322) 바이트를 저장용 값으로 바꾼다.

use mail_core::model::{Address, AttachmentMeta, MessageBody, Signals};
use mail_parser::{Message, MessageParser};

/// 목록에 보이는 본문 한 줄의 최대 글자 수.
const SNIPPET_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedHeader {
    pub message_id_header: Option<String>,
    pub thread_key: String,
    pub from: Option<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    /// Date 헤더 (UTC, unix epoch 초). 없거나 읽을 수 없으면 None.
    pub date: Option<i64>,
    /// 헤더만 보고 짐작한 값(multipart/mixed). 본문을 받으면 정확한 값으로 바뀐다.
    pub maybe_attachments: bool,
    /// 분류 규칙이 쓰는 신호 (발신 인증 결과, 수신거부 헤더 등)
    pub signals: Signals,
}

/// 헤더 블록(또는 메일 전체)에서 목록에 필요한 값을 뽑는다. 깨진 헤더는 빈 값으로 둔다.
pub fn parse_header(raw: &[u8]) -> ParsedHeader {
    let Some(msg) = MessageParser::default().parse(raw) else {
        return ParsedHeader::default();
    };
    let signals = signals_of(raw);
    let subject = msg.subject().unwrap_or_default().trim().to_string();
    let message_id_header = msg.message_id().map(str::to_string);
    // 대화의 첫 메일 ID로 묶는다: References의 첫 값 → In-Reply-To → 자기 Message-ID → 제목.
    let thread_key = msg
        .references()
        .and_then(|l| l.get(0))
        .or_else(|| msg.in_reply_to().and_then(|l| l.get(0)))
        .map(str::to_string)
        .or_else(|| message_id_header.clone())
        .unwrap_or_else(|| normalize_subject(&subject));
    let maybe_attachments = msg
        .content_type()
        .is_some_and(|ct| ct.ctype().eq_ignore_ascii_case("multipart") && ct.subtype().is_some_and(|s| s.eq_ignore_ascii_case("mixed")));

    ParsedHeader {
        message_id_header,
        thread_key,
        from: msg.from().and_then(|l| l.first()).and_then(mailbox),
        to: msg.to().map(|l| l.mailboxes().filter_map(mailbox).collect()).unwrap_or_default(),
        cc: msg.cc().map(|l| l.mailboxes().filter_map(mailbox).collect()).unwrap_or_default(),
        subject,
        date: msg.date().map(|d| d.to_timestamp()),
        maybe_attachments,
        signals,
    }
}

/// 헤더에서 분류용 신호를 뽑는다.
///
/// 인증 결과는 **맨 위** `Authentication-Results`만 믿는다. 받는 서버가 맨 위에 붙이고,
/// 그 아래 것은 보낸 쪽이 지어내 넣을 수 있기 때문이다.
pub fn signals_of(raw: &[u8]) -> Signals {
    let mut signals = Signals::default();
    let mut auth_seen = false;
    for (name, value) in header_lines(raw) {
        let value = value.to_ascii_lowercase();
        match name.to_ascii_lowercase().as_str() {
            "authentication-results" if !auth_seen => {
                auth_seen = true;
                signals.spf = auth_result(&value, "spf").or(signals.spf);
                signals.dkim = auth_result(&value, "dkim");
                signals.dmarc = auth_result(&value, "dmarc");
            }
            // 인증 결과를 따로 적지 않는 서버는 SPF만 이 헤더로 알려 준다.
            "received-spf" if signals.spf.is_none() && !auth_seen => {
                let verdict = value.split_whitespace().next().unwrap_or_default();
                signals.spf = verdict_of(verdict);
            }
            "list-unsubscribe" | "list-id" => signals.list = true,
            "precedence" => signals.bulk |= ["bulk", "list", "junk"].contains(&value.trim()),
            "auto-submitted" => signals.bulk |= value.trim() != "no",
            _ => {}
        }
    }
    signals
}

/// "spf=pass ..." 같은 항목에서 통과 여부를 읽는다. 항목이 없거나 판정이 안 났으면 None.
fn auth_result(value: &str, method: &str) -> Option<bool> {
    let key = format!("{method}=");
    let mut rest = value;
    while let Some(at) = rest.find(&key) {
        let boundary = at == 0 || !rest.as_bytes()[at - 1].is_ascii_alphanumeric();
        let after = &rest[at + key.len()..];
        if boundary {
            let verdict: String = after.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
            return verdict_of(&verdict);
        }
        rest = after;
    }
    None
}

fn verdict_of(verdict: &str) -> Option<bool> {
    match verdict {
        "pass" => Some(true),
        "fail" | "softfail" | "hardfail" | "reject" => Some(false),
        // none·neutral·temperror 등은 알 수 없음으로 둔다.
        _ => None,
    }
}

/// 헤더 블록을 (이름, 값)으로 나눈다. 여러 줄로 접힌 값은 한 줄로 편다.
fn header_lines(raw: &[u8]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in raw.split(|b| *b == b'\n') {
        let line = String::from_utf8_lossy(line);
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            break; // 헤더 끝
        }
        if line.starts_with([' ', '\t']) {
            if let Some((_, value)) = out.last_mut() {
                value.push(' ');
                value.push_str(line.trim());
            }
        } else if let Some((name, value)) = line.split_once(':') {
            out.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    out
}

/// 메일 전체에서 본문과 첨부 정보를 뽑는다.
pub fn parse_body(raw: &[u8]) -> MessageBody {
    let Some(msg) = MessageParser::default().parse(raw) else {
        return MessageBody::default();
    };
    let text = msg.body_text(0).map(|t| t.into_owned());
    // 글만 있는 메일도 body_html은 변환한 HTML을 돌려주므로, 실제 HTML 파트가 있을 때만 저장한다.
    let html = has_html_part(&msg).then(|| msg.body_html(0).map(|h| h.into_owned())).flatten();
    let snippet = snippet_of(text.as_deref().unwrap_or_default());
    let attachments = listed_attachments(&msg).map(|part| meta_of(&part)).collect();
    MessageBody { text, html, snippet, attachments }
}

/// 메일 전체에서 `index`번째 첨부의 내용. 순서는 [`parse_body`]가 돌려준 목록과 같다.
pub fn extract_attachment(raw: &[u8], index: usize) -> Option<(AttachmentMeta, Vec<u8>)> {
    let msg = MessageParser::default().parse(raw)?;
    let part = listed_attachments(&msg).nth(index)?;
    Some((meta_of(&part), part.decoded().into_owned()))
}

/// 메일의 모든 첨부(전달할 때 쓴다).
pub fn extract_attachments(raw: &[u8]) -> Vec<(AttachmentMeta, Vec<u8>)> {
    let Some(msg) = MessageParser::default().parse(raw) else { return Vec::new() };
    listed_attachments(&msg).map(|part| (meta_of(&part), part.decoded().into_owned())).collect()
}

/// 목록에 보이는 첨부. 이름 없이 본문에 박힌 그림(서명 로고 등)은 뺀다.
fn listed_attachments<'x>(msg: &'x Message<'x>) -> impl Iterator<Item = mail_parser::MessagePart<'x>> + use<'x> {
    msg.attachments().filter(|part| !part.is_inline() || part.attachment_name().is_some())
}

fn meta_of(part: &mail_parser::MessagePart<'_>) -> AttachmentMeta {
    let mime = part
        .content_type()
        .map(|ct| match ct.subtype() {
            Some(sub) => format!("{}/{}", ct.ctype(), sub).to_ascii_lowercase(),
            None => ct.ctype().to_ascii_lowercase(),
        })
        .unwrap_or_else(|| "application/octet-stream".to_string());
    AttachmentMeta {
        name: part.attachment_name().unwrap_or("이름 없는 첨부").to_string(),
        mime,
        size: part.decoded_len() as u64,
    }
}

fn has_html_part(msg: &Message<'_>) -> bool {
    msg.html_body().any(|part| part.is_content_type("text", "html"))
}

fn mailbox(m: mail_parser::Mailbox<'_>) -> Option<Address> {
    let email = m.address()?.trim();
    if email.is_empty() {
        return None;
    }
    let name = m.name().map(str::trim).filter(|n| !n.is_empty()).map(str::to_string);
    Some(Address { name, email: email.to_string() })
}

/// 공백을 한 칸으로 줄이고 앞부분만 남긴다.
fn snippet_of(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.chars().count() >= SNIPPET_CHARS {
            break;
        }
    }
    out.chars().take(SNIPPET_CHARS).collect()
}

/// "Re:", "FW:", "답장:" 같은 머리말을 뗀 제목.
fn normalize_subject(subject: &str) -> String {
    let mut s = subject.trim();
    loop {
        let lower = s.to_lowercase();
        let cut = ["re:", "fw:", "fwd:", "답장:", "전달:", "회신:"]
            .iter()
            .find(|p| lower.starts_with(**p))
            .map(|p| p.len());
        match cut {
            Some(n) => s = s[n..].trim_start(),
            None => break,
        }
    }
    s.to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KOREAN_UTF8: &[u8] = b"From: =?UTF-8?B?67CV7ISc7Jew?= <park@hanbit.example>\r\n\
To: kim@hanbit.example, =?UTF-8?B?7J2064+E7Jyk?= <lee@daehan.example>\r\n\
Cc: team@hanbit.example\r\n\
Subject: =?UTF-8?B?W+2ajOyLoCDsmpTssq1dIOyEpOqzhCDrs4Dqsr3slYg=?=\r\n\
Date: Sun, 6 Dec 2026 11:47:00 +0900\r\n\
Message-ID: <m2@hanbit.example>\r\n\
References: <m1@hanbit.example> <m1b@hanbit.example>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: text/plain; charset=UTF-8\r\n\
\r\n\
\xec\xb2\xa8\xeb\xb6\x80\xed\x95\x9c   \xeb\xb3\x80\xea\xb2\xbd\xec\x95\x88\r\n\xed\x99\x95\xec\x9d\xb8 \xeb\xb6\x80\xed\x83\x81\xeb\x93\x9c\xeb\xa6\xbd\xeb\x8b\x88\xeb\x8b\xa4.\r\n";

    #[test]
    fn decodes_korean_headers() {
        let h = parse_header(KOREAN_UTF8);
        assert_eq!(h.subject, "[회신 요청] 설계 변경안");
        assert_eq!(h.from, Some(Address { name: Some("박서연".into()), email: "park@hanbit.example".into() }));
        assert_eq!(h.to.len(), 2);
        assert_eq!(h.to[1].name.as_deref(), Some("이도윤"));
        assert_eq!(h.cc[0].email, "team@hanbit.example");
        assert_eq!(h.message_id_header.as_deref(), Some("m2@hanbit.example"));
        assert_eq!(h.thread_key, "m1@hanbit.example");
        // 2026-12-06 11:47:00 +09:00 == 02:47:00 UTC
        assert_eq!(h.date, Some(1_796_525_220));
        assert!(!h.maybe_attachments);
    }

    #[test]
    fn decodes_euc_kr_subject() {
        // "안녕" 을 EUC-KR로 적은 제목 (오래된 국내 메일 서버가 흔히 쓴다)
        let raw = b"From: a@example\r\nSubject: =?EUC-KR?B?vsiz5w==?=\r\n\r\nbody\r\n";
        assert_eq!(parse_header(raw).subject, "안녕");
    }

    #[test]
    fn plain_text_mail_has_snippet_and_no_html() {
        let body = parse_body(KOREAN_UTF8);
        assert_eq!(body.snippet, "첨부한 변경안 확인 부탁드립니다.");
        assert!(body.html.is_none());
        assert!(body.attachments.is_empty());
    }

    #[test]
    fn multipart_mail_keeps_html_and_lists_attachments() {
        let raw = b"From: bill@saesol.example\r\n\
Subject: bill\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"outer\"\r\n\
\r\n\
--outer\r\n\
Content-Type: multipart/alternative; boundary=\"alt\"\r\n\
\r\n\
--alt\r\n\
Content-Type: text/plain; charset=UTF-8\r\n\
\r\n\
plain part\r\n\
--alt\r\n\
Content-Type: text/html; charset=UTF-8\r\n\
\r\n\
<p>html <b>part</b></p>\r\n\
--alt--\r\n\
--outer\r\n\
Content-Type: application/pdf; name=\"bill.pdf\"\r\n\
Content-Disposition: attachment; filename=\"bill.pdf\"\r\n\
Content-Transfer-Encoding: base64\r\n\
\r\n\
JVBERi0xLjQK\r\n\
--outer--\r\n";
        assert!(parse_header(raw).maybe_attachments);
        let body = parse_body(raw);
        assert_eq!(body.snippet, "plain part");
        assert!(body.html.as_deref().unwrap().contains("<b>part</b>"));
        assert_eq!(body.attachments.len(), 1);
        assert_eq!(body.attachments[0].name, "bill.pdf");
        assert_eq!(body.attachments[0].mime, "application/pdf");
        assert_eq!(body.attachments[0].size, 9);
        let (meta, data) = extract_attachment(raw, 0).unwrap();
        assert_eq!((meta.name.as_str(), data.as_slice()), ("bill.pdf", b"%PDF-1.4\n".as_slice()));
        assert!(extract_attachment(raw, 1).is_none());
    }

    #[test]
    fn subject_is_the_thread_key_when_there_are_no_ids() {
        let h = parse_header(b"Subject: RE: Fwd:  Estimate\r\n\r\n");
        assert_eq!(h.thread_key, "estimate");
    }

    #[test]
    fn reads_authentication_and_list_signals() {
        let raw = b"Authentication-Results: mx.naver.example;\r\n\tspf=pass smtp.mailfrom=shop.example;\r\n\tdkim=fail header.d=shop.example;\r\n dmarc=fail (p=reject)\r\n\
Authentication-Results: forged.example; spf=pass; dkim=pass; dmarc=pass\r\n\
List-Unsubscribe: <mailto:out@shop.example>\r\n\
Precedence: Bulk\r\n\
Subject: hi\r\n\r\nList-Id: body text is not a header\r\n";
        let s = parse_header(raw).signals;
        assert_eq!((s.spf, s.dkim, s.dmarc), (Some(true), Some(false), Some(false)), "맨 위 결과만 믿는다");
        assert!(s.list && s.bulk);

        let plain = signals_of(b"Received-SPF: softfail (x)\r\nSubject: hi\r\n\r\n");
        assert_eq!(plain, Signals { spf: Some(false), ..Default::default() });
        // "xspf=pass" 같은 다른 낱말 안의 글자는 세지 않고, 판정이 없으면 모름으로 둔다.
        let none = signals_of(b"Authentication-Results: mx; xspf=pass; dkim=none; dmarc=temperror\r\n\r\n");
        assert_eq!(none, Signals::default());
    }

    #[test]
    fn garbage_does_not_panic() {
        assert_eq!(parse_header(b"\xff\xfe\x00"), ParsedHeader { thread_key: String::new(), ..Default::default() });
        let _ = parse_body(b"");
    }
}
