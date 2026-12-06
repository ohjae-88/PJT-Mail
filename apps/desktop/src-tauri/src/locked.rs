//! 잠긴 문서(보안메일 HTML)를 전용 창에 보여 주기 위한 작은 로컬 서버.
//!
//! 이런 문서는 자체 스크립트로 암호를 풀기 때문에 스크립트를 켜야 한다. 그래서 앱 화면과는
//! 출처가 다른 주소(`http://127.0.0.1:<포트>/<토큰>/`)로 열어, 앱의 기능(메일·비밀번호 보관함)에
//! 닿지 못하게 한다. 서버는 이 PC 안에서만 접속되고, 토큰을 모르면 문서를 받을 수 없다.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Docs = Arc<Mutex<HashMap<String, Vec<u8>>>>;

pub struct DocServer {
    port: u16,
    docs: Docs,
}

impl DocServer {
    pub fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let docs = Docs::default();
        let shared = docs.clone();
        std::thread::Builder::new().name("locked-docs".into()).spawn(move || {
            for stream in listener.incoming().flatten() {
                let docs = shared.clone();
                std::thread::spawn(move || {
                    let _ = answer(stream, port, &docs);
                });
            }
        })?;
        Ok(Self { port, docs })
    }

    /// 문서를 올리고 그 주소를 돌려준다.
    pub fn publish(&self, html: Vec<u8>) -> String {
        let token = token();
        lock(&self.docs).insert(token.clone(), html);
        format!("http://127.0.0.1:{}/{token}/", self.port)
    }

    /// 창을 닫으면 문서를 내린다.
    pub fn remove(&self, url: &str) {
        if let Some(token) = url.trim_end_matches('/').rsplit('/').next() {
            lock(&self.docs).remove(token);
        }
    }
}

fn lock(docs: &Docs) -> std::sync::MutexGuard<'_, HashMap<String, Vec<u8>>> {
    docs.lock().unwrap_or_else(|e| e.into_inner())
}

/// 짐작할 수 없는 주소 조각 (32자리 16진수).
fn token() -> String {
    let part = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        hasher.finish()
    };
    format!("{:016x}{:016x}", part(), part())
}

fn answer(mut stream: TcpStream, port: u16, docs: &Docs) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    let mut request = Vec::new();
    let mut chunk = [0u8; 1024];
    while !request.windows(4).any(|w| w == b"\r\n\r\n") && request.len() < 16 * 1024 {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        request.extend(&chunk[..n]);
    }
    let request = String::from_utf8_lossy(&request);
    let body = wanted(&request, port).and_then(|token| lock(docs).get(token).cloned());
    let Some(body) = body else {
        return stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    };
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\n\
         Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&body)
}

/// `GET /<토큰>/`이고 Host가 이 서버 자신일 때만 토큰을 돌려준다
/// (다른 누리집이 이름을 속여 이 서버를 읽어 가지 못하게 한다).
fn wanted(request: &str, port: u16) -> Option<&str> {
    let mut lines = request.split("\r\n");
    let mut first = lines.next()?.split(' ');
    if first.next()? != "GET" {
        return None;
    }
    let token = first.next()?.strip_prefix('/')?.strip_suffix('/')?;
    let host_ok = lines.any(|line| {
        line.split_once(':').is_some_and(|(name, value)| {
            name.eq_ignore_ascii_case("host") && value.trim() == format!("127.0.0.1:{port}")
        })
    });
    (host_ok && !token.is_empty() && token.bytes().all(|b| b.is_ascii_hexdigit())).then_some(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(port: u16, path: &str, host: &str) -> String {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stream.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes()).unwrap();
        let mut out = String::new();
        stream.read_to_string(&mut out).unwrap();
        out
    }

    #[test]
    fn serves_only_the_published_document_to_itself() {
        let server = DocServer::start().unwrap();
        let url = server.publish("<p>청구서</p>".as_bytes().to_vec());
        let path = url.strip_prefix(&format!("http://127.0.0.1:{}", server.port)).unwrap().to_string();
        let own = format!("127.0.0.1:{}", server.port);

        let ok = get(server.port, &path, &own);
        assert!(ok.starts_with("HTTP/1.1 200") && ok.ends_with("<p>청구서</p>"), "{ok}");
        assert!(get(server.port, "/0123456789abcdef0123456789abcdef/", &own).starts_with("HTTP/1.1 404"));
        assert!(get(server.port, &path, "evil.example").starts_with("HTTP/1.1 404"), "다른 이름으로는 못 읽는다");
        assert!(get(server.port, "/", &own).starts_with("HTTP/1.1 404"));

        server.remove(&url);
        assert!(get(server.port, &path, &own).starts_with("HTTP/1.1 404"), "창을 닫으면 내려간다");
    }

    #[test]
    fn tokens_differ() {
        assert_ne!(token(), token());
        assert_eq!(token().len(), 32);
    }
}
