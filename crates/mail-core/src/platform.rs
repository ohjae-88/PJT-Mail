//! OS마다 구현이 달라지는 기능의 인터페이스.
//!
//! 코어는 이 trait만 알고, 실제 구현(macOS Keychain, Windows 자격 증명 관리자,
//! Android Keystore 등)은 앱 크레이트가 주입한다.

use std::fmt;
use std::path::PathBuf;

use crate::model::AccountId;

#[derive(Debug)]
pub struct PlatformError(pub String);

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PlatformError {}

/// 비밀 값의 종류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SecretKind {
    /// 계정의 메일 비밀번호 (앱 비밀번호 포함)
    MailPassword(AccountId),
    /// 외부 AI 서비스의 API 키. 글자는 서비스 이름("claude", "openai" 등)
    AiApiKey(&'static str),
    /// 잠긴 문서를 여는 열쇠 값 (사업자등록번호 등). 숫자는 보관함 항목의 번호
    VaultKey(i64),
    /// 원격 알림을 보낼 곳의 비밀 값. "slack"은 웹훅 주소, "telegram"은 봇 토큰
    RemoteNotify(&'static str),
    /// Google 로그인(OAuth)에 쓰는 클라이언트 보안 비밀
    OAuthClientSecret,
}

/// 비밀번호·API 키 보관소. DB나 설정 파일에는 절대 비밀 값을 쓰지 않는다.
pub trait CredentialStore: Send + Sync {
    fn get(&self, kind: SecretKind) -> Result<Option<String>, PlatformError>;
    fn set(&self, kind: SecretKind, secret: &str) -> Result<(), PlatformError>;
    fn delete(&self, kind: SecretKind) -> Result<(), PlatformError>;
}

pub struct Notification<'a> {
    pub title: &'a str,
    pub body: &'a str,
}

/// 사용자 알림 (macOS 알림 센터, Windows 토스트, 모바일 푸시 등).
pub trait Notifier: Send + Sync {
    fn notify(&self, notification: Notification<'_>) -> Result<(), PlatformError>;
}

/// 앱 데이터 위치 (DB, 본문·첨부 캐시).
pub trait DataPaths: Send + Sync {
    fn data_dir(&self) -> PathBuf;
    fn cache_dir(&self) -> PathBuf;
}
