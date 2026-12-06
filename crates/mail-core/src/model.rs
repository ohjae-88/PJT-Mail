//! 도메인 모델.

use serde::{Deserialize, Serialize};

pub type AccountId = i64;
pub type FolderId = i64;
pub type MessageId = i64;

/// 접속 암호화 방식.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Security {
    /// 접속 즉시 TLS (IMAP 993, SMTP 465)
    Tls,
    /// 평문 접속 후 STARTTLS 승격 (IMAP 143, SMTP 587)
    StartTls,
}

impl Security {
    pub fn as_str(self) -> &'static str {
        match self {
            Security::Tls => "tls",
            Security::StartTls => "starttls",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tls" => Some(Security::Tls),
            "starttls" => Some(Security::StartTls),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerEndpoint {
    pub host: String,
    pub port: u16,
    pub security: Security,
}

/// 새로 더할 계정. 비밀번호는 여기 두지 않고 `CredentialStore`에만 저장한다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewAccount {
    /// 사용자가 지은 계정 이름 (예: "회사", "네이버 현장"). 겹치면 안 된다.
    pub label: String,
    pub email: String,
    pub display_name: String,
    /// 로그인 ID. 대부분 이메일과 같지만 회사 서버는 다를 수 있다.
    pub username: String,
    pub imap: ServerEndpoint,
    pub smtp: ServerEndpoint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: AccountId,
    pub label: String,
    pub email: String,
    pub display_name: String,
    pub username: String,
    pub imap: ServerEndpoint,
    pub smtp: ServerEndpoint,
    /// true면 이 계정의 메일은 외부 AI API로 보내지 않는다 (로컬 규칙만 적용).
    pub ai_external_disabled: bool,
}

/// 폴더의 역할. 서버마다 이름이 달라(SPECIAL-USE, "보낸메일함" 등) 역할로 정규화한다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FolderRole {
    Inbox,
    Sent,
    Drafts,
    Trash,
    Spam,
    Archive,
    /// AI가 스팸 의심 메일을 옮겨 두는 격리함
    Quarantine,
    Other,
}

impl FolderRole {
    pub fn as_str(self) -> &'static str {
        match self {
            FolderRole::Inbox => "inbox",
            FolderRole::Sent => "sent",
            FolderRole::Drafts => "drafts",
            FolderRole::Trash => "trash",
            FolderRole::Spam => "spam",
            FolderRole::Archive => "archive",
            FolderRole::Quarantine => "quarantine",
            FolderRole::Other => "other",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "inbox" => FolderRole::Inbox,
            "sent" => FolderRole::Sent,
            "drafts" => FolderRole::Drafts,
            "trash" => FolderRole::Trash,
            "spam" => FolderRole::Spam,
            "archive" => FolderRole::Archive,
            "quarantine" => FolderRole::Quarantine,
            _ => FolderRole::Other,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    pub id: FolderId,
    pub account_id: AccountId,
    /// 화면에 보이는 이름 (UTF-8)
    pub path: String,
    /// 서버에 보내는 이름 (modified UTF-7 그대로)
    pub raw_path: String,
    pub role: FolderRole,
    /// 바뀌면 캐시한 UID가 모두 무효가 된다.
    pub uid_validity: Option<u32>,
    /// 다음 증분 동기화의 시작점
    pub uid_next: Option<u32>,
    /// 왼쪽 메뉴에 늘 보이는 폴더인가 (아니면 "폴더 더 보기" 안에 접힌다)
    pub pinned: bool,
}

/// 새 폴더의 이름으로 쓸 수 있게 다듬는다. 쓸 수 없는 이름이면 `None`.
/// (40자 안쪽, 폴더 구분 글자·따옴표·와일드카드 없음, 받은편지함 이름 아님)
pub fn clean_folder_name(name: &str) -> Option<String> {
    let name = name.trim();
    let bad = |c: char| c.is_control() || matches!(c, '/' | '\\' | '"' | '%' | '*');
    let ok = !name.is_empty() && name.chars().count() <= 40 && !name.chars().any(bad) && !name.eq_ignore_ascii_case("INBOX");
    ok.then(|| name.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub name: Option<String>,
    pub email: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Flags {
    pub seen: bool,
    pub flagged: bool,
    pub answered: bool,
    pub draft: bool,
    pub deleted: bool,
}

/// 헤더만 받아 저장할 때 쓰는 값.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewMessage {
    pub account_id: AccountId,
    pub folder_id: FolderId,
    pub uid: u32,
    /// RFC 5322 Message-ID 헤더
    pub message_id_header: Option<String>,
    pub thread_key: String,
    pub from: Option<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    /// 받은 시각 (UTC, unix epoch 초)
    pub date: i64,
    pub size: u32,
    pub flags: Flags,
    pub has_attachments: bool,
    /// 헤더에서 뽑은 분류용 신호
    pub signals: Signals,
}

/// 첨부 파일 정보 (내용은 저장하지 않는다).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentMeta {
    pub name: String,
    pub mime: String,
    pub size: u64,
}

/// 본문을 받아 저장할 때 쓰는 값.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MessageBody {
    pub text: Option<String>,
    pub html: Option<String>,
    pub snippet: String,
    pub attachments: Vec<AttachmentMeta>,
}

