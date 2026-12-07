//! IMAP 연결과 폴더 동기화.
//!
//! 동기화 함수는 스트림 종류에 매이지 않는다(`S: Stream`). 실제로는 TLS 연결을,
//! 테스트에서는 가짜 서버와의 평문 연결을 쓴다.

use std::collections::{HashMap, HashSet};
use std::fmt::Debug;
use std::sync::Arc;
use std::time::Duration;

use async_imap::types::{Fetch, Flag, NameAttribute};
use async_imap::{Client, Session};
use futures::TryStreamExt;
use mail_core::model::{
    Account, AccountId, Flags, Folder, FolderRole, MessageId, NewMessage, PendingAction, Security, ServerEndpoint,
};
use mail_core::store::{Store, StoreError};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::client::TlsStream;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ClientConfig, RootCertStore};
use tokio_rustls::TlsConnector;

use crate::auth::{self, Auth};
use crate::parse;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

const HEADER_QUERY: &str = "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER])";
const FLAGS_QUERY: &str = "(UID FLAGS)";
const BODY_QUERY: &str = "(UID BODY.PEEK[])";

pub trait Stream: AsyncRead + AsyncWrite + Unpin + Debug + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Debug + Send> Stream for T {}

pub type TlsSession = Session<TlsStream<TcpStream>>;

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("메일 서버({0})에 연결할 수 없습니다: {1}")]
    Connect(String, String),
    #[error("메일 서버({0})가 응답하지 않습니다")]
    Timeout(String),
    #[error("보안 연결(TLS)을 맺지 못했습니다: {0}")]
    Tls(String),
    #[error("로그인하지 못했습니다. 아이디와 비밀번호(앱 비밀번호), IMAP 사용 설정을 확인하세요. 서버 응답: {0}")]
    Login(String),
    #[error("Google 로그인이 만료되었거나 거절되었습니다. 계정 화면에서 다시 로그인해 주세요. 서버 응답: {0}")]
    OAuthLogin(String),
    #[error("저장된 비밀번호가 없습니다. 계정을 다시 등록하세요")]
    NoPassword,
    /// 비밀 값을 꺼내지 못했다 (Keychain 오류, 로그인 토큰을 새로 받지 못함)
    #[error("{0}")]
    Secret(String),
    #[error("받은편지함을 찾을 수 없습니다")]
    NoInbox,
    #[error("메일 서버 오류: {0}")]
    Imap(#[from] async_imap::error::Error),
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error("메일을 찾을 수 없습니다. 서버에서 지워졌거나 옮겨졌을 수 있습니다")]
    Gone,
    #[error("이 계정에서 휴지통 폴더를 찾지 못했습니다")]
    NoTrash,
    #[error("이 폴더의 메일은 여기서 완전히 지울 수 없습니다. 먼저 휴지통으로 옮기세요")]
    NotDeletable,
    #[error("옮길 폴더를 찾을 수 없습니다")]
    NoFolder,
    #[error("폴더 이름으로 쓸 수 없습니다. 40자 안쪽으로, / \\ \" % * 없이 지어 주세요")]
    BadFolderName,
    #[error(transparent)]
    Send(#[from] crate::send::SendError),
}

impl SyncError {
    /// 서버에 닿지 못해서 난 오류인가 (연결이 돌아오면 다시 해 볼 만하다).
    pub fn is_offline(&self) -> bool {
        use async_imap::error::Error as Imap;
        matches!(
            self,
            SyncError::Connect(..) | SyncError::Timeout(_) | SyncError::Tls(_) | SyncError::Imap(Imap::Io(_) | Imap::ConnectionLost)
        )
    }

    /// 맺어 둔 연결이 도중에 끊긴 오류인가. 서버가 오래 쉰 연결을 인사 없이 닫을 때 흔히 난다
    /// ("peer closed connection without sending TLS close_notify").
    pub fn is_dropped(&self) -> bool {
        use async_imap::error::Error as Imap;
        matches!(self, SyncError::Imap(Imap::Io(_) | Imap::ConnectionLost))
    }

    /// 서버가 그 요청을 거절한 오류인가 (연결은 멀쩡하다).
    pub fn is_refused(&self) -> bool {
        use async_imap::error::Error as Imap;
        matches!(self, SyncError::Imap(Imap::No(_) | Imap::Bad(_)))
    }

