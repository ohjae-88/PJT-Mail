//! PJT Email 데스크톱 앱: 화면(Svelte)과 메일 코어를 잇는다.

mod agent;
mod connect;
mod extras;
mod files;
mod gmail;
mod html;
mod images;
mod hwp;
mod keychain;
mod locked;
mod mcp;
mod organize;
mod remote;
mod slack_chat;
#[cfg(windows)]
mod update;

use std::sync::Arc;

use mail_core::model::{
    Account, AccountId, Address, AgentAction, AgentRule, AttachmentMeta, Category, Contact, DraftInfo, Folder, FolderId,
    FolderRole, ListQuery, MailFacts, MessageFull, MessageId, MessageSummary, NewAccount, RuleKind, ServerEndpoint,
    Signature, VaultKey,
};
use mail_core::platform::{CredentialStore, SecretKind};
use mail_core::store::Store;
use mail_agent::provider::Provider;
use mail_sync::engine::{Applied, BulkAction, BulkOutcome, Engine, MailFlag, SyncObserver, SyncState};
use mail_sync::parse;
use mail_sync::send::{OutAttachment, Outgoing};
use mail_sync::imap::SyncOutcome;
use mail_sync::presets;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

struct AppState {
    store: Arc<Store>,
    credentials: Arc<keychain::Keychain>,
    /// Google 로그인 계정의 접근 토큰을 내주는 보관소 (엔진이 쓴다)
    tokens: Arc<gmail::TokenStore>,
    engine: Engine,
    /// 받은 원문·첨부를 잠시 두는 곳 (지워져도 다시 받으면 된다)
    cache_dir: std::path::PathBuf,
    /// 쓰기 창을 별도 창으로 옮길 때 잠시 맡아 두는 쓰던 내용
    drafts: std::sync::Mutex<std::collections::HashMap<String, String>>,
    /// 잠긴 문서를 전용 창에 보여 주는 로컬 서버 (처음 쓸 때 켠다)
    locked: std::sync::Mutex<Option<Arc<locked::DocServer>>>,
    /// 외부 AI를 쓰지 못한 가장 최근 까닭 (설정 화면에 보여 준다)
    ai_error: std::sync::Mutex<Option<String>>,
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

type CmdResult<T> = Result<T, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// ───────── 화면으로 보내는 알림 ─────────

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct StateEvent<'a> {
    account_id: AccountId,
    #[serde(flatten)]
    state: &'a SyncState,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MailEvent {
    account_id: AccountId,
    new_count: usize,
}

struct UiObserver(AppHandle);

impl SyncObserver for UiObserver {
    fn state_changed(&self, account_id: AccountId, state: &SyncState) {
        let _ = self.0.emit("sync-state", StateEvent { account_id, state });
    }

    fn mail_changed(&self, account_id: AccountId, outcome: &SyncOutcome) {
        let _ = self.0.emit("mail-changed", MailEvent { account_id, new_count: outcome.new_messages.len() });
        // 새 메일의 분류와 알림은 동기화를 붙잡지 않도록 따로 돌린다.
        if !outcome.new_messages.is_empty() {
            tauri::async_runtime::spawn(agent::on_new_mail(self.0.clone(), account_id, outcome.new_messages.clone()));
        }
    }

    fn other_folders_changed(&self, account_id: AccountId) {
        let _ = self.0.emit("mail-changed", MailEvent { account_id, new_count: 0 });
    }
}

// ───────── 계정 ─────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AccountView {
    #[serde(flatten)]
    account: Account,
    unread: u32,
    sync: Option<SyncState>,
    /// Google 로그인으로 이은 계정인가 (앱 비밀번호가 아니라)
    oauth: bool,
}

/// 사용자가 정한 계정 순서(계정 번호 목록)를 적어 두는 설정 칸.
const ACCOUNT_ORDER: &str = "accounts.order";

/// 계정을 사용자가 정한 순서로 놓는다. 순서에 없는 계정(새로 더한 것)은 뒤에 번호순으로 온다.
fn in_order<T>(mut items: Vec<T>, order: &[AccountId], id: impl Fn(&T) -> AccountId) -> Vec<T> {
    let place = |item: &T| order.iter().position(|o| *o == id(item)).unwrap_or(usize::MAX);
    items.sort_by_key(|item| (place(item), id(item)));
    items
}

fn account_order(state: &AppState) -> Vec<AccountId> {
    state.store.setting(ACCOUNT_ORDER).ok().flatten().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
}

/// 왼쪽 메뉴에 보이는 계정 순서를 바꾼다. `ids`는 위에서부터의 계정 번호.
#[tauri::command]
fn set_account_order(state: State<'_, AppState>, ids: Vec<AccountId>) -> CmdResult<()> {
    let known: Vec<AccountId> = state.store.list_accounts().map_err(text)?.iter().map(|a| a.id).collect();
    let mut order: Vec<AccountId> = Vec::new();
    for id in ids {
        if known.contains(&id) && !order.contains(&id) {
            order.push(id);
        }
    }
    state.store.set_setting(ACCOUNT_ORDER, &serde_json::to_string(&order).map_err(text)?).map_err(text)
}

