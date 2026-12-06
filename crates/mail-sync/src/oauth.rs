//! Google 로그인(OAuth2, 데스크톱 앱 방식).
//!
//! 브라우저에서 사용자가 직접 로그인·동의하고, 결과(코드)는 이 컴퓨터의 임시 주소(127.0.0.1)로 받는다.
//! 코드 가로채기를 막는 PKCE를 쓴다. 받은 토큰을 어디에 둘지는 앱이 정한다(Keychain).

use std::time::Duration;

use base64::Engine as _;
use ring::rand::SecureRandom;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// Gmail의 IMAP·SMTP를 쓰는 데 필요한 권한.
pub const GMAIL_SCOPE: &str = "https://mail.google.com/";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum OAuthError {
    #[error("로그인을 기다리다 시간이 지났습니다. 다시 시도해 주세요")]
    Timeout,
    #[error("Google 로그인 창에서 허용하지 않았습니다")]
    Denied,
    #[error("로그인 응답이 이 앱이 보낸 요청과 맞지 않습니다. 다시 시도해 주세요")]
    StateMismatch,
    #[error("Google에 연결하지 못했습니다: {0}")]
    Network(String),
    #[error("Google이 로그인을 받아 주지 않았습니다({0}). 클라이언트 ID·보안 비밀을 확인하거나 다시 로그인해 주세요")]
    Rejected(String),
    #[error("Google이 다시 로그인 없이 쓰는 토큰을 주지 않았습니다. Google 계정의 \"타사 앱 액세스\"에서 이 앱을 지운 뒤 다시 로그인해 주세요")]
    NoRefreshToken,
    #[error("로그인 결과를 받을 자리를 열지 못했습니다: {0}")]
    Listen(String),
}

/// 로그인 서버 주소. 시험에서는 가짜 서버로 바꾼다.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
}

impl Endpoints {
    pub fn google() -> Self {
        Self { authorize: "https://accounts.google.com/o/oauth2/v2/auth".into(), token: "https://oauth2.googleapis.com/token".into() }
    }
}

pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

fn random_text(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    ring::rand::SystemRandom::new().fill(&mut buf).expect("운영체제의 난수를 읽는다");
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(buf)
}

pub fn challenge_of(verifier: &str) -> String {
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()))
}

pub fn pkce() -> Pkce {
    let verifier = random_text(48);
    Pkce { challenge: challenge_of(&verifier), verifier }
}

pub fn random_state() -> String {
    random_text(24)
}

