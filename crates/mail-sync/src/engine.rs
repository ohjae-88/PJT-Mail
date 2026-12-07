//! 계정별 백그라운드 동기화.
//!
//! 계정마다 작업 하나가 서버에 붙어 있다가(IMAP IDLE) 새 메일이 오면 바로 받는다.
//! 화면(UI)과는 [`SyncObserver`]로만 이야기하므로 화면 없이도 돌 수 있다.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mail_core::model::{
    Account, AccountId, Folder, FolderId, FolderRole, MessageFull, MessageId, PendingAction, ServerEndpoint,
};
use mail_core::platform::{CredentialStore, SecretKind};
use mail_core::store::Store;
use serde::Serialize;
use tokio::runtime::Runtime;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::imap::{self, Result, SyncError, SyncOptions, SyncOutcome, TlsSession};
use crate::send::{self, Outgoing};

/// 사용자가 바꿀 수 있는 표시.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailFlag {
    Seen,
    Flagged,
}

impl MailFlag {
    fn imap_name(self) -> &'static str {
        match self {
            MailFlag::Seen => "\\Seen",
            MailFlag::Flagged => "\\Flagged",
        }
    }
}

/// 서버에 반영하는 동작의 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// 서버에 바로 반영했다
    Now,
    /// 연결이 끊겨 있어 적어 두었다. 다시 연결되면 반영한다
    Later,
}

/// 여러 통에 한꺼번에 하는 동작.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BulkAction {
    Flag(MailFlag, bool),
    /// 같은 계정의 그 폴더로 옮긴다
    Move(FolderId),
    /// 휴지통으로 옮긴다
    Trash,
    /// 격리 폴더로 옮긴다
    Quarantine,
    /// 받은편지함으로 되돌린다
    Restore,
    /// 완전히 지운다 (휴지통·스팸·임시보관함의 메일만, 사용자가 확인한 뒤에만)
    DeleteForever,
}

/// 여러 통에 한 동작의 결과.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkOutcome {
    /// 서버에 바로 반영한 메일 수
    pub done: usize,
    /// 연결이 끊겨 적어 둔 메일 수 (다시 연결되면 반영한다)
    pub later: usize,
    /// 하지 못한 메일 수
    pub failed: usize,
    /// 하지 못한 까닭 (첫 번째 것)
    pub error: Option<String>,
    /// 하지 못한 메일
    pub failed_ids: Vec<MessageId>,
}

impl BulkOutcome {
    /// 다른 묶음의 결과를 더한다.
    pub fn absorb(&mut self, other: BulkOutcome) {
        self.done += other.done;
        self.later += other.later;
        self.failed += other.failed;
        self.failed_ids.extend(other.failed_ids);
        if self.error.is_none() {
            self.error = other.error;
        }
    }
}

/// 메일을 옮길 곳.
#[derive(Clone, Copy)]
enum Dest {
    Folder(FolderId),
    /// 그 계정에서 이 역할을 맡은 폴더
    Role(FolderRole),
    /// 격리 폴더 (없으면 만든다)
    Quarantine,
}

/// 받은편지함이 아닌 폴더는 가볍게 받는다.
const OTHER_FOLDERS: SyncOptions = SyncOptions { initial_window: 100, body_prefetch: 10, prefetch_max_size: 512 * 1024 };

/// IDLE로 기다리는 최대 시간. 지나면 연결이 살아 있는지 겸해서 다시 동기화한다.
const IDLE_TIMEOUT: Duration = Duration::from_secs(9 * 60);
/// IDLE을 지원하지 않는 서버에서 새 메일을 확인하는 간격.
const POLL_INTERVAL: Duration = Duration::from_secs(60);
/// 연결이 끊겼을 때 다시 붙기까지 기다리는 시간(차례로 늘어난다).
const BACKOFF: [u64; 4] = [5, 15, 60, 300];
/// 잘 받던 연결이 끊겼을 때 다시 잇기 전에 쉬는 시간(초).
const RECONNECT_PAUSE: u64 = 3;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum SyncState {
    Connecting,
    Syncing,
    /// 다 받았고 새 메일을 기다리는 중
    Idle,
    Error { message: String },
}

