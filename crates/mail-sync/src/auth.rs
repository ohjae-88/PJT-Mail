//! 로그인 방식: 비밀번호(앱 비밀번호 포함) 또는 OAuth2 접근 토큰(XOAUTH2).
//!
//! 엔진은 계정의 비밀 값을 글자열 하나로 받는다. 접근 토큰이면 앞에 [`BEARER_PREFIX`]가 붙어 온다
//! (사람이 넣는 비밀번호에는 나올 수 없는 제어 글자로 시작한다).

/// 이 글자로 시작하는 비밀 값은 비밀번호가 아니라 OAuth2 접근 토큰이다.
pub const BEARER_PREFIX: &str = "\u{1}xoauth2:";

#[derive(Debug, PartialEq, Eq)]
pub enum Auth<'a> {
    Password(&'a str),
    Bearer(&'a str),
}

pub fn parse(secret: &str) -> Auth<'_> {
    match secret.strip_prefix(BEARER_PREFIX) {
        Some(token) => Auth::Bearer(token),
        None => Auth::Password(secret),
    }
}

/// 접근 토큰을 엔진에 넘길 모양으로 만든다.
pub fn bearer(token: &str) -> String {
    format!("{BEARER_PREFIX}{token}")
}

/// XOAUTH2 첫 응답 (base64로 싸기 전).
pub fn xoauth2(user: &str, token: &str) -> String {
    format!("user={user}\u{1}auth=Bearer {token}\u{1}\u{1}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tagged_secret_is_a_token_and_anything_else_a_password() {
        assert_eq!(parse(&bearer("ya29.abc")), Auth::Bearer("ya29.abc"));
        assert_eq!(parse("xoauth2:hunter2"), Auth::Password("xoauth2:hunter2"));
        assert_eq!(parse(""), Auth::Password(""));
        assert_eq!(xoauth2("a@gmail.com", "T"), "user=a@gmail.com\u{1}auth=Bearer T\u{1}\u{1}");
    }
}