#[tauri::command]
fn list_accounts(state: State<'_, AppState>) -> CmdResult<Vec<AccountView>> {
    let unread = state.store.unread_counts().map_err(text)?;
    let accounts = in_order(state.store.list_accounts().map_err(text)?, &account_order(&state), |a| a.id);
    Ok(accounts
        .into_iter()
        .map(|account| AccountView {
            unread: unread.iter().find(|(id, _)| *id == account.id).map_or(0, |(_, n)| *n),
            sync: state.engine.state(account.id),
            oauth: state.credentials.get(SecretKind::MailPassword(account.id)).ok().flatten().is_some_and(|s| gmail::is_oauth_secret(&s)),
            account,
        })
        .collect())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PresetView {
    name: &'static str,
    imap: ServerEndpoint,
    smtp: ServerEndpoint,
    setup_hint: &'static str,
    needs_login_id: bool,
}

/// 메일 주소로 서버 설정을 찾는다. 모르는 주소면 화면에서 직접 입력받는다.
#[tauri::command]
fn preset_for(email: String) -> Option<PresetView> {
    presets::preset_for_email(email.trim()).map(|p| PresetView {
        name: p.name,
        imap: p.imap,
        smtp: p.smtp,
        setup_hint: p.setup_hint,
        needs_login_id: p.needs_login_id,
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AddAccountInput {
    label: String,
    email: String,
    display_name: String,
    username: String,
    password: String,
    imap: ServerEndpoint,
    smtp: ServerEndpoint,
}

/// 로그인을 실제로 확인한 뒤 계정을 저장하고 동기화를 시작한다.
#[tauri::command]
async fn add_account(state: State<'_, AppState>, input: AddAccountInput) -> CmdResult<Account> {
    let label = input.label.trim().to_string();
    let email = input.email.trim().to_string();
    let username = match input.username.trim() {
        "" => email.clone(),
        other => other.to_string(),
    };
    if label.is_empty() {
        return Err("계정 이름을 입력하세요.".into());
    }
    if !email.contains('@') {
        return Err("메일 주소를 확인하세요.".into());
    }
    if input.password.is_empty() {
        return Err("비밀번호를 입력하세요.".into());
    }
    if input.imap.host.trim().is_empty() {
        return Err("받는 메일 서버(IMAP) 주소를 입력하세요.".into());
    }
    // 서버에 물어보기 전에, 바로 알 수 있는 겹침부터 알려 준다.
    for existing in state.store.list_accounts().map_err(text)? {
        if existing.label.eq_ignore_ascii_case(&label) {
            return Err(format!("\"{label}\" 이름의 계정이 이미 있습니다. 다른 이름을 지어 주세요."));
        }
        if existing.email.eq_ignore_ascii_case(&email) {
            return Err(format!("{email} 계정은 이미 등록되어 있습니다."));
        }
    }

    state.engine.verify(input.imap.clone(), username.clone(), input.password.clone()).await.map_err(text)?;

    let account = state
        .store
        .insert_account(&NewAccount {
            label,
            email,
            display_name: input.display_name.trim().to_string(),
            username,
            imap: input.imap,
            smtp: input.smtp,
        })
        .map_err(text)?;
    // 비밀번호는 Keychain에만 둔다. 저장하지 못하면 계정도 남기지 않는다.
    if let Err(e) = state.credentials.set(SecretKind::MailPassword(account.id), &input.password) {
        let _ = state.store.delete_account(account.id);
        return Err(text(e));
    }
    state.engine.start(account.clone());
    Ok(account)
}

/// 계정과 이 PC에 받아 둔 그 계정의 메일을 지운다. 서버의 메일은 그대로다.
#[tauri::command]
fn remove_account(state: State<'_, AppState>, account_id: AccountId) -> CmdResult<()> {
    state.engine.stop(account_id);
    state.tokens.delete(SecretKind::MailPassword(account_id)).map_err(text)?;
    state.store.delete_account(account_id).map_err(text)
}

// ───────── 메일 ─────────

#[tauri::command]
fn list_messages(state: State<'_, AppState>, mut query: ListQuery) -> CmdResult<Vec<MessageSummary>> {
    // 다시 볼 때가 안 된 메일을 숨기려면 지금 시각이 필요하다.
    query.now = now_secs();
    state.store.list_messages(&query).map_err(text)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MessageView {
    #[serde(flatten)]
    message: MessageFull,
    /// 정화한 HTML 문서 (iframe srcdoc용). 글만 있는 메일이면 없다.
    safe_html: Option<String>,
    /// 막아 둔 바깥 그림이 있다 (보여 주고 있으면 false)
    has_remote_images: bool,
}

fn image_senders(state: &AppState) -> Vec<String> {
    state.store.setting(images::SETTING).ok().flatten().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
}

#[tauri::command]
fn list_image_senders(state: State<'_, AppState>) -> Vec<String> {
    image_senders(&state)
}

/// 이 발신자(주소 `a@b.c` 또는 도메인 `@b.c`)의 메일은 바깥 그림을 항상 보여 준다 (`on`이 false면 다시 막는다).
#[tauri::command]
fn set_image_sender(state: State<'_, AppState>, email: String, on: bool) -> CmdResult<Vec<String>> {
    let mut list = image_senders(&state);
    let entry = match images::normalize(&email) {
        Some(entry) => entry,
        // 예전에 적어 둔 줄은 모양이 달라도 뺄 수 있어야 한다.
        None if !on => email.trim().to_lowercase(),
        None => return Err("주소(a@b.c)나 도메인(@b.c)으로 넣어 주세요.".into()),
    };
    list.retain(|e| *e != entry);
    if on {
        list.push(entry);
        list.sort();
    }
    state.store.set_setting(images::SETTING, &serde_json::to_string(&list).map_err(text)?).map_err(text)?;
    Ok(list)
}

#[tauri::command]
async fn open_message(
    state: State<'_, AppState>,
    id: MessageId,
    allow_remote_images: bool,
) -> CmdResult<Option<MessageView>> {
    let Some(mut message) = state.engine.open_message(id).await.map_err(text)? else {
        return Ok(None);
    };
    extras::seen_again(&state, id);
    // 정화하지 않은 HTML은 화면으로 보내지 않는다.
    let allow = allow_remote_images || {
        let sender = message.summary.from.as_ref().map(|a| a.email.as_str()).unwrap_or_default();
        let list = image_senders(&state);
        // 도메인으로 묶은 것은 발신 확인에 실패한 메일에는 쓰지 않는다.
        !list.is_empty() && {
            let signals = state.store.mail_facts(id).ok().flatten().map(|f| f.signals).unwrap_or_default();
            images::trusted(&list, sender, &signals)
        }
    };
    let safe = message.body_html.take().map(|raw| html::sanitize(&raw, allow));
    Ok(Some(MessageView {
        message,
        has_remote_images: !allow && safe.as_ref().is_some_and(|s| s.has_remote_images),
        safe_html: safe.map(|s| s.document),
    }))
}

#[tauri::command]
fn sync_now(state: State<'_, AppState>, account_id: Option<AccountId>) {
    state.engine.sync_now(account_id);
}

// ───────── 메일 관리 ─────────

// 아래 명령들이 돌려주는 값: 서버에 닿지 못해 "나중에 반영"으로 적어 두었으면 true.

fn later(applied: Applied) -> bool {
    applied == Applied::Later
}

#[tauri::command]
async fn set_seen(state: State<'_, AppState>, id: MessageId, on: bool) -> CmdResult<bool> {
    state.engine.set_flag(id, MailFlag::Seen, on).await.map(later).map_err(text)
}

#[tauri::command]
async fn set_flagged(state: State<'_, AppState>, id: MessageId, on: bool) -> CmdResult<bool> {
    state.engine.set_flag(id, MailFlag::Flagged, on).await.map(later).map_err(text)
}

/// 휴지통으로 옮긴다. 완전히 지우지는 않는다.
#[tauri::command]
async fn trash_message(state: State<'_, AppState>, id: MessageId) -> CmdResult<bool> {
    state.engine.trash(id).await.map(later).map_err(text)
}

/// 같은 계정의 다른 폴더로 옮긴다.
#[tauri::command]
async fn move_message(state: State<'_, AppState>, id: MessageId, folder_id: FolderId) -> CmdResult<bool> {
    state.engine.move_message(id, Some(folder_id)).await.map(later).map_err(text)
}

/// 완전히 지운다(되돌릴 수 없다). 휴지통·스팸·임시보관함의 메일만, 사용자가 확인한 뒤에만 불린다.
#[tauri::command]
async fn delete_forever(state: State<'_, AppState>, id: MessageId) -> CmdResult<bool> {
    state.engine.delete_forever(id).await.map(later).map_err(text)
}

/// 계정의 폴더. 받은편지함·보낸메일함·임시보관함·보관함·그 밖·스팸·휴지통 차례.
#[tauri::command]
fn list_folders(state: State<'_, AppState>, account_id: AccountId) -> CmdResult<Vec<Folder>> {
    let order = |role: FolderRole| match role {
        FolderRole::Inbox => 0,
        FolderRole::Sent => 1,
        FolderRole::Drafts => 2,
        FolderRole::Archive => 3,
        FolderRole::Other | FolderRole::Quarantine => 4,
        FolderRole::Spam => 5,
        FolderRole::Trash => 6,
    };
    let mut folders = state.store.list_folders(account_id).map_err(text)?;
    folders.sort_by(|a, b| order(a.role).cmp(&order(b.role)).then_with(|| a.path.cmp(&b.path)));
    Ok(folders)
}

/// 폴더를 왼쪽 메뉴에 늘 보일지("항상 보이기") 접어 둘지 정한다.
#[tauri::command]
fn set_folder_pinned(state: State<'_, AppState>, folder_id: FolderId, pinned: bool) -> CmdResult<()> {
    state.store.set_folder_pinned(folder_id, pinned).map_err(text)
}

/// 여러 통에 한꺼번에 하는 동작 (화면에서 고른 메일들).
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum BulkInput {
    Seen { on: bool },
    Flagged { on: bool },
    #[serde(rename_all = "camelCase")]
    Move { folder_id: FolderId },
    Trash,
    /// 격리함으로. `block`이면 보낸 곳을 차단 목록에 넣는다
    Quarantine { block: bool },
    /// 받은편지함으로 되돌린다. `allow`면 보낸 곳을 허용 목록에 넣는다
    Restore { allow: bool },
    /// 완전히 지운다 (사용자가 확인한 뒤에만 불린다)
    DeleteForever,
}

/// 고른 메일 여러 통에 같은 동작을 한다. 폴더마다 서버에 한 번만 접속한다.
#[tauri::command]
async fn bulk_action(state: State<'_, AppState>, ids: Vec<MessageId>, action: BulkInput) -> CmdResult<BulkOutcome> {
    let engine_action = match action {
        BulkInput::Seen { on } => BulkAction::Flag(MailFlag::Seen, on),
        BulkInput::Flagged { on } => BulkAction::Flag(MailFlag::Flagged, on),
        BulkInput::Move { folder_id } => BulkAction::Move(folder_id),
        BulkInput::Trash => BulkAction::Trash,
        BulkInput::Quarantine { .. } => BulkAction::Quarantine,
        BulkInput::Restore { .. } => BulkAction::Restore,
        BulkInput::DeleteForever => BulkAction::DeleteForever,
    };
    // 격리·복구는 딱지와 기록도 남긴다. 옮기면 이 PC의 줄이 사라지므로 내용을 먼저 읽어 둔다.
    let marks = matches!(action, BulkInput::Quarantine { .. } | BulkInput::Restore { .. });
    let facts: Vec<MailFacts> = if marks { ids.iter().filter_map(|id| state.store.mail_facts(*id).ok().flatten()).collect() } else { Vec::new() };
    let outcome = state.engine.bulk(ids, engine_action).await.map_err(text)?;
    for mail in facts.iter().filter(|m| !outcome.failed_ids.contains(&m.id)) {
        let sender = sender_of(mail);
        match action {
            BulkInput::Quarantine { block } => {
                agent::relabel(&state, mail, Category::Spam, "직접 스팸으로 표시함")?;
                if block && !sender.is_empty() {
                    state.store.save_rule(&sender, RuleKind::Block, None, now_secs()).map_err(text)?;
                }
                let _ = state.store.log_action(mail.account_id, &mail.msg_key, "quarantine", "user", &sender, &mail.subject, "직접 스팸으로 표시함", now_secs());
            }
            BulkInput::Restore { allow } => {
                agent::relabel(&state, mail, Category::Normal, "스팸이 아니라고 직접 표시함")?;
                if allow && !sender.is_empty() {
                    state.store.save_rule(&sender, RuleKind::Allow, None, now_secs()).map_err(text)?;
                }
                let _ = state.store.mark_quarantine_undone(mail.account_id, &mail.msg_key);
                let _ = state.store.log_action(mail.account_id, &mail.msg_key, "restore", "user", &sender, &mail.subject, "받은편지함으로 되돌림", now_secs());
            }
            _ => {}
        }
    }
    Ok(outcome)
}

/// 폴더의 안 읽은 메일을 모두 읽음으로 표시한다.
#[tauri::command]
async fn mark_folder_read(state: State<'_, AppState>, folder_id: FolderId) -> CmdResult<BulkOutcome> {
    let ids = state.store.unread_in_folder(folder_id).map_err(text)?;
    state.engine.bulk(ids, BulkAction::Flag(MailFlag::Seen, true)).await.map_err(text)
}

// ───────── AI 폴더 정리 ─────────

/// 고른 메일을 어느 폴더에 두면 좋을지 제안 목록을 만든다. 아무것도 옮기지 않는다.
#[tauri::command]
async fn organize_suggest(state: State<'_, AppState>, ids: Vec<MessageId>) -> CmdResult<organize::Plan> {
    organize::suggest(&state, ids).await
}

/// 제안 목록에서 사용자가 고른 줄만 옮긴다.
#[tauri::command]
async fn organize_apply(state: State<'_, AppState>, moves: Vec<organize::Move>) -> CmdResult<BulkOutcome> {
    organize::apply(&state, moves).await
}

/// 아직 서버에 반영하지 못한 작업 수 (상태 표시줄용).
#[tauri::command]
fn pending_count(state: State<'_, AppState>) -> CmdResult<u32> {
    state.store.pending_count().map_err(text)
}

// ───────── AI 분류·격리 ─────────

#[tauri::command]
fn ai_status(state: State<'_, AppState>) -> CmdResult<agent::Status> {
    agent::status(&state)
}

/// 자동 분류를 켜거나 끈다. 켜면 새 메일에 딱지를 붙이고 스팸으로 보이는 메일을 격리한다.
#[tauri::command]
fn ai_set_enabled(state: State<'_, AppState>, on: bool) -> CmdResult<()> {
    agent::set_enabled(&state, on)
}

#[tauri::command]
fn ai_set_cap(state: State<'_, AppState>, usd: f64) -> CmdResult<()> {
    agent::set_cap_usd(&state, usd)
}

/// 쓸 AI 서비스를 고른다. 메일은 고른 서비스 한 곳으로만 간다.
#[tauri::command]
fn ai_set_provider(state: State<'_, AppState>, provider: Provider) -> CmdResult<()> {
    agent::set_active(&state, provider)
}

/// 서비스의 API 키를 Keychain에 넣는다. 화면으로 다시 돌려주지 않는다.
#[tauri::command]
fn ai_set_key(state: State<'_, AppState>, provider: Provider, key: String) -> CmdResult<()> {
    let key = key.trim();
    if provider.is_cli() {
        return Err("이 서비스는 API 키를 쓰지 않습니다.".into());
    }
    if key.len() < 20 || key.contains(char::is_whitespace) {
        return Err("API 키를 확인하세요.".into());
    }
    state.credentials.set(SecretKind::AiApiKey(provider.as_str()), key).map_err(text)?;
    if provider == agent::active(&state) {
        agent::set_error(&state, None);
    }
    Ok(())
}

#[tauri::command]
fn ai_clear_key(state: State<'_, AppState>, provider: Provider) -> CmdResult<()> {
    state.credentials.delete(SecretKind::AiApiKey(provider.as_str())).map_err(text)
}

/// 서비스의 모델 이름·주소·값을 정한다. 빈 칸은 기본값으로 되돌린다.
#[tauri::command]
fn ai_save_provider(
    state: State<'_, AppState>,
    provider: Provider,
    model: String,
    base_url: String,
    price_in: Option<f64>,
    price_out: Option<f64>,
) -> CmdResult<()> {
    agent::save_provider(&state, provider, &model, &base_url, price_in, price_out)
}

/// "연결 시험": 키와 모델이 맞는지 짧게 물어 본다(메일은 보내지 않는다).
#[tauri::command]
async fn ai_test(state: State<'_, AppState>, provider: Provider) -> CmdResult<String> {
    agent::check(&state, provider).await
}

/// 이 서비스에서 고를 수 있는 모델 이름 (서비스에 물어 온다. 메일은 보내지 않는다).
#[tauri::command]
async fn ai_models(state: State<'_, AppState>, provider: Provider) -> CmdResult<Vec<String>> {
    agent::models(&state, provider).await
}

/// 이 계정의 메일을 외부 AI(고른 서비스)로 보내도 되는지 정한다. 기본은 보내지 않는다.
#[tauri::command]
fn ai_set_account(state: State<'_, AppState>, account_id: AccountId, allowed: bool) -> CmdResult<()> {
    state.store.set_ai_external(account_id, allowed).map_err(text)
}

#[tauri::command]
fn ai_rules(state: State<'_, AppState>) -> CmdResult<Vec<AgentRule>> {
    state.store.list_rules().map_err(text)
}

/// 허용·차단 목록에 보낸 곳을 더한다. 주소(a@b.c) 또는 도메인(@b.c).
#[tauri::command]
fn ai_add_rule(state: State<'_, AppState>, pattern: String, kind: RuleKind) -> CmdResult<()> {
    let pattern = pattern.trim();
    let domain = pattern.strip_prefix('@').unwrap_or(pattern);
    if kind == RuleKind::Category || !pattern.contains('@') || !domain.contains('.') || pattern.contains(char::is_whitespace) {
        return Err("메일 주소(a@b.c)나 도메인(@b.c)을 넣어 주세요.".into());
    }
    state.store.save_rule(pattern, kind, None, now_secs()).map_err(text)
}

/// "중요하게 볼 것"의 사람을 더한다. 주소(a@b.c) 또는 도메인(@b.c). 같은 보낸 곳의 허용·차단은 이것으로 바뀐다.
#[tauri::command]
fn ai_add_important(state: State<'_, AppState>, pattern: String) -> CmdResult<()> {
    let pattern = images::normalize(&pattern).ok_or("메일 주소(a@b.c)나 도메인(@b.c)을 넣어 주세요.")?;
    state.store.save_rule(&pattern, RuleKind::Category, Some(mail_core::model::Category::Important), now_secs()).map_err(text)
}

#[tauri::command]
fn ai_important_words(state: State<'_, AppState>) -> Vec<String> {
    agent::important_words(&state)
}

#[tauri::command]
fn ai_set_important_words(state: State<'_, AppState>, words: Vec<String>) -> CmdResult<Vec<String>> {
    agent::set_important_words(&state, words)
}

#[tauri::command]
fn ai_guidance(state: State<'_, AppState>) -> String {
    agent::guidance(&state)
}

/// 사용자가 AI에게 전하는 분류 기준을 저장한다.
#[tauri::command]
fn ai_set_guidance(state: State<'_, AppState>, text: String) -> CmdResult<String> {
    agent::set_guidance(&state, &text)
}

/// 중요한 사람·낱말을 이미 받아 둔 메일에 적용한다 (외부로 보내지 않는다). 새로 "중요"가 된 메일 수를 돌려준다.
#[tauri::command]
fn ai_apply_important(app: AppHandle, state: State<'_, AppState>) -> CmdResult<usize> {
    let changed = agent::apply_important(&state)?;
    if changed > 0 {
        let _ = app.emit("mail-changed", MailEvent { account_id: 0, new_count: 0 });
    }
    Ok(changed)
}

#[tauri::command]
fn ai_delete_rule(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.store.delete_rule(id).map_err(text)
}

/// 조치 기록 (최근 것부터).
#[tauri::command]
fn ai_actions(state: State<'_, AppState>) -> CmdResult<Vec<AgentAction>> {
    state.store.list_actions(200).map_err(text)
}

/// 받은편지함의 아직 분류하지 않은 메일에 딱지를 붙인다(격리하지 않는다). 사용자가 단추를 눌렀을 때만.
#[tauri::command]
async fn ai_classify_inbox(state: State<'_, AppState>) -> CmdResult<agent::BackfillResult> {
    agent::classify_inbox(&state).await
}

fn facts_of(state: &AppState, id: MessageId) -> CmdResult<MailFacts> {
    state.store.mail_facts(id).map_err(text)?.ok_or_else(|| "메일을 찾을 수 없습니다.".to_string())
}

fn sender_of(mail: &MailFacts) -> String {
    mail.from.as_ref().map(|a| a.email.trim().to_lowercase()).unwrap_or_default()
}

/// 분류를 직접 고친다. `remember`면 같은 보낸 곳의 다음 메일도 이 분류로 둔다.
#[tauri::command]
fn set_category(state: State<'_, AppState>, id: MessageId, category: Category, remember: bool) -> CmdResult<()> {
    let mail = facts_of(&state, id)?;
    agent::relabel(&state, &mail, category, "직접 고친 분류")?;
    let sender = sender_of(&mail);
    if remember && !sender.is_empty() {
        state.store.save_rule(&sender, RuleKind::Category, Some(category), now_secs()).map_err(text)?;
    }
    let _ = state.store.log_action(mail.account_id, &mail.msg_key, "relabel", "user", &sender, &mail.subject, category.as_str(), now_secs());
    Ok(())
}

/// "스팸으로": 격리함으로 옮긴다. `block`이면 이 보낸 곳을 차단 목록에 넣어 앞으로도 격리한다.
#[tauri::command]
async fn quarantine_message(state: State<'_, AppState>, id: MessageId, block: bool) -> CmdResult<bool> {
    let mail = facts_of(&state, id)?;
    let sender = sender_of(&mail);
    let applied = state.engine.quarantine(id).await.map_err(text)?;
    agent::relabel(&state, &mail, Category::Spam, "직접 스팸으로 표시함")?;
    if block && !sender.is_empty() {
        state.store.save_rule(&sender, RuleKind::Block, None, now_secs()).map_err(text)?;
    }
    let _ = state.store.log_action(mail.account_id, &mail.msg_key, "quarantine", "user", &sender, &mail.subject, "직접 스팸으로 표시함", now_secs());
    Ok(later(applied))
}

/// 격리한 메일을 받은편지함으로 되돌린다. `allow`면 이 보낸 곳을 허용 목록에 넣어 다시는 격리하지 않는다.
async fn restore(state: &AppState, id: MessageId, allow: bool) -> CmdResult<bool> {
    let mail = facts_of(state, id)?;
    let sender = sender_of(&mail);
    let applied = state.engine.restore(id).await.map_err(text)?;
    agent::relabel(state, &mail, Category::Normal, "스팸이 아니라고 직접 표시함")?;
    if allow && !sender.is_empty() {
        state.store.save_rule(&sender, RuleKind::Allow, None, now_secs()).map_err(text)?;
    }
    let _ = state.store.mark_quarantine_undone(mail.account_id, &mail.msg_key);
    let _ = state.store.log_action(mail.account_id, &mail.msg_key, "restore", "user", &sender, &mail.subject, "받은편지함으로 되돌림", now_secs());
    Ok(later(applied))
}

#[tauri::command]
async fn restore_message(state: State<'_, AppState>, id: MessageId, allow: bool) -> CmdResult<bool> {
    restore(&state, id, allow).await
}

/// 조치 기록에서 격리 또는 폴더 정리를 되돌린다.
#[tauri::command]
async fn ai_undo(state: State<'_, AppState>, action_id: i64) -> CmdResult<bool> {
    let action = state.store.get_action(action_id).map_err(text)?.ok_or("기록을 찾을 수 없습니다.")?;
    if action.undone {
        return Err("이미 되돌린 기록입니다.".into());
    }
    match action.kind.as_str() {
        "quarantine" => {
            let id = state
                .store
                .find_by_key(action.account_id, &action.msg_key, FolderRole::Quarantine)
                .map_err(text)?
                .ok_or("격리함에서 이 메일을 찾지 못했습니다. 이미 옮겼거나, 아직 받아 오는 중일 수 있습니다.")?;
            restore(&state, id, false).await
        }
        "organize" => {
            let origin = state
                .store
                .folder_by_raw(action.account_id, &action.origin)
                .map_err(text)?
                .ok_or("원래 있던 폴더를 찾지 못했습니다.")?;
            let id = state
                .store
                .find_anywhere(action.account_id, &action.msg_key)
                .map_err(text)?
                .ok_or("이 메일을 찾지 못했습니다. 아직 받아 오는 중일 수 있습니다. 잠시 뒤 다시 해 보세요.")?;
            let applied = state.engine.move_message(id, Some(origin.id)).await.map_err(text)?;
            state.store.mark_action_undone(action.id).map_err(text)?;
            Ok(later(applied))
        }
        _ => Err("되돌릴 수 있는 기록이 아닙니다.".into()),
    }
}

// ───────── 임시 저장 ─────────

/// 쓰던 메일을 이 PC에 저장하고 번호를 돌려준다. 내용은 화면이 정한 모양의 JSON이다.
#[tauri::command]
fn save_draft(state: State<'_, AppState>, id: Option<i64>, json: String) -> CmdResult<i64> {
    let value: serde_json::Value = serde_json::from_str(&json).map_err(|_| "쓰던 메일을 저장하지 못했습니다.".to_string())?;
    let field = |name: &str| value.get(name).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    // 지워진 계정을 가리키고 있으면 계정 없이 저장한다.
    let account_id = value
        .get("accountId")
        .and_then(|v| v.as_i64())
        .filter(|id| matches!(state.store.get_account(*id), Ok(Some(_))));
    let now = now_secs();
    state.store.save_draft(id, account_id, &field("subject"), &field("to"), &json, now).map_err(text)
}

#[tauri::command]
fn list_drafts(state: State<'_, AppState>) -> CmdResult<Vec<DraftInfo>> {
    state.store.list_drafts().map_err(text)
}

#[tauri::command]
fn get_draft(state: State<'_, AppState>, id: i64) -> CmdResult<Option<String>> {
    state.store.get_draft(id).map_err(text)
}

#[tauri::command]
fn delete_draft(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.store.delete_draft(id).map_err(text)
}

// ───────── 로그인할 때 자동 실행 ─────────

#[tauri::command]
fn autostart_get(app: AppHandle) -> CmdResult<bool> {
    use tauri_plugin_autostart::ManagerExt;
    app.autolaunch().is_enabled().map_err(text)
}

#[tauri::command]
fn autostart_set(app: AppHandle, on: bool) -> CmdResult<bool> {
    use tauri_plugin_autostart::ManagerExt;
    let launcher = app.autolaunch();
    if on { launcher.enable() } else { launcher.disable() }.map_err(text)?;
    launcher.is_enabled().map_err(text)
}

// ───────── 받은 첨부 ─────────

/// 메일 원문. 한 번 받으면 캐시에 두어, 미리보기 뒤 저장할 때 다시 받지 않는다.
async fn raw_of(state: &AppState, id: MessageId) -> CmdResult<Vec<u8>> {
    let message = state.store.get_message(id).map_err(text)?.ok_or("메일을 찾을 수 없습니다.")?;
    let name = format!("{id}-{}-{}.eml", message.summary.uid, message.size);
    let path = state.cache_dir.join("raw").join(name);
    if let Ok(bytes) = std::fs::read(&path) {
        return Ok(bytes);
    }
    let bytes = state.engine.raw_message(id).await.map_err(text)?;
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(&path, &bytes);
    }
    Ok(bytes)
}

async fn attachment_of(state: &AppState, id: MessageId, index: usize) -> CmdResult<(AttachmentMeta, Vec<u8>)> {
    let raw = raw_of(state, id).await?;
    parse::extract_attachment(&raw, index).ok_or_else(|| "첨부 파일을 찾을 수 없습니다.".to_string())
}

/// 첨부 내용 그대로 (그림·PDF 미리보기용).
#[tauri::command]
async fn attachment_bytes(state: State<'_, AppState>, id: MessageId, index: usize) -> CmdResult<tauri::ipc::Response> {
    Ok(tauri::ipc::Response::new(attachment_of(&state, id, index).await?.1))
}

/// HTML·글 첨부를 화면에 보여도 안전한 문서로 바꾼다 (스크립트 제거, 바깥 그림 차단).
#[tauri::command]
async fn attachment_html(state: State<'_, AppState>, id: MessageId, index: usize) -> CmdResult<String> {
    let (meta, data) = attachment_of(&state, id, index).await?;
    let ext = files::extension(&meta.name);
    if hwp::is_hwp(&ext) {
        let text = hwp::text_of(&ext, &data)?;
        let note = "글자만 뽑아 보여 줍니다. 표·그림·모양은 \"기본 앱으로 열기\"로 확인하세요.";
        let body = format!(
            "<p style=\"color:#6b6660;font-size:13px\">{note}</p><pre style=\"white-space:pre-wrap;font-family:inherit\">{}</pre>",
            html::escape(&text)
        );
        return Ok(html::sanitize(&body, false).document);
    }
    let content = files::decode_text(&data);
    let body = if meta.mime == "text/html" || ext.starts_with("htm") {
        content
    } else {
        format!("<pre style=\"white-space:pre-wrap\">{}</pre>", html::escape(&content))
    };
    Ok(html::sanitize(&body, false).document)
}

/// 다운로드 폴더에 저장하고 저장한 경로를 돌려준다. 같은 이름이 있으면 번호를 붙인다.
#[tauri::command]
async fn save_attachment(app: AppHandle, state: State<'_, AppState>, id: MessageId, index: usize) -> CmdResult<String> {
    let (meta, data) = attachment_of(&state, id, index).await?;
    let dir = app.path().download_dir().map_err(text)?;
    let path = files::free_path(&dir, &files::safe_name(&meta.name));
    std::fs::write(&path, data).map_err(|e| format!("저장하지 못했습니다: {e}"))?;
    Ok(path.to_string_lossy().into_owned())
}

/// 기본 프로그램으로 연다 (한글 뷰어, 미리보기 등). 실행 파일 종류는 열지 않는다.
#[tauri::command]
async fn open_attachment(app: AppHandle, state: State<'_, AppState>, id: MessageId, index: usize) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let (meta, data) = attachment_of(&state, id, index).await?;
    let name = files::safe_name(&meta.name);
    if !files::is_openable(&name) {
        return Err("이 형식은 바로 열 수 없습니다. 저장한 뒤 확인하세요.".into());
    }
    let dir = state.cache_dir.join("open").join(format!("{id}-{index}"));
    std::fs::create_dir_all(&dir).map_err(text)?;
    let path = dir.join(name);
    std::fs::write(&path, data).map_err(text)?;
    app.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(text)
}

// ───────── 잠긴 문서 (보안메일 HTML) ─────────

/// 이 이름으로 시작하는 창은 믿을 수 없는 문서를 스크립트를 켠 채 보여 준다. 앱 명령을 쓰지 못한다.
const LOCKED_PREFIX: &str = "locked-";

/// HTML 첨부를 전용 창에서 연다. 문서의 스크립트가 돌아가지만 앱의 기능에는 닿지 못한다.
/// 돌려주는 값은 창 이름(인쇄할 때 쓴다).
#[tauri::command]
async fn open_locked(app: AppHandle, state: State<'_, AppState>, id: MessageId, index: usize) -> CmdResult<String> {
    let label = format!("{LOCKED_PREFIX}{id}-{index}");
    if let Some(window) = app.get_webview_window(&label) {
        let _ = window.set_focus();
        return Ok(label);
    }
    let (meta, data) = attachment_of(&state, id, index).await?;
    if !files::extension(&meta.name).starts_with("htm") {
        return Err("HTML 문서만 전용 창에서 열 수 있습니다.".into());
    }
    let server = {
        let mut slot = state.locked.lock().unwrap_or_else(|e| e.into_inner());
        match &*slot {
            Some(server) => server.clone(),
            None => {
                let server = Arc::new(locked::DocServer::start().map_err(|e| format!("전용 창을 준비하지 못했습니다: {e}"))?);
                *slot = Some(server.clone());
                server
            }
        }
    };
    let url = server.publish(files::decode_text(&data).into_bytes());
    let window = tauri::WebviewWindowBuilder::new(&app, &label, tauri::WebviewUrl::External(url.parse().map_err(text)?))
        .title(format!("잠긴 문서 — {}", meta.name))
        .inner_size(1000.0, 820.0)
        .min_inner_size(480.0, 360.0)
        // 다른 누리집의 로그인 정보·쿠키와 섞이지 않게 하고, 닫으면 남기지 않는다.
        .incognito(true)
        .build();
    let window = match window {
        Ok(window) => window,
        Err(e) => {
            server.remove(&url);
            return Err(format!("전용 창을 열지 못했습니다: {e}"));
        }
    };
    window.on_window_event(move |event| {
        if let tauri::WindowEvent::Destroyed = event {
            server.remove(&url);
        }
    });
    Ok(label)
}

/// 전용 창의 문서를 인쇄한다 (인쇄 창에서 "PDF로 저장"을 고르면 PDF로 남길 수 있다).
#[tauri::command]
fn print_locked(app: AppHandle, label: String) -> CmdResult<()> {
    if !label.starts_with(LOCKED_PREFIX) {
        return Err("잠긴 문서 창이 아닙니다.".into());
    }
    let window = app.get_webview_window(&label).ok_or("문서 창이 닫혀 있습니다. 다시 여세요.")?;
    window.print().map_err(text)
}

/// 저장한 파일을 Finder(탐색기)에서 보여 준다.
#[tauri::command]
fn reveal_file(app: AppHandle, path: String) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;
    app.opener().reveal_item_in_dir(path).map_err(text)
}

// ───────── 보내기 ─────────

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendFile {
    name: String,
    mime: String,
    /// base64로 적은 내용
    data: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SendInput {
    account_id: AccountId,
    to: Vec<Address>,
    #[serde(default)]
    cc: Vec<Address>,
    #[serde(default)]
    bcc: Vec<Address>,
    subject: String,
    html: String,
    text: String,
    /// 답장하는 원래 메일
    reply_to: Option<MessageId>,
    /// 전달하는 원래 메일 — 그 메일의 첨부를 함께 보낸다
    forward_of: Option<MessageId>,
    #[serde(default)]
    attachments: Vec<SendFile>,
}

/// 메일을 바로 보낸다. 사용자가 "보내기"를 눌렀을 때만 불린다(AI는 보내지 않는다).
#[tauri::command]
async fn send_mail(state: State<'_, AppState>, input: SendInput) -> CmdResult<()> {
    deliver(&state, input).await
}

/// 메일 한 통을 메일 서버로 내보낸다. 부르는 곳은 둘뿐이다: 바로 보내기, 보낼 편지함(사용자가 넣은 메일).
async fn deliver(state: &AppState, input: SendInput) -> CmdResult<()> {
    use base64::Engine as _;
    let account = state.store.get_account(input.account_id).map_err(text)?.ok_or("보내는 계정을 찾을 수 없습니다.")?;
    let mut attachments = Vec::new();
    if let Some(original) = input.forward_of {
        let raw = raw_of(state, original).await?;
        attachments.extend(
            parse::extract_attachments(&raw).into_iter().map(|(meta, data)| OutAttachment { name: meta.name, mime: meta.mime, data }),
        );
    }
    for file in input.attachments {
        let data = base64::engine::general_purpose::STANDARD
            .decode(file.data.as_bytes())
            .map_err(|_| format!("첨부 \"{}\"을(를) 읽지 못했습니다.", file.name))?;
        attachments.push(OutAttachment { name: file.name, mime: file.mime, data });
    }
    // 보낸 주소를 주소록이 기억한다 (자동 완성 순서).
    let people: Vec<Address> = input.to.iter().chain(&input.cc).chain(&input.bcc).cloned().collect();
    let (in_reply_to, thread_root) = match input.reply_to {
        Some(original) => match state.store.message_ids(original).map_err(text)? {
            // 대화 묶음 키가 Message-ID가 아니라 제목일 수 있다. 그때는 References에 넣지 않는다.
            Some((message_id, thread_key)) => (message_id, Some(thread_key).filter(|k| k.contains('@'))),
            None => (None, None),
        },
        None => (None, None),
    };
    let mail = Outgoing {
        from: Some(Address { name: Some(account.display_name.clone()).filter(|n| !n.is_empty()), email: account.email.clone() }),
        to: input.to,
        cc: input.cc,
        bcc: input.bcc,
        subject: input.subject,
        html: input.html,
        text: input.text,
        in_reply_to,
        thread_root,
        attachments,
    };
    state.engine.send(account.id, mail, input.reply_to).await.map_err(text)?;
    let now = now_secs();
    let _ = state.store.touch_contacts(&people, now);
    Ok(())
}

// ───────── 주소록 ─────────

#[tauri::command]
fn list_contacts(state: State<'_, AppState>) -> CmdResult<Vec<Contact>> {
    state.store.list_contacts().map_err(text)
}

#[tauri::command]
fn save_contact(state: State<'_, AppState>, contact: Contact) -> CmdResult<Contact> {
    if !contact.email.contains('@') {
        return Err("메일 주소를 확인하세요.".into());
    }
    state.store.save_contact(&contact).map_err(|e| match e {
        mail_core::store::StoreError::Duplicate(_) => "같은 메일 주소가 이미 주소록에 있습니다.".to_string(),
        other => text(other),
    })
}

#[tauri::command]
fn delete_contact(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.store.delete_contact(id).map_err(text)
}

/// 받는 사람 칸의 자동 완성 후보.
#[tauri::command]
fn suggest_addresses(state: State<'_, AppState>, term: String) -> CmdResult<Vec<Contact>> {
    state.store.suggest_addresses(&term, 8).map_err(text)
}

// ───────── 서명 ─────────

#[tauri::command]
fn list_signatures(state: State<'_, AppState>) -> CmdResult<Vec<Signature>> {
    state.store.list_signatures().map_err(text)
}

#[tauri::command]
fn save_signature(state: State<'_, AppState>, signature: Signature) -> CmdResult<Signature> {
    if signature.name.trim().is_empty() {
        return Err("서명 이름을 입력하세요.".into());
    }
    state.store.save_signature(&signature).map_err(text)
}

#[tauri::command]
fn delete_signature(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.store.delete_signature(id).map_err(text)
}

// ───────── 비밀번호 보관함 (잠긴 문서용) ─────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct VaultView {
    keys: Vec<VaultKey>,
    /// 이 보낸 곳의 문서를 지난번에 연 열쇠
    last_used: Option<i64>,
}

#[tauri::command]
fn vault_list(state: State<'_, AppState>, sender: Option<String>) -> CmdResult<VaultView> {
    let keys = state.store.list_vault_keys().map_err(text)?;
    let last_used = match sender.as_deref().filter(|s| !s.is_empty()) {
        Some(sender) => state.store.vault_rule(sender).map_err(text)?,
        None => None,
    };
    Ok(VaultView { keys, last_used })
}

/// 열쇠를 더한다. 값은 Keychain에만 넣고 DB에는 이름과 메모만 남긴다.
#[tauri::command]
fn vault_add(state: State<'_, AppState>, label: String, note: String, value: String) -> CmdResult<VaultKey> {
    if label.trim().is_empty() || value.is_empty() {
        return Err("이름과 값을 입력하세요.".into());
    }
    let key = state.store.add_vault_key(&label, &note).map_err(|e| match e {
        mail_core::store::StoreError::Duplicate(_) => "같은 이름의 열쇠가 이미 있습니다.".to_string(),
        other => text(other),
    })?;
    if let Err(e) = state.credentials.set(SecretKind::VaultKey(key.id), &value) {
        let _ = state.store.delete_vault_key(key.id);
        return Err(text(e));
    }
    Ok(key)
}

#[tauri::command]
fn vault_delete(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.credentials.delete(SecretKind::VaultKey(id)).map_err(text)?;
    state.store.delete_vault_key(id).map_err(text)
}

/// 열쇠 값을 꺼낸다(사용자가 "복사"를 눌렀을 때). 보낸 곳을 주면 "이 보낸 곳은 이 열쇠"로 기억한다.
#[tauri::command]
fn vault_value(state: State<'_, AppState>, id: i64, sender: Option<String>) -> CmdResult<String> {
    let value = state.credentials.get(SecretKind::VaultKey(id)).map_err(text)?.ok_or("저장된 값이 없습니다. 열쇠를 다시 등록하세요.")?;
    if let Some(sender) = sender.filter(|s| !s.is_empty()) {
        let _ = state.store.set_vault_rule(&sender, id);
    }
    Ok(value)
}

/// 쓰던 메일을 별도 창으로 넘기려고 잠시 맡긴다. (첨부가 커도 되도록 브라우저 저장소 대신 여기에 둔다)
#[tauri::command]
fn stash_draft(state: State<'_, AppState>, key: String, json: String) {
    state.drafts.lock().unwrap_or_else(|e| e.into_inner()).insert(key, json);
}

#[tauri::command]
fn take_draft(state: State<'_, AppState>, key: String) -> Option<String> {
    state.drafts.lock().unwrap_or_else(|e| e.into_inner()).remove(&key)
}

// ───────── 시작 ─────────

/// 앱 자료를 두는 폴더. 프로젝트 폴더(외장 SSD)와 상관없이 내장 디스크의 사용자 데이터 폴더에 둔다.
fn data_dir(app: &AppHandle) -> tauri::Result<std::path::PathBuf> {
    Ok(app.path().data_dir()?.join("PJT-Email"))
}

fn setup(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let dir = data_dir(app.handle())?;
    std::fs::create_dir_all(&dir)?;
    // 백업으로 되돌리기를 준비해 두었으면 저장소를 열기 전에 바꿔 넣는다.
    extras::apply_restore(&dir);
    let store = Arc::new(Store::open(&dir.join("mail.sqlite"))?);
    let credentials = Arc::new(keychain::Keychain::default());
    let tokens = Arc::new(gmail::TokenStore::new(credentials.clone(), store.clone()));
    let engine = Engine::new(store.clone(), tokens.clone(), Arc::new(UiObserver(app.handle().clone())))?;
    for account in store.list_accounts()? {
        engine.start(account);
    }
    let cache_dir = app.path().cache_dir()?.join("PJT-Email");
    tray(app)?;
    app.manage(AppState { store, credentials, tokens, engine, cache_dir, drafts: Default::default(), locked: Default::default(), ai_error: Default::default() });
    // 보낼 편지함(예약 발송·발송 취소)과 다시 볼 메일을 살피는 시계.
    tauri::async_runtime::spawn(extras::run_clock(app.handle().clone()));
    // 법원·소송 메일이 "청구"로 붙어 있던 것을 한 번 바로잡는다 (이 PC 안에서만).
    if let Some(state) = app.try_state::<AppState>() {
        let _ = agent::fix_legal_bills(&state);
    }
    // Slack 채팅으로 메일 찾기 (켜 두었을 때만 Slack에 연결한다).
    tauri::async_runtime::spawn(slack_chat::run(app.handle().clone()));
    // GitHub 릴리스에 새 판이 나오면 받아 설치하고 다시 켠다 (설치 파일로 깐 Windows 앱만).
    #[cfg(windows)]
    tauri::async_runtime::spawn(update::run(app.handle().clone()));
    // 로그인할 때 자동으로 켜진 경우에는 창을 띄우지 않고 메뉴 막대에만 있는다.
    if std::env::args().any(|arg| arg == HIDDEN_ARG) {
        if let Some(window) = app.get_webview_window("main") {
            let _ = window.hide();
        }
    }
    Ok(())
}

/// 자동 실행으로 켜질 때 붙는 인자.
const HIDDEN_ARG: &str = "--hidden";

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// 메뉴 막대(트레이) 아이콘. 창을 닫아도 여기서 다시 열 수 있고, 메일은 계속 받는다.
fn tray(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::TrayIconBuilder;
    let open = MenuItem::with_id(app, "open", "PJT Email 열기", true, None::<&str>)?;
    let sync = MenuItem::with_id(app, "sync", "지금 받기", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "끝내기", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &sync, &quit])?;
    let mut builder = TrayIconBuilder::with_id("main").tooltip("PJT Email").menu(&menu).on_menu_event(|app, event| {
        match event.id().as_ref() {
            "open" => show_main(app),
            "sync" => {
                if let Some(state) = app.try_state::<AppState>() {
                    state.engine.sync_now(None);
                }
            }
            "quit" => app.exit(0),
            _ => {}
        }
    });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    // Windows에서는 아이콘을 왼쪽 단추로 누르면 창을 열고, 메뉴는 오른쪽 단추로 연다(Dock이 없다).
    #[cfg(windows)]
    {
        use tauri::tray::{MouseButton, MouseButtonState, TrayIconEvent};
        builder = builder.show_menu_on_left_click(false).on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                show_main(tray.app_handle());
            }
        });
    }
    builder.build(app)?;
    Ok(())
}