    /// 다시 시도해도 소용없는 오류인가 (비밀번호가 틀림 등).
    pub fn is_auth(&self) -> bool {
        matches!(self, SyncError::Login(_) | SyncError::OAuthLogin(_) | SyncError::NoPassword | SyncError::Secret(_))
    }
}

pub type Result<T> = std::result::Result<T, SyncError>;

/// 서버에 접속해 로그인한다.
pub async fn connect(endpoint: &ServerEndpoint, username: &str, password: &str) -> Result<TlsSession> {
    let host = endpoint.host.clone();
    tokio::time::timeout(CONNECT_TIMEOUT, connect_inner(endpoint, username, password))
        .await
        .map_err(|_| SyncError::Timeout(host))?
}

async fn connect_inner(endpoint: &ServerEndpoint, username: &str, password: &str) -> Result<TlsSession> {
    let host = endpoint.host.as_str();
    let connect_err = |e: std::io::Error| SyncError::Connect(host.to_string(), e.to_string());
    let tcp = TcpStream::connect((host, endpoint.port)).await.map_err(connect_err)?;

    let tcp = match endpoint.security {
        Security::Tls => tcp,
        Security::StartTls => {
            // 평문으로 인사말을 받고 STARTTLS를 보낸 뒤 같은 소켓을 TLS로 올린다.
            let mut plain = Client::new(tcp);
            plain.read_response().await.map_err(connect_err)?;
            plain.run_command_and_check_ok("STARTTLS", None).await?;
            plain.into_inner()
        }
    };

    let server_name = ServerName::try_from(host.to_string()).map_err(|e| SyncError::Tls(e.to_string()))?;
    let tls = tls_connector()?
        .connect(server_name, tcp)
        .await
        .map_err(|e| SyncError::Tls(e.to_string()))?;

    let mut client = Client::new(tls);
    if endpoint.security == Security::Tls {
        // 서버 인사말(* OK ...)을 먼저 읽는다.
        client.read_response().await.map_err(connect_err)?;
    }
    match auth::parse(password) {
        Auth::Password(password) => client.login(username, password).await.map_err(|(e, _)| SyncError::Login(e.to_string())),
        Auth::Bearer(token) => client
            .authenticate("XOAUTH2", XOAuth2(auth::xoauth2(username, token)))
            .await
            .map_err(|(e, _)| SyncError::OAuthLogin(e.to_string())),
    }
}

/// XOAUTH2 응답. 서버가 거절하며 까닭을 보내오면 빈 답으로 마무리한다(그래야 서버가 오류를 돌려준다).
struct XOAuth2(String);

impl async_imap::Authenticator for XOAuth2 {
    type Response = String;

    fn process(&mut self, _challenge: &[u8]) -> Self::Response {
        std::mem::take(&mut self.0)
    }
}

fn tls_connector() -> Result<TlsConnector> {
    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    // 다른 크레이트가 다른 암호 구현을 함께 켜도 흔들리지 않도록 ring을 명시한다.
    // ring은 양자내성 키 교환이 없어 rustls가 사용 중단 표시를 했지만, C 빌드 도구 없이
    // Windows·iOS·Android로 교차 빌드하기 쉬워 당분간 유지한다(aws-lc-rs 전환은 추후 검토).
    #[allow(deprecated)]
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| SyncError::Tls(e.to_string()))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

// ───────── 폴더 ─────────

/// 서버의 폴더 목록을 읽어 저장소와 맞춘다. 고를 수 없는 폴더(\Noselect)는 뺀다.
pub async fn refresh_folders<S: Stream>(
    session: &mut Session<S>,
    store: &Store,
    account_id: AccountId,
) -> Result<Vec<Folder>> {
    let names: Vec<_> = session.list(Some(""), Some("*")).await?.try_collect().await?;
    let mut folders = Vec::new();
    let mut raw_paths = Vec::new();
    for name in &names {
        if name.attributes().iter().any(is_hidden) {
            continue;
        }
        let raw = name.name();
        let shown = utf7_imap::decode_utf7_imap(raw.to_string());
        let role = folder_role(raw, &shown, name.attributes());
        folders.push(store.upsert_folder(account_id, &shown, raw, role)?);
        raw_paths.push(raw.to_string());
    }
    store.retain_folders(account_id, &raw_paths)?;
    Ok(folders)
}