/// 주소에 넣을 수 있게 바꾼다.
fn enc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn dec(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 3 <= bytes.len() && text.is_char_boundary(i + 1) && text.is_char_boundary(i + 3) => {
                match u8::from_str_radix(&text[i + 1..i + 3], 16) {
                    Ok(b) => out.push(b),
                    Err(_) => out.extend_from_slice(&bytes[i..i + 3]),
                }
                i += 3;
                continue;
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

/// 브라우저로 열 로그인 주소.
pub fn authorize_url(endpoints: &Endpoints, client_id: &str, redirect: &str, challenge: &str, state: &str, login_hint: &str) -> String {
    let query = form(&[
        ("client_id", client_id),
        ("redirect_uri", redirect),
        ("response_type", "code"),
        ("scope", GMAIL_SCOPE),
        ("code_challenge", challenge),
        ("code_challenge_method", "S256"),
        ("state", state),
        // 다시 로그인하지 않고 쓸 토큰(refresh token)을 받는다.
        ("access_type", "offline"),
        ("prompt", "consent"),
        ("login_hint", login_hint),
    ]);
    format!("{}?{query}", endpoints.authorize)
}

#[derive(Debug, PartialEq, Eq)]
pub struct Tokens {
    pub access_token: String,
    /// 접근 토큰이 살아 있는 시간(초)
    pub expires_in: i64,
    pub refresh_token: Option<String>,
}

async fn token_request(endpoints: &Endpoints, body: String) -> Result<Tokens, OAuthError> {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();
    let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().map_err(|e| OAuthError::Network(e.to_string()))?;
    let response = http
        .post(&endpoints.token)
        .header("content-type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .map_err(|e| OAuthError::Network(e.without_url().to_string()))?;
    let ok = response.status().is_success();
    let json: serde_json::Value = response.json().await.map_err(|e| OAuthError::Network(e.without_url().to_string()))?;
    if !ok {
        // 예: invalid_grant(토큰이 취소·만료됨), invalid_client(ID·보안 비밀이 틀림)
        return Err(OAuthError::Rejected(json["error"].as_str().unwrap_or("알 수 없는 오류").to_string()));
    }
    let access_token = json["access_token"].as_str().filter(|t| !t.is_empty()).ok_or_else(|| OAuthError::Rejected("토큰 없음".into()))?.to_string();
    Ok(Tokens {
        access_token,
        expires_in: json["expires_in"].as_i64().unwrap_or(3600),
        refresh_token: json["refresh_token"].as_str().filter(|t| !t.is_empty()).map(str::to_string),
    })
}

/// 브라우저에서 받은 코드를 토큰으로 바꾼다.
pub async fn exchange(endpoints: &Endpoints, client_id: &str, client_secret: &str, code: &str, verifier: &str, redirect: &str) -> Result<Tokens, OAuthError> {
    let body = form(&[
        ("grant_type", "authorization_code"),
        ("client_id", client_id),
        ("client_secret", client_secret),
        ("code", code),
        ("code_verifier", verifier),
        ("redirect_uri", redirect),
    ]);
    token_request(endpoints, body).await
}

/// 새 접근 토큰을 받는다(한 시간쯤 쓰면 만료된다).
pub async fn refresh(endpoints: &Endpoints, client_id: &str, client_secret: &str, refresh_token: &str) -> Result<Tokens, OAuthError> {
    let body = form(&[("grant_type", "refresh_token"), ("client_id", client_id), ("client_secret", client_secret), ("refresh_token", refresh_token)]);
    token_request(endpoints, body).await
}

/// 로그인 결과를 받을 이 컴퓨터의 임시 자리.
pub struct Callback {
    listener: TcpListener,
    /// Google에 알려 줄 돌아올 주소 (http://127.0.0.1:포트)
    pub redirect: String,
}

const DONE_PAGE: &str = "<!doctype html><meta charset=\"utf-8\"><title>PJT Email</title><body style=\"font:16px/1.6 -apple-system,sans-serif;margin:48px\"><h2>로그인이 끝났습니다</h2><p>이 창을 닫고 PJT Email로 돌아가세요.</p></body>";
const FAIL_PAGE: &str = "<!doctype html><meta charset=\"utf-8\"><title>PJT Email</title><body style=\"font:16px/1.6 -apple-system,sans-serif;margin:48px\"><h2>로그인하지 못했습니다</h2><p>PJT Email로 돌아가 다시 시도해 주세요.</p></body>";

impl Callback {
    /// 바깥에서는 닿지 않는 주소(127.0.0.1)의 빈 포트를 연다.
    pub async fn listen() -> Result<Self, OAuthError> {
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| OAuthError::Listen(e.to_string()))?;
        let port = listener.local_addr().map_err(|e| OAuthError::Listen(e.to_string()))?.port();
        Ok(Self { listener, redirect: format!("http://127.0.0.1:{port}") })
    }

    /// 브라우저가 돌아올 때까지 기다려 코드를 돌려준다. `state`가 다르면 받아들이지 않는다.
    pub async fn wait(self, state: &str, timeout: Duration) -> Result<String, OAuthError> {
        tokio::time::timeout(timeout, self.accept(state)).await.map_err(|_| OAuthError::Timeout)?
    }

    async fn accept(self, state: &str) -> Result<String, OAuthError> {
        loop {
            let Ok((mut socket, _)) = self.listener.accept().await else { continue };
            let mut buf = vec![0u8; 8192];
            let mut len = 0;
            while len < buf.len() {
                match socket.read(&mut buf[len..]).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        len += n;
                        if buf[..len].windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                }
            }
            let head = String::from_utf8_lossy(&buf[..len]);
            let target = head.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("");
            let result = read_callback(target, state);
            // 주소 창의 다른 요청(예: /favicon.ico)은 넘기고 계속 기다린다.
            let Some(result) = result else {
                let _ = socket.write_all(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n").await;
                continue;
            };
            let page = if result.is_ok() { DONE_PAGE } else { FAIL_PAGE };
            let reply = format!("HTTP/1.1 200 OK\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}", page.len());
            let _ = socket.write_all(reply.as_bytes()).await;
            let _ = socket.shutdown().await;
            return result;
        }
    }
}

/// 돌아온 주소(`/?code=…&state=…`)를 읽는다. 로그인 응답이 아니면 `None`.
fn read_callback(target: &str, state: &str) -> Option<Result<String, OAuthError>> {
    let (path, query) = target.split_once('?')?;
    if path != "/" {
        return None;
    }
    let get = |name: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| dec(v));
    if let Some(error) = get("error") {
        return Some(Err(if error == "access_denied" { OAuthError::Denied } else { OAuthError::Rejected(error) }));
    }
    let code = get("code")?;
    Some(if get("state").as_deref() == Some(state) { Ok(code) } else { Err(OAuthError::StateMismatch) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_is_the_sha256_of_the_verifier() {
        // RFC 7636 부록 B의 예.
        assert_eq!(challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let (a, b) = (pkce(), pkce());
        assert_ne!(a.verifier, b.verifier);
        assert!(a.verifier.len() >= 43);
    }

    #[test]
    fn the_login_address_asks_for_gmail_access_with_pkce() {
        let url = authorize_url(&Endpoints::google(), "id.apps", "http://127.0.0.1:5000", "CH", "ST", "a+b@gmail.com");
        assert!(url.starts_with("https://accounts.google.com/o/oauth2/v2/auth?client_id=id.apps&redirect_uri=http%3A%2F%2F127.0.0.1%3A5000&response_type=code&scope=https%3A%2F%2Fmail.google.com%2F&"));
        assert!(url.contains("code_challenge=CH&code_challenge_method=S256&state=ST&access_type=offline"));
        assert!(url.ends_with("login_hint=a%2Bb%40gmail.com"));
    }

    #[test]
    fn only_a_reply_with_our_state_is_accepted() {
        assert_eq!(read_callback("/?state=ST&code=4%2Fabc", "ST"), Some(Ok("4/abc".into())));
        assert_eq!(read_callback("/?state=other&code=x", "ST"), Some(Err(OAuthError::StateMismatch)));
        assert_eq!(read_callback("/?code=x", "ST"), Some(Err(OAuthError::StateMismatch)));
        assert_eq!(read_callback("/?error=access_denied&state=ST", "ST"), Some(Err(OAuthError::Denied)));
        assert_eq!(read_callback("/favicon.ico", "ST"), None);
        assert_eq!(read_callback("/other?code=x&state=ST", "ST"), None);
    }

    async fn browser(url: String) -> String {
        let mut socket = tokio::net::TcpStream::connect(url.trim_start_matches("http://")).await.unwrap();
        socket.write_all(b"GET /?state=ST&code=the-code HTTP/1.1\r\nhost: x\r\n\r\n").await.unwrap();
        let mut page = String::new();
        socket.read_to_string(&mut page).await.unwrap();
        page
    }

    #[tokio::test]
    async fn the_code_comes_back_through_the_local_address() {
        let callback = Callback::listen().await.unwrap();
        assert!(callback.redirect.starts_with("http://127.0.0.1:"));
        let page = tokio::spawn(browser(callback.redirect.clone()));
        assert_eq!(callback.wait("ST", Duration::from_secs(5)).await, Ok("the-code".into()));
        assert!(page.await.unwrap().contains("로그인이 끝났습니다"));
    }

    #[tokio::test]
    async fn waiting_gives_up_after_the_time_limit() {
        let callback = Callback::listen().await.unwrap();
        assert_eq!(callback.wait("ST", Duration::from_millis(50)).await, Err(OAuthError::Timeout));
    }

    /// 요청 하나를 받아 정해 둔 답을 주는 가짜 토큰 서버. 받은 요청을 돌려준다.
    async fn token_server(status: u16, reply: &'static str) -> (Endpoints, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/token", listener.local_addr().unwrap());
        let seen = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = socket.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).to_string();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length: usize = head.to_ascii_lowercase().lines().find_map(|l| l.strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap_or(0);
                    if body.len() >= length || n == 0 {
                        break;
                    }
                }
            }
            let response = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
            socket.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&buf).to_string()
        });
        (Endpoints { authorize: String::new(), token: url }, seen)
    }

    #[tokio::test]
    async fn a_code_is_exchanged_for_tokens() {
        let (endpoints, seen) = token_server(200, r#"{"access_token":"AT","expires_in":3599,"refresh_token":"RT"}"#).await;
        let tokens = exchange(&endpoints, "id", "sec ret", "4/code", "verifier", "http://127.0.0.1:1").await.unwrap();
        assert_eq!(tokens, Tokens { access_token: "AT".into(), expires_in: 3599, refresh_token: Some("RT".into()) });
        let request = seen.await.unwrap();
        let body = request.split_once("\r\n\r\n").unwrap().1;
        assert_eq!(body, "grant_type=authorization_code&client_id=id&client_secret=sec%20ret&code=4%2Fcode&code_verifier=verifier&redirect_uri=http%3A%2F%2F127.0.0.1%3A1");
        assert!(request.to_ascii_lowercase().contains("content-type: application/x-www-form-urlencoded"));
    }

    #[tokio::test]
    async fn a_revoked_login_is_reported_as_rejected() {
        let (endpoints, _seen) = token_server(400, r#"{"error":"invalid_grant"}"#).await;
        assert_eq!(refresh(&endpoints, "id", "secret", "RT").await, Err(OAuthError::Rejected("invalid_grant".into())));
    }
}
