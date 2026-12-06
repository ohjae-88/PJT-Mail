//! 주요 메일 서비스의 서버 설정 프리셋.
//!
//! 이메일 도메인으로 프리셋을 찾고, 없으면 사용자가 서버 정보를 직접 입력한다.

use mail_core::model::{Security, ServerEndpoint};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub name: &'static str,
    pub imap: ServerEndpoint,
    pub smtp: ServerEndpoint,
    /// 계정 추가 화면에 보여 줄 사전 준비 안내
    pub setup_hint: &'static str,
    /// 메일 주소가 아닌 별도 아이디로 로그인하는 서비스인가 (네이버: 아이디 또는 로그인 전용 아이디)
    pub needs_login_id: bool,
}

fn endpoint(host: &str, port: u16, security: Security) -> ServerEndpoint {
    ServerEndpoint { host: host.to_string(), port, security }
}

/// 이메일 주소의 도메인으로 프리셋을 찾는다.
pub fn preset_for_email(email: &str) -> Option<Preset> {
    let domain = email.rsplit_once('@')?.1.to_ascii_lowercase();
    let preset = match domain.as_str() {
        "gmail.com" | "googlemail.com" => Preset {
            name: "Gmail",
            imap: endpoint("imap.gmail.com", 993, Security::Tls),
            smtp: endpoint("smtp.gmail.com", 465, Security::Tls),
            setup_hint: "Google 계정에서 2단계 인증을 켠 뒤 앱 비밀번호를 발급해 입력하세요.",
            needs_login_id: false,
        },
        "naver.com" => Preset {
            name: "네이버",
            imap: endpoint("imap.naver.com", 993, Security::Tls),
            // 네이버 IMAP/SMTP 안내 기준: SMTP 587(TLS=STARTTLS). POP 안내의 465(SSL)도 받는다.
            smtp: endpoint("smtp.naver.com", 587, Security::StartTls),
            setup_hint: "네이버 메일 환경설정 > POP3/IMAP 설정에서 IMAP 사용을 켜세요. 아이디 칸에는 로그인 전용 아이디를, 비밀번호 칸에는 애플리케이션 비밀번호를 넣습니다.",
            needs_login_id: true,
        },
        "daum.net" | "hanmail.net" => Preset {
            name: "다음",
            imap: endpoint("imap.daum.net", 993, Security::Tls),
            smtp: endpoint("smtp.daum.net", 465, Security::Tls),
            setup_hint: "다음 메일 환경설정 > IMAP/POP3에서 IMAP 사용을 켜고, 카카오계정에서 앱 비밀번호를 발급하세요.",
            needs_login_id: false,
        },
        "kakao.com" => Preset {
            name: "카카오",
            imap: endpoint("imap.kakao.com", 993, Security::Tls),
            smtp: endpoint("smtp.kakao.com", 465, Security::Tls),
            setup_hint: "카카오메일 환경설정 > IMAP/POP3에서 IMAP 사용을 켜고, 카카오계정에서 앱 비밀번호를 발급하세요.",
            needs_login_id: false,
        },
        _ => return None,
    };
    Some(preset)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_preset_case_insensitively() {
        let p = preset_for_email("Someone@NAVER.com").unwrap();
        assert_eq!(p.name, "네이버");
        assert_eq!(p.imap.port, 993);
        assert_eq!((p.smtp.port, p.smtp.security), (587, Security::StartTls));
        assert!(p.needs_login_id);
    }

    #[test]
    fn hanmail_uses_daum_servers() {
        assert_eq!(preset_for_email("a@hanmail.net").unwrap().imap.host, "imap.daum.net");
    }

    #[test]
    fn unknown_or_invalid_address_has_no_preset() {
        assert!(preset_for_email("me@mycompany.co.kr").is_none());
        assert!(preset_for_email("not-an-email").is_none());
    }
}
