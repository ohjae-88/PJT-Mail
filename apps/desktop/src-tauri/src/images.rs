//! 바깥 그림을 항상 보여 줄 발신자 목록.
//!
//! 한 줄은 주소(`a@b.c`)이거나 도메인(`@b.c`)이다. 도메인은 그 아래 주소를 모두 묶는다.
//! 도메인은 꾸며 쓰기 쉬우므로, 발신 확인(SPF·DKIM·DMARC)에 실패한 메일에는 적용하지 않는다.

use mail_core::model::Signals;

/// 목록을 적어 두는 설정 칸.
pub const SETTING: &str = "images.trusted";

/// 사용자가 넣은 글을 목록의 한 줄로 다듬는다. 주소도 도메인도 아니면 `None`.
pub fn normalize(input: &str) -> Option<String> {
    let text = input.trim().to_lowercase();
    // "*@b.c", "***@b.c"처럼 적은 것도 도메인으로 받는다.
    let text = match text.split_once('@') {
        Some((local, domain)) if !local.is_empty() && local.chars().all(|c| c == '*') => format!("@{domain}"),
        _ => text,
    };
    let (local, domain) = text.split_once('@')?;
    let domain_ok = domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && domain.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-');
    let local_ok = !local.chars().any(|c| c.is_whitespace() || c == '@' || c == '*');
    (domain_ok && local_ok).then_some(text)
}

fn in_domain(email: &str, entry: &str) -> bool {
    let Some((_, domain)) = email.rsplit_once('@') else { return false };
    let want = &entry[1..];
    domain == want || domain.ends_with(&format!(".{want}"))
}

/// 발신 확인에 실패한 것이 하나라도 있는가 (서버가 알려 주지 않은 것은 실패가 아니다).
fn failed(signals: &Signals) -> bool {
    [signals.spf, signals.dkim, signals.dmarc].contains(&Some(false))
}

/// 이 발신자의 메일은 바깥 그림을 보여 줘도 되는가.
pub fn trusted(list: &[String], email: &str, signals: &Signals) -> bool {
    let email = email.trim().to_lowercase();
    if email.is_empty() {
        return false;
    }
    list.iter().any(|entry| if entry.starts_with('@') { !failed(signals) && in_domain(&email, entry) } else { *entry == email })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn an_address_or_a_domain_is_accepted() {
        assert_eq!(normalize(" Kim@Court.Example "), Some("kim@court.example".into()));
        assert_eq!(normalize("@scourt.go.kr"), Some("@scourt.go.kr".into()));
        assert_eq!(normalize("***@scourt.go.kr"), Some("@scourt.go.kr".into()));
        assert_eq!(normalize("scourt.go.kr"), None);
        assert_eq!(normalize("@kr"), None);
        assert_eq!(normalize("a b@c.d"), None);
    }

    #[test]
    fn a_domain_covers_its_addresses_and_subdomains_only() {
        let l = list(&["@scourt.go.kr"]);
        let ok = Signals::default();
        assert!(trusted(&l, "a@scourt.go.kr", &ok));
        assert!(trusted(&l, "a@mail.scourt.go.kr", &ok));
        assert!(!trusted(&l, "a@fakescourt.go.kr", &ok));
        assert!(!trusted(&l, "a@scourt.go.kr.evil.example", &ok));
    }

    #[test]
    fn a_domain_is_not_trusted_when_the_sender_check_failed() {
        let l = list(&["@scourt.go.kr", "kim@scourt.go.kr"]);
        let bad = Signals { dkim: Some(false), ..Default::default() };
        assert!(!trusted(&l, "lee@scourt.go.kr", &bad));
        // 주소를 직접 고른 것은 전과 같이 따른다.
        assert!(trusted(&l, "kim@scourt.go.kr", &bad));
    }
}
