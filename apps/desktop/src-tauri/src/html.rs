//! 받은 메일의 HTML을 화면에 보여도 안전하게 만든다.
//!
//! 메일 본문은 믿을 수 없는 내용이다. 세 겹으로 막는다:
//! 1. `ammonia`로 스크립트·폼·이벤트 속성 등을 걷어 낸다.
//! 2. 문서에 CSP를 넣어, 허락하기 전에는 바깥 그림(추적 픽셀 포함)을 불러오지 못하게 한다.
//! 3. 화면 쪽은 이 문서를 스크립트가 꺼진 샌드박스 iframe에 넣는다.

use std::collections::HashSet;

use ammonia::Builder;

pub struct SafeHtml {
    /// iframe의 srcdoc에 그대로 넣는 완성된 문서
    pub document: String,
    /// 바깥 서버에서 불러오는 그림이 들어 있는가
    pub has_remote_images: bool,
}

pub fn sanitize(html: &str, allow_remote_images: bool) -> SafeHtml {
    let mut builder = Builder::default();
    builder
        .add_generic_attributes(["style", "align", "valign", "bgcolor", "width", "height", "dir"])
        .add_tags(["font", "center"])
        .add_tag_attributes("font", ["color", "face", "size"])
        .add_tag_attributes("table", ["border", "cellpadding", "cellspacing"])
        .add_tag_attributes("td", ["colspan", "rowspan"])
        .add_tag_attributes("th", ["colspan", "rowspan"])
        // cid: 는 메일 안에 든 그림(M2에서 표시), data: 는 문서에 박힌 그림.
        .url_schemes(HashSet::from(["http", "https", "mailto", "cid", "data"]))
        .link_rel(Some("noopener noreferrer"));
    let body = builder.clean(html).to_string();

    let lower = body.to_ascii_lowercase();
    let has_remote_images = ["src=\"http", "url(http", "url(\"http", "url('http", "url(&quot;http", "background=\"http"]
        .iter()
        .any(|needle| lower.contains(needle));

    let img_src = if allow_remote_images { "data: cid: https: http:" } else { "data: cid:" };
    // <base target="_blank">: 링크를 눌러도 iframe 안에서 다른 사이트가 열리지 않는다
    // (샌드박스가 새 창도 막으므로 M1에서는 링크가 눌리지 않는다).
    // 메일은 어두운 화면에서도 흰 종이 위에 보여 준다(보낸 쪽 색이 어두운 바탕을 가정하지 않으므로).
    let document = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; img-src {img_src}; style-src 'unsafe-inline'; form-action 'none'\">\
<base target=\"_blank\">\
<style>html{{background:#fff}}body{{margin:16px;font:14px/1.6 -apple-system,'Pretendard','Apple SD Gothic Neo','Malgun Gothic',sans-serif;color:#1c1c1c;word-break:break-word}}img{{max-width:100%;height:auto}}table{{max-width:100%}}a{{color:#1a56a8}}</style>\
</head><body>{body}</body></html>"
    );
    SafeHtml { document, has_remote_images }
}

/// 글을 HTML 안에 그대로 보이게 바꾼다.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removes_scripts_and_event_handlers() {
        let safe = sanitize(
            "<p onclick=\"steal()\">hi</p><script>alert(1)</script><form action=\"https://evil\"><input></form>\
<a href=\"javascript:alert(1)\">x</a><iframe src=\"https://evil\"></iframe>",
            false,
        );
        let body = safe.document.split("<body>").nth(1).unwrap();
        for bad in ["script", "onclick", "javascript:", "<form", "<input", "<iframe"] {
            assert!(!body.contains(bad), "{bad} 가 남아 있다: {body}");
        }
        assert!(body.contains("<p>hi</p>"));
    }

    #[test]
    fn remote_images_are_blocked_until_allowed() {
        let html = "<p style=\"color:red\">a</p><img src=\"https://track.example/p.gif\">";
        let blocked = sanitize(html, false);
        assert!(blocked.has_remote_images);
        assert!(blocked.document.contains("img-src data: cid:;"));
        assert!(blocked.document.contains("style=\"color:red\""));
        let allowed = sanitize(html, true);
        assert!(allowed.document.contains("img-src data: cid: https: http:;"));
    }

    #[test]
    fn mail_without_remote_content_is_not_flagged() {
        assert!(!sanitize("<p>본문 <a href=\"https://example.com\">링크</a></p>", false).has_remote_images);
    }
}