/// 잠긴 문서 창에서 온 요청은 어떤 명령도 실행하지 않는다.
/// (그 창은 앱과 출처가 달라 Tauri가 이미 막지만, 창 이름으로 한 번 더 막는다.)
fn guarded<R: tauri::Runtime>(
    handler: impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        if invoke.message.webview().label().starts_with(LOCKED_PREFIX) {
            invoke.resolver.reject("이 창에서는 쓸 수 없는 기능입니다.");
            return true;
        }
        handler(invoke)
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
/// 채팅 AI가 `--mcp`로 띄웠을 때: 창 없이 MCP 서버로만 돈다.
pub fn run_mcp() -> i32 {
    mcp::serve()
}

pub fn run() {
    let builder = tauri::Builder::default();
    // 이미 켜져 있으면(창을 닫아 알림 영역에만 있을 때 포함) 새로 켜지 않고 그 창을 연다. 가장 먼저 붙여야 한다.
    #[cfg(windows)]
    let builder = builder
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_updater::Builder::new().build());
    builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec![HIDDEN_ARG])))
        // 본 창을 닫으면 끝내지 않고 숨긴다. 메일 받기와 알림은 계속된다(끝내기는 메뉴 막대 아이콘에서).
        .on_window_event(|window, event| {
            if window.label() == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .setup(|app| setup(app))
        .invoke_handler(guarded(tauri::generate_handler![
            list_accounts,
            set_account_order,
            preset_for,
            add_account,
            remove_account,
            list_messages,
            open_message,
            sync_now,
            set_seen,
            set_flagged,
            trash_message,
            attachment_bytes,
            attachment_html,
            save_attachment,
            open_attachment,
            reveal_file,
            send_mail,
            stash_draft,
            take_draft,
            list_contacts,
            save_contact,
            delete_contact,
            suggest_addresses,
            list_signatures,
            save_signature,
            delete_signature,
            vault_list,
            vault_add,
            vault_delete,
            vault_value,
            move_message,
            delete_forever,
            list_folders,
            pending_count,
            save_draft,
            list_drafts,
            get_draft,
            delete_draft,
            autostart_get,
            autostart_set,
            open_locked,
            print_locked,
            ai_status,
            ai_set_enabled,
            ai_set_cap,
            ai_set_provider,
            ai_set_key,
            ai_clear_key,
            ai_save_provider,
            ai_test,
            set_folder_pinned,
            bulk_action,
            mark_folder_read,
            organize_suggest,
            organize_apply,
            ai_set_account,
            ai_rules,
            ai_add_rule,
            ai_delete_rule,
            ai_actions,
            ai_classify_inbox,
            ai_undo,
            set_category,
            quarantine_message,
            restore_message,
            extras::snooze,
            extras::unsnooze,
            slack_chat::slack_chat_status,
            slack_chat::slack_chat_save,
            slack_chat::slack_chat_set_secret,
            slack_chat::slack_chat_test,
            remote::remote_status,
            remote::remote_save,
            remote::remote_set_secret,
            remote::remote_test,
            remote::set_zone,
            connect::mcp_connect_status,
            connect::mcp_connect_desktop,
            connect::mcp_connect_code,
            mcp::mcp_status,
            mcp::mcp_set_enabled,
            mcp::mcp_requests,
            mcp::mcp_approve,
            mcp::mcp_reject,
            gmail::google_client,
            gmail::google_save_client,
            gmail::add_gmail_account,
            gmail::gmail_relogin,
            ai_models,
            ai_add_important,
            ai_important_words,
            ai_set_important_words,
            ai_apply_important,
            ai_guidance,
            ai_set_guidance,
            list_image_senders,
            set_image_sender,
            extras::side_counts,
            extras::list_templates,
            extras::save_template,
            extras::delete_template,
            extras::queue_mail,
            extras::list_outbox,
            extras::cancel_outbox,
            extras::send_outbox_now,
            extras::backup_now,
            extras::list_backups,
            extras::restore_backup,
            extras::restart_app,
            extras::export_folder,
            extras::nl_search
        ]))
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| {
            // Dock 아이콘을 누르면 숨겨 둔 창을 다시 보여 준다 (macOS).
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen { .. } = event {
                show_main(app);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}

#[cfg(test)]
mod tests {
    use super::in_order;

    #[test]
    fn accounts_follow_the_saved_order_and_new_ones_come_last() {
        assert_eq!(in_order(vec![1, 2, 3, 4], &[3, 1], |id| *id), vec![3, 1, 2, 4]);
        assert_eq!(in_order(vec![1, 2, 3], &[], |id| *id), vec![1, 2, 3], "정한 순서가 없으면 번호순");
        assert_eq!(in_order(vec![1, 2], &[9, 2], |id| *id), vec![2, 1], "지워진 계정 번호는 무시");
    }
}