/// 목록 표시에 필요한 메일 요약 (본문 제외).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageSummary {
    pub id: MessageId,
    pub account_id: AccountId,
    pub folder_id: FolderId,
    pub uid: u32,
    pub from: Option<Address>,
    /// 받는 사람 (보낸메일함 목록에서 보여 준다)
    pub to: Vec<Address>,
    pub subject: String,
    pub snippet: String,
    pub date: i64,
    pub flags: Flags,
    pub has_attachments: bool,
    /// 분류 결과 (아직 분류하지 않았으면 없다)
    pub classification: Option<Classification>,
    /// 이 메일이 든 폴더 (여러 폴더를 한꺼번에 볼 때 보여 준다)
    pub folder_path: String,
    pub folder_role: FolderRole,
    /// "나중에 다시 보기"로 정한 시각. 지났으면 목록 맨 위로 다시 올라온 메일이다.
    pub snooze_until: Option<i64>,
}

/// 읽기 화면에 필요한 메일 전체.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageFull {
    pub summary: MessageSummary,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub size: u32,
    pub body_fetched: bool,
    pub body_text: Option<String>,
    pub body_html: Option<String>,
    pub attachments: Vec<AttachmentMeta>,
}

/// 주소록의 한 사람.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Contact {
    /// 새로 더할 때는 0
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub email: String,
    #[serde(default)]
    pub company: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub memo: String,
    /// 메일을 보내면서 자동으로 들어온 주소
    #[serde(default)]
    pub auto: bool,
}

/// 저장한 서명. 내용은 화면이 정한 모양의 JSON 글이다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Signature {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub data_json: String,
}

/// 비밀번호 보관함의 항목 (값은 들어 있지 않다).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VaultKey {
    pub id: i64,
    pub label: String,
    pub note: String,
}

/// 목록 조회 조건.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ListQuery {
    /// None이면 모든 계정(통합 받은편지함)
    pub account_id: Option<AccountId>,
    pub unread_only: bool,
    /// 이 시각(초)보다 오래된 것만 — 더 불러오기용
    pub before: Option<i64>,
    pub limit: u32,
    /// 보낸 사람·제목·본문에서 찾을 말
    pub search: Option<String>,
    /// 이 폴더만. 없으면 `role`의 폴더들.
    pub folder_id: Option<FolderId>,
    /// 이 역할의 폴더들(계정을 가로질러). 없으면 받은편지함.
    pub role: Option<FolderRole>,
    /// 이 분류의 메일만
    pub category: Option<Category>,
    /// 폴더를 가리지 않고 모든 폴더에서 (전체 검색, 주고받은 메일 보기)
    pub all_folders: bool,
    /// 이 주소가 보낸 메일만
    pub sender: Option<String>,
    /// 이 주소와 주고받은 메일만 (보낸 사람이거나 받는 사람·참조)
    pub party: Option<String>,
    /// 지금 시각(unix 초). 다시 볼 때가 안 된 메일을 숨기는 데 쓴다. 0이면 숨기지 않는다.
    pub now: i64,
    /// "나중에 다시 보기"로 미뤄 둔 메일만
    pub snoozed: bool,
    /// 이 시각 이후에 받은 메일만
    pub date_from: Option<i64>,
    /// 이 시각 전에 받은 메일만
    pub date_to: Option<i64>,
    /// 첨부가 있는 메일만
    pub has_attachments: bool,
}

/// 자주 쓰는 글.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    #[serde(default)]
    pub id: i64,
    pub name: String,
    pub html: String,
}

/// 보낼 편지함의 한 줄 (내용은 들어 있지 않다).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutboxItem {
    pub id: i64,
    pub account_id: AccountId,
    pub send_at: i64,
    /// waiting / sending / failed / held
    pub state: String,
    pub error: String,
    pub subject: String,
    pub recipients: String,
}

/// 임시 보관함 목록의 한 줄 (내용은 들어 있지 않다).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftInfo {
    pub id: i64,
    pub account_id: Option<AccountId>,
    pub subject: String,
    pub recipients: String,
    pub updated: i64,
}

/// 서버에 아직 반영하지 못한 작업.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PendingAction {
    /// 플래그("\\Seen" 등)를 켜거나 끈다
    Flag { name: String, on: bool },
    /// 다른 폴더(서버 이름)로 옮긴다
    Move { dest_raw: String },
    /// 완전히 지운다
    Delete,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingOp {
    pub id: i64,
    pub folder_id: FolderId,
    pub uid: u32,
    pub action: PendingAction,
}

// ───────── AI 분류 ─────────