/// 동기화 진행을 화면에 알리는 통로.
pub trait SyncObserver: Send + Sync + 'static {
    fn state_changed(&self, account_id: AccountId, state: &SyncState);
    /// 받은편지함의 메일 목록이 달라졌다(새 메일, 읽음 변화, 삭제).
    fn mail_changed(&self, account_id: AccountId, outcome: &SyncOutcome);
    /// 받은편지함이 아닌 폴더(보낸메일함 등)의 목록이 달라졌다.
    fn other_folders_changed(&self, _account_id: AccountId) {}
}

struct Task {
    handle: JoinHandle<()>,
    wake: Arc<Notify>,
}

struct Shared {
    store: Arc<Store>,
    credentials: Arc<dyn CredentialStore>,
    observer: Arc<dyn SyncObserver>,
    options: SyncOptions,
}

pub struct Engine {
    runtime: Runtime,
    shared: Arc<Shared>,
    tasks: Mutex<HashMap<AccountId, Task>>,
    states: Arc<Mutex<HashMap<AccountId, SyncState>>>,
}

impl Engine {
    pub fn new(
        store: Arc<Store>,
        credentials: Arc<dyn CredentialStore>,
        observer: Arc<dyn SyncObserver>,
    ) -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("mail-sync")
            .enable_all()
            .build()?;
        let shared = Arc::new(Shared { store, credentials, observer, options: SyncOptions::default() });
        Ok(Self { runtime, shared, tasks: Mutex::default(), states: Arc::default() })
    }

    /// 계정의 동기화를 시작한다. 이미 돌고 있으면 새로 시작한다.
    pub fn start(&self, account: Account) {
        self.stop(account.id);
        let wake = Arc::new(Notify::new());
        let handle = self.runtime.spawn(run_account(
            self.shared.clone(),
            self.states.clone(),
            account.clone(),
            wake.clone(),
        ));
        lock(&self.tasks).insert(account.id, Task { handle, wake });
    }

    pub fn stop(&self, account_id: AccountId) {
        if let Some(task) = lock(&self.tasks).remove(&account_id) {
            task.handle.abort();
        }
        lock(&self.states).remove(&account_id);
    }

    /// 기다리지 않고 지금 동기화한다. `None`이면 모든 계정.
    pub fn sync_now(&self, account_id: Option<AccountId>) {
        for (id, task) in lock(&self.tasks).iter() {
            if account_id.is_none_or(|wanted| wanted == *id) {
                task.wake.notify_one();
            }
        }
    }

    pub fn state(&self, account_id: AccountId) -> Option<SyncState> {
        lock(&self.states).get(&account_id).cloned()
    }

    /// 계정을 저장하기 전에, 입력한 서버·아이디·비밀번호로 실제 로그인되는지 확인한다.
    pub async fn verify(&self, endpoint: ServerEndpoint, username: String, password: String) -> Result<()> {
        self.on_runtime(async move {
            let mut session = imap::connect(&endpoint, &username, &password).await?;
            session.select("INBOX").await?;
            session.logout().await.ok();
            Ok(())
        })
        .await
    }

    /// 메일을 연다: 본문이 아직 없으면 서버에서 받고, 안 읽은 메일이면 읽음으로 표시한다.
    pub async fn open_message(&self, id: MessageId) -> Result<Option<MessageFull>> {
        let shared = self.shared.clone();
        self.on_runtime(async move {
            let Some(message) = shared.store.get_message(id)? else { return Ok(None) };
            let needs_body = !message.body_fetched;
            let needs_seen = !message.summary.flags.seen;
            if !needs_body && !needs_seen {
                return Ok(Some(message));
            }
            // 읽음 표시는 화면에 바로 보이도록 먼저 로컬에 적는다.
            if needs_seen {
                shared.store.set_seen(id, true)?;
            }
            let summary = &message.summary;
            let server_result = async {
                let account = shared.store.get_account(summary.account_id)?;
                let folder = shared.store.get_folder(summary.folder_id)?;
                let (Some(account), Some(folder)) = (account, folder) else { return Ok(()) };
                let mut session = connect_account(&shared, &account).await?;
                session.select(&folder.raw_path).await?;
                if needs_body {
                    imap::fetch_bodies(&mut session, &shared.store, &[(id, summary.uid)]).await?;
                }
                if needs_seen {
                    imap::mark_seen(&mut session, summary.uid).await?;
                }
                session.logout().await.ok();
                Ok::<(), SyncError>(())
            }
            .await;
            if let Err(e) = &server_result {
                // 읽음 표시를 못 보냈으면 적어 두었다가 다시 연결될 때 보낸다.
                if needs_seen && e.is_offline() {
                    let seen = PendingAction::Flag { name: MailFlag::Seen.imap_name().into(), on: true };
                    shared.store.push_pending(summary.account_id, summary.folder_id, summary.uid, &seen)?;
                }
            }
            match server_result {
                Ok(()) => Ok(shared.store.get_message(id)?),
                // 본문은 이미 있으면 메일은 보여 준다.
                Err(_) if !needs_body => Ok(shared.store.get_message(id)?),
                Err(e) => Err(e),
            }
        })
        .await
    }

    /// 메일 원문 전체를 서버에서 받는다(첨부를 꺼낼 때).
    pub async fn raw_message(&self, id: MessageId) -> Result<Vec<u8>> {
        let shared = self.shared.clone();
        self.on_runtime(async move {
            let (mut session, uid, _) = select_message(&shared, id).await?;
            let raw = imap::fetch_raw(&mut session, uid).await?;
            session.logout().await.ok();
            raw.ok_or(SyncError::Gone)
        })
        .await
    }

    /// 폴더의 메일 원문을 차례로 받아 `sink(차례, 전체 수, 원문)`에 넘긴다(접속 한 번).
    /// `sink`가 false를 돌려주면 멈춘다. 돌려주는 값: (넘긴 수, 서버에서 받지 못한 수).
    pub async fn export_folder(
        &self,
        folder_id: FolderId,
        mut sink: Box<dyn FnMut(u32, u32, Vec<u8>) -> bool + Send>,
    ) -> Result<(u32, u32)> {
        let shared = self.shared.clone();
        self.on_runtime(async move {
            let folder = shared.store.get_folder(folder_id)?.ok_or(SyncError::Gone)?;
            let account = shared.store.get_account(folder.account_id)?.ok_or(SyncError::Gone)?;
            let mut uids: Vec<u32> = shared.store.uid_flags(folder_id)?.into_iter().filter(|(_, f)| !f.deleted).map(|(uid, _)| uid).collect();
            uids.sort_unstable();
            let total = uids.len() as u32;
            let mut session = connect_account(&shared, &account).await?;
            session.select(&folder.raw_path).await?;
            let (mut done, mut missing) = (0u32, 0u32);
            for uid in uids {
                match imap::fetch_raw(&mut session, uid).await? {
                    Some(raw) => {
                        done += 1;
                        if !sink(done, total, raw) {
                            break;
                        }
                    }
                    None => missing += 1,
                }
            }
            session.logout().await.ok();
            Ok((done, missing))
        })
        .await
    }

    /// 읽음·별표를 바꾼다. 화면에 바로 보이도록 먼저 이 PC에 적는다.
    /// 서버에 닿지 못하면 적어 두었다가 나중에 반영하고, 서버가 거절하면 되돌린다.
    pub async fn set_flag(&self, id: MessageId, flag: MailFlag, on: bool) -> Result<Applied> {
        let shared = self.shared.clone();
        let done = self
            .on_runtime(async move {
                let apply = |value: bool| match flag {
                    MailFlag::Seen => shared.store.set_seen(id, value),
                    MailFlag::Flagged => shared.store.set_flagged(id, value),
                };
                let at = locate(&shared, id)?;
                apply(on)?;
                let result = async {
                    let mut session = open_folder(&shared, &at).await?;
                    imap::store_flag(&mut session, at.uid, flag.imap_name(), on).await?;
                    session.logout().await.ok();
                    Ok::<(), SyncError>(())
                }
                .await;
                match result {
                    Ok(()) => Ok((Applied::Now, at.account.id)),
                    Err(e) if e.is_offline() => {
                        at.queue(&shared, PendingAction::Flag { name: flag.imap_name().into(), on })?;
                        Ok((Applied::Later, at.account.id))
                    }
                    Err(e) => {
                        apply(!on)?;
                        Err(e)
                    }
                }
            })
            .await?;
        Ok(self.after(done))
    }

    /// 메일을 그 계정의 휴지통으로 옮긴다. (완전히 지우지 않는다)
    pub async fn trash(&self, id: MessageId) -> Result<Applied> {
        self.move_message(id, None).await
    }

    /// 메일을 같은 계정의 다른 폴더로 옮긴다. `dest`가 없으면 휴지통.
    pub async fn move_message(&self, id: MessageId, dest: Option<FolderId>) -> Result<Applied> {
        self.move_to(id, match dest {
            Some(folder_id) => Dest::Folder(folder_id),
            None => Dest::Role(FolderRole::Trash),
        })
        .await
    }

    /// 스팸 의심 메일을 격리 폴더("AI-격리")로 옮긴다. 폴더가 없으면 서버에 만든다. 지우지 않는다.
    pub async fn quarantine(&self, id: MessageId) -> Result<Applied> {
        self.move_to(id, Dest::Quarantine).await
    }

    /// 격리한 메일을 받은편지함으로 되돌린다.
    pub async fn restore(&self, id: MessageId) -> Result<Applied> {
        self.move_to(id, Dest::Role(FolderRole::Inbox)).await
    }

    async fn move_to(&self, id: MessageId, dest: Dest) -> Result<Applied> {
        let shared = self.shared.clone();
        let done = self
            .on_runtime(async move {
                let at = locate(&shared, id)?;
                let dest = resolve_dest(&shared, &at, dest).await?;
                if dest.id == at.folder.id {
                    return Ok((Applied::Now, at.account.id));
                }
                let result = async {
                    let mut session = open_folder(&shared, &at).await?;
                    let can_move = session.capabilities().await?.has_str("MOVE");
                    imap::move_to(&mut session, at.uid, &dest.raw_path, can_move).await?;
                    session.logout().await.ok();
                    Ok::<(), SyncError>(())
                }
                .await;
                let applied = match result {
                    Ok(()) => Applied::Now,
                    Err(e) if e.is_offline() => {
                        at.queue(&shared, PendingAction::Move { dest_raw: dest.raw_path.clone() })?;
                        Applied::Later
                    }
                    Err(e) => return Err(e),
                };
                shared.store.remove_message(id)?;
                Ok((applied, at.account.id))
            })
            .await?;
        // 옮겨 간 폴더의 목록도 곧 맞춘다.
        self.sync_now(Some(done.1));
        Ok(done.0)
    }

    /// 메일을 완전히 지운다. 휴지통·스팸·임시보관함에 있는 메일만 된다(사용자가 확인한 뒤에만 부른다).
    pub async fn delete_forever(&self, id: MessageId) -> Result<Applied> {
        let shared = self.shared.clone();
        let done = self
            .on_runtime(async move {
                let at = locate(&shared, id)?;
                if !matches!(at.folder.role, FolderRole::Trash | FolderRole::Spam | FolderRole::Drafts) {
                    return Err(SyncError::NotDeletable);
                }
                let result = async {
                    let mut session = open_folder(&shared, &at).await?;
                    let uid_expunge = session.capabilities().await?.has_str("UIDPLUS");
                    imap::delete_forever(&mut session, at.uid, uid_expunge).await?;
                    session.logout().await.ok();
                    Ok::<(), SyncError>(())
                }
                .await;
                let applied = match result {
                    Ok(()) => Applied::Now,
                    Err(e) if e.is_offline() => {
                        at.queue(&shared, PendingAction::Delete)?;
                        Applied::Later
                    }
                    Err(e) => return Err(e),
                };
                shared.store.remove_message(id)?;
                Ok((applied, at.account.id))
            })
            .await?;
        Ok(self.after(done))
    }

    /// 여러 통에 같은 동작을 한다. 폴더마다 서버에 한 번만 접속해 한꺼번에 보낸다.
    /// 일부가 안 되어도 나머지는 계속하고, 무엇이 안 됐는지는 결과에 담는다.
    pub async fn bulk(&self, ids: Vec<MessageId>, action: BulkAction) -> Result<BulkOutcome> {
        let shared = self.shared.clone();
        let (outcome, touched) = self
            .on_runtime(async move {
                let mut outcome = BulkOutcome::default();
                // 같은 폴더의 메일끼리 묶는다.
                let mut groups: Vec<(Located, Vec<(MessageId, u32)>)> = Vec::new();
                for id in ids {
                    match locate(&shared, id) {
                        Ok(at) => match groups.iter_mut().find(|(g, _)| g.folder.id == at.folder.id) {
                            Some((_, items)) => items.push((id, at.uid)),
                            None => {
                                let uid = at.uid;
                                groups.push((at, vec![(id, uid)]));
                            }
                        },
                        Err(_) => {
                            outcome.failed += 1;
                            outcome.failed_ids.push(id);
                        }
                    }
                }
                let mut touched = Vec::new();
                for (at, items) in groups {
                    let count = items.len();
                    match bulk_folder(&shared, &at, &items, action).await {
                        Ok(Applied::Now) => outcome.done += count,
                        Ok(Applied::Later) => outcome.later += count,
                        Err(e) => {
                            outcome.failed += count;
                            outcome.failed_ids.extend(items.iter().map(|(id, _)| *id));
                            outcome.error.get_or_insert(e.to_string());
                        }
                    }
                    if !touched.contains(&at.account.id) {
                        touched.push(at.account.id);
                    }
                }
                Ok((outcome, touched))
            })
            .await?;
        // 옮겨 간 폴더의 목록을 맞추고, 적어 둔 작업이 있으면 곧 보낸다.
        if !matches!(action, BulkAction::Flag(..)) || outcome.later > 0 {
            for account_id in touched {
                self.sync_now(Some(account_id));
            }
        }
        Ok(outcome)
    }

    /// 계정에 그 이름의 폴더를 만든다(이미 있으면 그 폴더를 돌려준다).
    pub async fn create_folder(&self, account_id: AccountId, name: String) -> Result<Folder> {
        let shared = self.shared.clone();
        self.on_runtime(async move {
            let account = shared.store.get_account(account_id)?.ok_or(SyncError::Gone)?;
            let mut session = connect_account(&shared, &account).await?;
            let folder = imap::ensure_folder(&mut session, &shared.store, account_id, &name).await?;
            session.logout().await.ok();
            Ok(folder)
        })
        .await
    }

    /// 적어 둔 작업이 있으면 그 계정의 동기화를 깨워 곧 반영하게 한다.
    fn after(&self, (applied, account_id): (Applied, AccountId)) -> Applied {
        if applied == Applied::Later {
            self.sync_now(Some(account_id));
        }
        applied
    }

    /// 메일을 보낸다. 답장이면 원래 메일에 "답장함" 표시를 한다.
    pub async fn send(&self, account_id: AccountId, mail: Outgoing, reply_to: Option<MessageId>) -> Result<()> {
        let shared = self.shared.clone();
        self.on_runtime(async move {
            let account = shared.store.get_account(account_id)?.ok_or(SyncError::Gone)?;
            let password = password_of(&shared, &account)?;
            let message = send::build(&mail)?;
            let raw = message.formatted();
            send::send(&account.smtp, &account.username, &password, message).await?;

            // 여기부터는 이미 보낸 뒤다. 실패해도 "보내기 실패"로 알리지 않는다(다시 보내면 두 번 간다).
            let after = async {
                let mut session = imap::connect(&account.imap, &account.username, &password).await?;
                // Gmail·네이버는 SMTP로 보낸 메일을 스스로 보낸메일함에 넣는다. 그 밖의 서버는 직접 넣어 준다.
                let host = account.imap.host.to_ascii_lowercase();
                let saves_itself = host.ends_with("gmail.com") || host.ends_with("naver.com");
                if !saves_itself {
                    if let Some(sent) = shared.store.folder_by_role(account.id, FolderRole::Sent)? {
                        session.append(&sent.raw_path, Some("(\\Seen)"), None, &raw).await?;
                    }
                }
                if let Some(original) = reply_to {
                    if let Some(message) = shared.store.get_message(original)? {
                        if let Some(folder) = shared.store.get_folder(message.summary.folder_id)? {
                            session.select(&folder.raw_path).await?;
                            imap::store_flag(&mut session, message.summary.uid, "\\Answered", true).await?;
                            shared.store.set_answered(original)?;
                        }
                    }
                }
                session.logout().await.ok();
                Ok::<(), SyncError>(())
            };
            let _ = after.await;
            Ok(())
        })
        .await?;
        // 보낸메일함 목록에 방금 보낸 메일이 보이도록 곧 맞춘다.
        self.sync_now(Some(account_id));
        Ok(())
    }

    /// 동기화 전용 런타임에서 실행하고 결과를 기다린다.
    async fn on_runtime<T: Send + 'static>(
        &self,
        fut: impl std::future::Future<Output = Result<T>> + Send + 'static,
    ) -> Result<T> {
        match self.runtime.spawn(fut).await {
            Ok(result) => result,
            Err(e) => Err(SyncError::Connect("내부 작업".into(), e.to_string())),
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn password_of(shared: &Shared, account: &Account) -> Result<String> {
    match shared.credentials.get(SecretKind::MailPassword(account.id)) {
        Ok(Some(secret)) => Ok(secret),
        Ok(None) => Err(SyncError::NoPassword),
        Err(e) => Err(SyncError::Secret(e.to_string())),
    }
}

async fn connect_account(shared: &Shared, account: &Account) -> Result<TlsSession> {
    imap::connect(&account.imap, &account.username, &password_of(shared, account)?).await
}

/// 메일이 있는 자리.
struct Located {
    account: Account,
    folder: Folder,
    uid: u32,
}

impl Located {
    fn queue(&self, shared: &Shared, action: PendingAction) -> Result<()> {
        Ok(shared.store.push_pending(self.account.id, self.folder.id, self.uid, &action)?)
    }
}

fn locate(shared: &Shared, id: MessageId) -> Result<Located> {
    let message = shared.store.get_message(id)?.ok_or(SyncError::Gone)?;
    let account = shared.store.get_account(message.summary.account_id)?.ok_or(SyncError::Gone)?;
    let folder = shared.store.get_folder(message.summary.folder_id)?.ok_or(SyncError::Gone)?;
    Ok(Located { account, folder, uid: message.summary.uid })
}

/// 옮길 폴더를 찾는다. 격리 폴더는 없으면 서버에 만든다.
async fn resolve_dest(shared: &Shared, at: &Located, dest: Dest) -> Result<Folder> {
    let dest = match dest {
        Dest::Folder(folder_id) => shared.store.get_folder(folder_id)?.ok_or(SyncError::NoFolder)?,
        Dest::Role(role) => shared.store.folder_by_role(at.account.id, role)?.ok_or(match role {
            FolderRole::Trash => SyncError::NoTrash,
            _ => SyncError::NoFolder,
        })?,
        Dest::Quarantine => match shared.store.folder_by_role(at.account.id, FolderRole::Quarantine)? {
            Some(folder) => folder,
            None => {
                let mut session = connect_account(shared, &at.account).await?;
                let folder = imap::ensure_quarantine(&mut session, &shared.store, at.account.id).await?;
                session.logout().await.ok();
                folder
            }
        },
    };
    if dest.account_id != at.account.id {
        return Err(SyncError::NoFolder);
    }
    Ok(dest)
}

/// 한 폴더에 든 메일 여러 통에 같은 동작을 한다. `at`은 그 폴더(와 그중 한 통)의 자리.
async fn bulk_folder(shared: &Shared, at: &Located, items: &[(MessageId, u32)], action: BulkAction) -> Result<Applied> {
    let set = imap::uid_set(&items.iter().map(|(_, uid)| *uid).collect::<Vec<_>>());
    let queue_all = |pending: PendingAction| -> Result<()> {
        for (_, uid) in items {
            shared.store.push_pending(at.account.id, at.folder.id, *uid, &pending)?;
        }
        Ok(())
    };
    let forget_all = || -> Result<()> {
        for (id, _) in items {
            shared.store.remove_message(*id)?;
        }
        Ok(())
    };
    match action {
        BulkAction::Flag(flag, on) => {
            let apply = |value: bool| -> Result<()> {
                for (id, _) in items {
                    match flag {
                        MailFlag::Seen => shared.store.set_seen(*id, value)?,
                        MailFlag::Flagged => shared.store.set_flagged(*id, value)?,
                    }
                }
                Ok(())
            };
            // 화면에 바로 보이도록 먼저 이 PC에 적는다.
            apply(on)?;
            let result = async {
                let mut session = open_folder(shared, at).await?;
                imap::store_flags(&mut session, &set, flag.imap_name(), on).await?;
                session.logout().await.ok();
                Ok::<(), SyncError>(())
            }
            .await;
            match result {
                Ok(()) => Ok(Applied::Now),
                Err(e) if e.is_offline() => {
                    queue_all(PendingAction::Flag { name: flag.imap_name().into(), on })?;
                    Ok(Applied::Later)
                }
                Err(e) => {
                    apply(!on)?;
                    Err(e)
                }
            }
        }
        BulkAction::DeleteForever => {
            if !matches!(at.folder.role, FolderRole::Trash | FolderRole::Spam | FolderRole::Drafts) {
                return Err(SyncError::NotDeletable);
            }
            let result = async {
                let mut session = open_folder(shared, at).await?;
                let uid_expunge = session.capabilities().await?.has_str("UIDPLUS");
                imap::delete_set(&mut session, &set, uid_expunge).await?;
                session.logout().await.ok();
                Ok::<(), SyncError>(())
            }
            .await;
            let applied = match result {
                Ok(()) => Applied::Now,
                Err(e) if e.is_offline() => {
                    queue_all(PendingAction::Delete)?;
                    Applied::Later
                }
                Err(e) => return Err(e),
            };
            forget_all()?;
            Ok(applied)
        }
        BulkAction::Move(_) | BulkAction::Trash | BulkAction::Quarantine | BulkAction::Restore => {
            let dest = match action {
                BulkAction::Move(folder_id) => Dest::Folder(folder_id),
                BulkAction::Trash => Dest::Role(FolderRole::Trash),
                BulkAction::Quarantine => Dest::Quarantine,
                _ => Dest::Role(FolderRole::Inbox),
            };
            let dest = resolve_dest(shared, at, dest).await?;
            if dest.id == at.folder.id {
                return Ok(Applied::Now);
            }
            let result = async {
                let mut session = open_folder(shared, at).await?;
                let can_move = session.capabilities().await?.has_str("MOVE");
                imap::move_set(&mut session, &set, &dest.raw_path, can_move).await?;
                session.logout().await.ok();
                Ok::<(), SyncError>(())
            }
            .await;
            let applied = match result {
                Ok(()) => Applied::Now,
                Err(e) if e.is_offline() => {
                    queue_all(PendingAction::Move { dest_raw: dest.raw_path.clone() })?;
                    Applied::Later
                }
                Err(e) => return Err(e),
            };
            forget_all()?;
            Ok(applied)
        }
    }
}

/// 메일이 든 폴더를 고른 연결.
async fn open_folder(shared: &Shared, at: &Located) -> Result<TlsSession> {
    let mut session = connect_account(shared, &at.account).await?;
    session.select(&at.folder.raw_path).await?;
    Ok(session)
}

/// 메일이 든 폴더를 고른 연결을 돌려준다: (연결, 메일의 UID, 계정).
async fn select_message(shared: &Shared, id: MessageId) -> Result<(TlsSession, u32, Account)> {
    let message = shared.store.get_message(id)?.ok_or(SyncError::Gone)?;
    let account = shared.store.get_account(message.summary.account_id)?.ok_or(SyncError::Gone)?;
    let folder = shared.store.get_folder(message.summary.folder_id)?.ok_or(SyncError::Gone)?;
    let mut session = connect_account(shared, &account).await?;
    session.select(&folder.raw_path).await?;
    Ok((session, message.summary.uid, account))
}

/// 계정 하나의 동기화 루프. 끊기면 잠시 뒤 다시 붙는다.
async fn run_account(
    shared: Arc<Shared>,
    states: Arc<Mutex<HashMap<AccountId, SyncState>>>,
    account: Account,
    wake: Arc<Notify>,
) {
    let set_state = |state: SyncState| {
        lock(&states).insert(account.id, state.clone());
        shared.observer.state_changed(account.id, &state);
    };
    let mut failures = 0usize;
    loop {
        set_state(SyncState::Connecting);
        let mut synced_once = false;
        let error = match run_session(&shared, &account, &wake, &set_state, &mut synced_once).await {
            Ok(never) => match never {},
            Err(e) => e,
        };
        if synced_once {
            failures = 0;
            // 잘 받던 연결이 끊긴 것은 고장이 아니다(서버가 쉰 연결을 닫는다). 알리지 않고 바로 다시 잇는다.
            // 다시 잇는 데 실패하면 그때는 아래에서 오류로 보여 준다.
            if error.is_dropped() {
                tokio::time::sleep(Duration::from_secs(RECONNECT_PAUSE)).await;
                continue;
            }
        }
        let message = if error.is_dropped() { format!("메일 서버와의 연결이 끊겼습니다. 곧 다시 잇습니다. ({error})") } else { error.to_string() };
        set_state(SyncState::Error { message });
        // 비밀번호 문제는 기다려도 풀리지 않는다. 가장 긴 간격으로만 다시 해 본다.
        let wait = if error.is_auth() { BACKOFF[BACKOFF.len() - 1] } else { BACKOFF[failures.min(BACKOFF.len() - 1)] };
        failures += 1;
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
            _ = wake.notified() => {}
        }
    }
}

/// 연결 하나로 할 수 있는 만큼 동기화한다. 오류가 나야만 끝난다.
async fn run_session(
    shared: &Shared,
    account: &Account,
    wake: &Notify,
    set_state: &impl Fn(SyncState),
    synced_once: &mut bool,
) -> Result<std::convert::Infallible> {
    let mut session = connect_account(shared, account).await?;
    let capabilities = session.capabilities().await?;
    let can_idle = capabilities.has_str("IDLE");
    let can_move = capabilities.has_str("MOVE");
    let uid_expunge = capabilities.has_str("UIDPLUS");
    drop(capabilities);

    loop {
        set_state(SyncState::Syncing);
        // 끊긴 동안 밀린 읽음·이동·삭제를 먼저 보낸다. 그래야 아래 동기화가 그것을 되돌리지 않는다.
        imap::apply_pending(&mut session, &shared.store, account.id, can_move, uid_expunge).await?;
        let folders = imap::refresh_folders(&mut session, &shared.store, account.id).await?;
        let inbox = folders.iter().find(|f| f.role == FolderRole::Inbox).ok_or(SyncError::NoInbox)?;
        let outcome = imap::sync_folder(&mut session, &shared.store, account, inbox, shared.options).await?;
        *synced_once = true;
        if !outcome.is_empty() {
            shared.observer.mail_changed(account.id, &outcome);
        }

        // 나머지 폴더(보낸메일함·휴지통 등). 서버가 어떤 폴더를 거절해도 다른 폴더는 계속 받는다.
        let mut others_changed = false;
        for folder in folders.iter().filter(|f| f.role != FolderRole::Inbox) {
            match imap::sync_folder(&mut session, &shared.store, account, folder, OTHER_FOLDERS).await {
                Ok(outcome) => others_changed |= !outcome.is_empty(),
                Err(e) if e.is_refused() => {}
                Err(e) => return Err(e),
            }
        }
        if others_changed {
            shared.observer.other_folders_changed(account.id);
        }
        // 새 메일을 기다리려면 받은편지함이 골라져 있어야 한다.
        let mailbox = session.select(&inbox.raw_path).await?;
        let seen_next = shared.store.get_folder(inbox.id)?.and_then(|f| f.uid_next);
        if mailbox.uid_next.is_some() && mailbox.uid_next != seen_next {
            continue; // 다른 폴더를 받는 사이 새 메일이 왔다. 기다리지 말고 바로 받는다.
        }
        set_state(SyncState::Idle);

        if can_idle {
            let mut idle = session.idle();
            idle.init().await?;
            {
                let (wait, _interrupt) = idle.wait_with_timeout(IDLE_TIMEOUT);
                tokio::pin!(wait);
                tokio::select! {
                    response = &mut wait => { response?; }
                    _ = wake.notified() => {}
                }
            }
            session = idle.done().await?;
        } else {
            tokio::select! {
                _ = tokio::time::sleep(POLL_INTERVAL) => {}
                _ = wake.notified() => {}
            }
        }
    }
}