/// 목록에 넣지 않는 폴더: 고를 수 없는 것, 그리고 다른 폴더의 메일을 다시 모아 보여 주기만 하는 것
/// (Gmail의 전체보관함·별표·중요). 넣으면 같은 메일이 두 번씩 받아진다.
fn is_hidden(attribute: &NameAttribute<'_>) -> bool {
    match attribute {
        NameAttribute::NoSelect | NameAttribute::All | NameAttribute::Flagged => true,
        NameAttribute::Extension(name) => name.eq_ignore_ascii_case("\\Important") || name.eq_ignore_ascii_case("\\NonExistent"),
        _ => false,
    }
}

/// AI가 스팸 의심 메일을 옮겨 두는 폴더의 이름. 서버에 이 이름으로 만든다.
pub const QUARANTINE_NAME: &str = "AI-격리";

/// 격리 폴더를 돌려준다. 서버에 없으면 만든다.
pub async fn ensure_quarantine<S: Stream>(session: &mut Session<S>, store: &Store, account_id: AccountId) -> Result<Folder> {
    if let Some(folder) = store.folder_by_role(account_id, FolderRole::Quarantine)? {
        return Ok(folder);
    }
    create_folder(session, store, account_id, QUARANTINE_NAME, FolderRole::Quarantine).await
}

/// 그 이름의 폴더를 돌려준다. 없으면 서버에 만든다 (폴더 정리에서 새 폴더를 받아들였을 때).
pub async fn ensure_folder<S: Stream>(session: &mut Session<S>, store: &Store, account_id: AccountId, name: &str) -> Result<Folder> {
    let name = mail_core::model::clean_folder_name(name).ok_or(SyncError::BadFolderName)?;
    if let Some(folder) = store.list_folders(account_id)?.into_iter().find(|f| f.path == name) {
        return Ok(folder);
    }
    let role = if name == QUARANTINE_NAME { FolderRole::Quarantine } else { FolderRole::Other };
    create_folder(session, store, account_id, &name, role).await
}

async fn create_folder<S: Stream>(
    session: &mut Session<S>,
    store: &Store,
    account_id: AccountId,
    name: &str,
    role: FolderRole,
) -> Result<Folder> {
    let raw = utf7_imap::encode_utf7_imap(name.to_string());
    match session.create(&raw).await {
        Ok(()) => {}
        // 이미 있는 폴더라 거절당한 것일 수 있다(다른 PC에서 먼저 만든 경우). 아래에서 그대로 쓴다.
        Err(async_imap::error::Error::No(_)) => {}
        Err(e) => return Err(e.into()),
    }
    let _ = session.subscribe(&raw).await;
    Ok(store.upsert_folder(account_id, name, &raw, role)?)
}

fn folder_role(raw: &str, shown: &str, attributes: &[NameAttribute<'_>]) -> FolderRole {
    if raw.eq_ignore_ascii_case("INBOX") {
        return FolderRole::Inbox;
    }
    if shown == QUARANTINE_NAME {
        return FolderRole::Quarantine;
    }
    // 서버가 알려 주는 역할(SPECIAL-USE)을 먼저 믿는다.
    for attribute in attributes {
        match attribute {
            NameAttribute::Sent => return FolderRole::Sent,
            NameAttribute::Drafts => return FolderRole::Drafts,
            NameAttribute::Trash => return FolderRole::Trash,
            NameAttribute::Junk => return FolderRole::Spam,
            NameAttribute::Archive => return FolderRole::Archive,
            _ => {}
        }
    }
    // 알려 주지 않는 서버(네이버·다음 등)는 이름으로 짐작한다. "임시보관함"이 "보관"보다 먼저다.
    let name = shown.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| name.contains(w));
    if has(&["draft", "임시"]) {
        FolderRole::Drafts
    } else if has(&["sent", "보낸"]) {
        FolderRole::Sent
    } else if has(&["trash", "deleted", "휴지통", "지운"]) {
        FolderRole::Trash
    } else if has(&["junk", "spam", "스팸"]) {
        FolderRole::Spam
    } else if has(&["archive", "보관"]) {
        FolderRole::Archive
    } else {
        FolderRole::Other
    }
}

// ───────── 메일 동기화 ─────────