/// 메일의 분류.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Category {
    Important,
    Normal,
    Newsletter,
    /// 자동으로 보내는 알림(로그인 알림, 배송 안내 등)
    Notice,
    /// 청구·결제·세금계산서
    Bill,
    Spam,
}

impl Category {
    pub const ALL: [Category; 6] =
        [Category::Important, Category::Normal, Category::Newsletter, Category::Notice, Category::Bill, Category::Spam];

    pub fn as_str(self) -> &'static str {
        match self {
            Category::Important => "important",
            Category::Normal => "normal",
            Category::Newsletter => "newsletter",
            Category::Notice => "notice",
            Category::Bill => "bill",
            Category::Spam => "spam",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Category::ALL.into_iter().find(|c| c.as_str() == s)
    }
}

/// 분류를 누가 정했는가.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ClassSource {
    /// 이 PC의 규칙
    Rule,
    /// 외부 AI(Claude)
    Ai,
    /// 사용자가 직접 고침
    User,
}

impl ClassSource {
    pub fn as_str(self) -> &'static str {
        match self {
            ClassSource::Rule => "rule",
            ClassSource::Ai => "ai",
            ClassSource::User => "user",
        }
    }

    pub fn parse(s: &str) -> Self {
        match s {
            "ai" => ClassSource::Ai,
            "user" => ClassSource::User,
            _ => ClassSource::Rule,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Classification {
    pub category: Category,
    /// 0~100
    pub importance: u8,
    /// 스팸일 가능성 0~100
    pub spam_score: u8,
    pub needs_reply: bool,
    /// 한 줄 요약 (AI가 분류했을 때만)
    pub summary: String,
    /// 이렇게 판단한 까닭
    pub reason: String,
    pub source: ClassSource,
}

/// 메일 헤더에서 뽑은 신호. 값이 없으면(`None`) 서버가 알려 주지 않은 것이다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Signals {
    /// 발신 서버 확인(SPF) 통과 여부
    pub spf: Option<bool>,
    /// 전자 서명(DKIM) 통과 여부
    pub dkim: Option<bool>,
    /// 발신 도메인 정책(DMARC) 통과 여부
    pub dmarc: Option<bool>,
    /// 수신거부 헤더(List-Unsubscribe)나 메일링 리스트 표시가 있다
    pub list: bool,
    /// 대량 발송 표시(Precedence: bulk 등)나 자동 발송 표시가 있다
    pub bulk: bool,
}

/// 분류에 쓰는 메일 한 통의 내용.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MailFacts {
    pub id: MessageId,
    pub account_id: AccountId,
    /// 폴더를 옮겨도 변하지 않는 이 메일의 이름
    pub msg_key: String,
    pub thread_key: String,
    pub from: Option<Address>,
    pub subject: String,
    /// 본문 글(없으면 목록에 보이는 한 줄)
    pub body: String,
    pub date: i64,
    pub seen: bool,
    pub has_attachments: bool,
    pub signals: Signals,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RuleKind {
    Allow,
    Block,
    Category,
}

impl RuleKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RuleKind::Allow => "allow",
            RuleKind::Block => "block",
            RuleKind::Category => "category",
        }
    }
}

/// 보낸 곳 규칙.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRule {
    pub id: i64,
    /// 주소(a@b.c) 또는 도메인(@b.c)
    pub pattern: String,
    pub kind: RuleKind,
    pub category: Option<Category>,
}

impl AgentRule {
    /// 이 규칙이 그 주소에 해당하는가.
    pub fn matches(&self, email: &str) -> bool {
        let email = email.trim().to_lowercase();
        let pattern = self.pattern.trim().to_lowercase();
        if pattern.starts_with('@') {
            email.ends_with(&pattern) || email.rsplit('@').next().is_some_and(|d| d.ends_with(&format!(".{}", &pattern[1..])))
        } else {
            email == pattern
        }
    }
}

/// 조치 기록의 한 줄.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentAction {
    pub id: i64,
    pub account_id: AccountId,
    pub msg_key: String,
    /// quarantine / restore / relabel / organize
    pub kind: String,
    /// agent / user
    pub actor: String,
    pub sender: String,
    pub subject: String,
    pub detail: String,
    pub created: i64,
    pub undone: bool,
    /// 옮기기 전 폴더의 서버 이름 (폴더 정리 기록만)
    pub origin: String,
}

/// 외부 AI 사용량 (한 달).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiUsage {
    pub requests: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
}

/// 채팅 AI(MCP)가 올린 요청 한 건. 사용자가 앱에서 승인해야만 실행된다.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpRequest {
    pub id: i64,
    /// trash / move / mark / send
    pub kind: String,
    pub account_id: AccountId,
    pub summary: String,
    pub reason: String,
    /// 요청 내용 (JSON 글자열)
    pub payload: String,
    /// pending / done / rejected / failed
    pub state: String,
    pub note: String,
    pub created: i64,
    pub decided: Option<i64>,
}