#[derive(Debug, Clone, Copy)]
pub struct SyncOptions {
    /// 처음 동기화할 때 받아 올 최근 메일 수
    pub initial_window: u32,
    /// 동기화할 때마다 본문을 미리 받아 둘 메일 수 (목록의 본문 한 줄용)
    pub body_prefetch: u32,
    /// 이보다 큰 메일은 본문을 미리 받지 않는다 (열 때 받는다)
    pub prefetch_max_size: u32,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self { initial_window: 300, body_prefetch: 30, prefetch_max_size: 512 * 1024 }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncOutcome {
    /// 새로 들어온 메일
    pub new_messages: Vec<MessageId>,
    /// 서버에서 사라져 지운 메일 수
    pub removed: usize,
    /// 읽음·별표 등이 바뀐 메일 수
    pub flags_changed: usize,
    /// 본문을 미리 받아 둔 메일 수
    pub bodies_fetched: usize,
}

impl SyncOutcome {
    pub fn is_empty(&self) -> bool {
        *self == SyncOutcome::default()
    }
}

/// 폴더 하나를 서버와 맞춘다: 새 메일 받기 → 플래그·삭제 반영 → 최근 메일 본문 미리 받기.
pub async fn sync_folder<S: Stream>(
    session: &mut Session<S>,
    store: &Store,
    account: &Account,
    folder: &Folder,
    opts: SyncOptions,
) -> Result<SyncOutcome> {
    let mailbox = session.select(&folder.raw_path).await?;
    let mut outcome = SyncOutcome::default();

    // UIDVALIDITY가 바뀌면 예전 UID는 뜻이 없다. 캐시를 버리고 처음부터 받는다.
    if let (Some(old), Some(new)) = (folder.uid_validity, mailbox.uid_validity) {
        if old != new {
            outcome.removed += store.uid_flags(folder.id)?.len();
            store.clear_folder_messages(folder.id)?;
        }
    }

    if mailbox.exists == 0 {
        outcome.removed += store.uid_flags(folder.id)?.len();
        store.clear_folder_messages(folder.id)?;
        store.set_folder_uid_state(folder.id, mailbox.uid_validity, mailbox.uid_next)?;
        return Ok(outcome);
    }

    // 1) 새 메일의 헤더.
    let known_max = store.max_uid(folder.id)?;
    let fetched: Vec<Fetch> = match known_max {
        None => {
            let first = mailbox.exists.saturating_sub(opts.initial_window) + 1;
            session.fetch(format!("{first}:*"), HEADER_QUERY).await?.try_collect().await?
        }
        Some(max) => session.uid_fetch(format!("{}:*", max + 1), HEADER_QUERY).await?.try_collect().await?,
    };
    for fetch in &fetched {
        let Some(uid) = fetch.uid else { continue };
        // "n:*"는 n보다 큰 UID가 없어도 마지막 메일을 돌려준다. 이미 가진 것은 건너뛴다.
        if known_max.is_some_and(|max| uid <= max) {
            continue;
        }
        let header = fetch.header().map(parse::parse_header).unwrap_or_default();
        let date = header.date.or_else(|| fetch.internal_date().map(|d| d.timestamp())).unwrap_or(0);
        let inserted = store.insert_message(&NewMessage {
            account_id: account.id,
            folder_id: folder.id,
            uid,
            message_id_header: header.message_id_header,
            thread_key: header.thread_key,
            from: header.from,
            to: header.to,
            cc: header.cc,
            subject: header.subject,
            date,
            size: fetch.size.unwrap_or(0),
            flags: flags_of(fetch),
            has_attachments: header.maybe_attachments,
            signals: header.signals,
        })?;
        outcome.new_messages.extend(inserted);
    }

    // 2) 이미 가진 메일의 플래그 변화와 삭제. (다른 기기에서 읽거나 지운 것)
    if let Some(min) = store.min_uid(folder.id)? {
        let remote: Vec<Fetch> = session.uid_fetch(format!("{min}:*"), FLAGS_QUERY).await?.try_collect().await?;
        let remote: HashMap<u32, Flags> =
            remote.iter().filter_map(|f| Some((f.uid?, flags_of(f)))).collect();
        let mut gone = Vec::new();
        for (uid, local) in store.uid_flags(folder.id)? {
            match remote.get(&uid) {
                None => gone.push(uid),
                Some(flags) if *flags != local => {
                    store.update_flags(folder.id, uid, *flags)?;
                    outcome.flags_changed += 1;
                }
                Some(_) => {}
            }
        }
        // 방금 새로 넣은 메일이 "플래그만 바뀜"으로 세어지지는 않는다(같은 값으로 넣었으므로).
        outcome.removed += gone.len();
        store.delete_uids(folder.id, &gone)?;
    }

    store.set_folder_uid_state(folder.id, mailbox.uid_validity, mailbox.uid_next)?;

    // 3) 최근 메일 본문 미리 받기.
    let missing = store.messages_missing_body(folder.id, opts.body_prefetch, opts.prefetch_max_size)?;
    outcome.bodies_fetched = fetch_bodies(session, store, &missing).await?;

    Ok(outcome)
}

/// 고른 폴더에서 본문을 받아 저장한다. 돌려주는 값은 저장한 메일 수.
/// 부르기 전에 그 폴더가 SELECT 되어 있어야 한다.
pub async fn fetch_bodies<S: Stream>(
    session: &mut Session<S>,
    store: &Store,
    targets: &[(MessageId, u32)],
) -> Result<usize> {
    if targets.is_empty() {
        return Ok(0);
    }
    let by_uid: HashMap<u32, MessageId> = targets.iter().map(|(id, uid)| (*uid, *id)).collect();
    let set = targets.iter().map(|(_, uid)| uid.to_string()).collect::<Vec<_>>().join(",");
    let fetched: Vec<Fetch> = session.uid_fetch(set, BODY_QUERY).await?.try_collect().await?;
    let mut done = HashSet::new();
    for fetch in &fetched {
        let (Some(uid), Some(raw)) = (fetch.uid, fetch.body()) else { continue };
        if let Some(id) = by_uid.get(&uid) {
            store.set_body(*id, &parse::parse_body(raw))?;
            done.insert(uid);
        }
    }
    Ok(done.len())
}

/// 고른 폴더에서 메일을 읽음으로 표시한다.
pub async fn mark_seen<S: Stream>(session: &mut Session<S>, uid: u32) -> Result<()> {
    let _: Vec<Fetch> = session.uid_store(uid.to_string(), "+FLAGS (\\Seen)").await?.try_collect().await?;
    Ok(())
}

/// 고른 폴더에서 메일 한 통의 원문 전체를 받는다(첨부를 꺼낼 때).
pub async fn fetch_raw<S: Stream>(session: &mut Session<S>, uid: u32) -> Result<Option<Vec<u8>>> {
    let fetched: Vec<Fetch> = session.uid_fetch(uid.to_string(), BODY_QUERY).await?.try_collect().await?;
    Ok(fetched.iter().find(|f| f.uid == Some(uid)).and_then(|f| f.body()).map(<[u8]>::to_vec))
}

/// UID 여러 개를 서버에 보내는 모양("3,7,12")으로 적는다.
pub fn uid_set(uids: &[u32]) -> String {
    uids.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}

/// 고른 폴더에서 플래그를 켜거나 끈다. `flag`는 "\\Seen", "\\Flagged", "\\Answered" 등.
pub async fn store_flag<S: Stream>(session: &mut Session<S>, uid: u32, flag: &str, on: bool) -> Result<()> {
    store_flags(session, &uid.to_string(), flag, on).await
}

/// 고른 폴더의 메일 여러 통(`set`은 "3,7,12" 모양)의 플래그를 한 번에 켜거나 끈다.
pub async fn store_flags<S: Stream>(session: &mut Session<S>, set: &str, flag: &str, on: bool) -> Result<()> {
    let query = format!("{}FLAGS ({flag})", if on { '+' } else { '-' });
    let _: Vec<Fetch> = session.uid_store(set, query).await?.try_collect().await?;
    Ok(())
}

/// 고른 폴더의 메일을 다른 폴더로 옮긴다. 서버가 MOVE를 모르면 복사한 뒤 원본을 지운다.
pub async fn move_to<S: Stream>(session: &mut Session<S>, uid: u32, dest_raw: &str, can_move: bool) -> Result<()> {
    move_set(session, &uid.to_string(), dest_raw, can_move).await
}

/// 고른 폴더의 메일 여러 통을 한 번에 다른 폴더로 옮긴다.
pub async fn move_set<S: Stream>(session: &mut Session<S>, set: &str, dest_raw: &str, can_move: bool) -> Result<()> {
    if can_move {
        session.uid_mv(set, dest_raw).await?;
    } else {
        session.uid_copy(set, dest_raw).await?;
        store_flags(session, set, "\\Deleted", true).await?;
        let _: Vec<u32> = session.expunge().await?.try_collect().await?;
    }
    Ok(())
}

/// 고른 폴더의 메일을 완전히 지운다. 서버가 UID EXPUNGE를 알면 그 메일만 지운다.
pub async fn delete_forever<S: Stream>(session: &mut Session<S>, uid: u32, uid_expunge: bool) -> Result<()> {
    delete_set(session, &uid.to_string(), uid_expunge).await
}

/// 고른 폴더의 메일 여러 통을 한 번에 완전히 지운다.
pub async fn delete_set<S: Stream>(session: &mut Session<S>, set: &str, uid_expunge: bool) -> Result<()> {
    store_flags(session, set, "\\Deleted", true).await?;
    if uid_expunge {
        let _: Vec<u32> = session.uid_expunge(set).await?.try_collect().await?;
    } else {
        let _: Vec<u32> = session.expunge().await?.try_collect().await?;
    }
    Ok(())
}

/// 연결이 끊긴 동안 밀린 작업(읽음·별표·이동·삭제)을 적어 둔 차례대로 서버에 반영한다.
/// 폴더를 맞추기 **전에** 불러야 한다 — 아니면 서버의 옛 상태가 이 PC의 변경을 덮어쓴다.
/// 서버가 거절한 작업(메일이 이미 없어짐 등)은 버린다. 돌려주는 값은 처리한 작업 수.
pub async fn apply_pending<S: Stream>(
    session: &mut Session<S>,
    store: &Store,
    account_id: AccountId,
    can_move: bool,
    uid_expunge: bool,
) -> Result<usize> {
    let ops = store.list_pending(account_id)?;
    for op in &ops {
        if let Some(folder) = store.get_folder(op.folder_id)? {
            let result = async {
                session.select(&folder.raw_path).await?;
                match &op.action {
                    PendingAction::Flag { name, on } => store_flag(session, op.uid, name, *on).await,
                    PendingAction::Move { dest_raw } => move_to(session, op.uid, dest_raw, can_move).await,
                    PendingAction::Delete => delete_forever(session, op.uid, uid_expunge).await,
                }
            }
            .await;
            match result {
                Ok(()) => {}
                Err(e) if e.is_refused() => {}
                Err(e) => return Err(e),
            }
        }
        store.delete_pending(op.id)?;
    }
    Ok(ops.len())
}

fn flags_of(fetch: &Fetch) -> Flags {
    let mut flags = Flags::default();
    for flag in fetch.flags() {
        match flag {
            Flag::Seen => flags.seen = true,
            Flag::Flagged => flags.flagged = true,
            Flag::Answered => flags.answered = true,
            Flag::Draft => flags.draft = true,
            Flag::Deleted => flags.deleted = true,
            _ => {}
        }
    }
    flags
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_from_server_attributes_and_korean_names() {
        assert_eq!(folder_role("inbox", "inbox", &[]), FolderRole::Inbox);
        assert_eq!(folder_role("x", "아무 이름", &[NameAttribute::Sent]), FolderRole::Sent);
        assert_eq!(folder_role("Sent Messages", "Sent Messages", &[]), FolderRole::Sent);
        assert_eq!(folder_role("x", "보낸메일함", &[]), FolderRole::Sent);
        assert_eq!(folder_role("x", "임시보관함", &[]), FolderRole::Drafts);
        assert_eq!(folder_role("x", "보관함", &[]), FolderRole::Archive);
        assert_eq!(folder_role("x", "휴지통", &[]), FolderRole::Trash);
        assert_eq!(folder_role("x", "스팸메일함", &[]), FolderRole::Spam);
        assert_eq!(folder_role("x", "프로젝트", &[]), FolderRole::Other);
        assert_eq!(folder_role("AI-&rKmsLA-", QUARANTINE_NAME, &[]), FolderRole::Quarantine);
        assert_eq!(utf7_imap::decode_utf7_imap(utf7_imap::encode_utf7_imap(QUARANTINE_NAME.to_string())), QUARANTINE_NAME);
    }
}
