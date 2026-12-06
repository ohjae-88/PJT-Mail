//! 채팅 AI 연결(MCP)을 앱에 잇는 자리.
//!
//! 채팅 AI는 `--mcp`로 띄운 이 프로그램과 표준 입출력으로 이야기한다(`mail-mcp`). 그쪽은 메일을 찾고 읽을 뿐,
//! 지우기·옮기기·읽음 표시·보내기는 요청으로 적어 둘 수만 있다. **실행하는 곳은 여기 하나뿐이고,
//! 사용자가 "승인 대기" 화면에서 승인을 눌렀을 때만 실행한다.** 지우기는 휴지통으로 옮기는 것까지다
//! (완전히 지우지 않는다). 보내기는 승인 뒤에도 보낼 편지함을 거쳐 10초 동안 취소할 수 있다.

use std::path::PathBuf;

use mail_core::model::{AccountId, Address, FolderId, McpRequest, MessageId};
use mail_core::store::Store;
use mail_sync::engine::{BulkAction, BulkOutcome, MailFlag};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{extras, now_secs, text, AppState, CmdResult, SendInput};

/// 승인 화면에 보여 주는 요청 수(대기 중인 것 + 최근에 끝난 것).
const SHOWN: u32 = 60;

// ───────── `--mcp`로 띄웠을 때 ─────────

/// 앱 자료 폴더. 화면 없이 뜨므로 Tauri에 묻지 않고 같은 자리를 직접 찾는다.
fn data_dir() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home()?.join("Library/Application Support")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".local/share")))?
    };
    Some(base.join("PJT-Email"))
}

/// MCP 서버로 돈다: 표준 입력이 닫힐 때까지. 창을 띄우지 않고 Keychain도 열지 않는다.
pub fn serve() -> i32 {
    let Some(path) = data_dir().map(|dir| dir.join("mail.sqlite")).filter(|p| p.is_file()) else {
        eprintln!("PJT Email의 자료를 찾지 못했습니다. 앱을 먼저 한 번 실행해 주세요.");
        return 1;
    };
    let store = match Store::open(&path) {
        Ok(store) => store,
        Err(e) => {
            eprintln!("PJT Email의 자료를 열지 못했습니다: {e}");
            return 1;
        }
    };
    match mail_mcp::serve(&store, std::io::stdin().lock(), std::io::stdout().lock()) {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

// ───────── 설정 ─────────

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    enabled: bool,
    /// 채팅 AI 쪽 설정에 적을 프로그램 자리
    program: String,
    pending: u32,
    /// 채팅 AI에 보이는 계정 이름
    open_accounts: Vec<String>,
    /// "외부 AI로 보내기"를 꺼 둬서 보이지 않는 계정 이름
    closed_accounts: Vec<String>,
}

fn enabled(state: &AppState) -> bool {
    state.store.setting(mail_mcp::KEY_ENABLED).ok().flatten().as_deref() == Some("1")
}

#[tauri::command]
pub fn mcp_status(state: State<'_, AppState>) -> CmdResult<Status> {
    let (open, closed): (Vec<_>, Vec<_>) = state.store.list_accounts().map_err(text)?.into_iter().partition(|a| !a.ai_external_disabled);
    Ok(Status {
        enabled: enabled(&state),
        program: std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default(),
        pending: state.store.pending_mcp_count().map_err(text)?,
        open_accounts: open.into_iter().map(|a| a.label).collect(),
        closed_accounts: closed.into_iter().map(|a| a.label).collect(),
    })
}

#[tauri::command]
pub fn mcp_set_enabled(state: State<'_, AppState>, on: bool) -> CmdResult<()> {
    state.store.set_setting(mail_mcp::KEY_ENABLED, if on { "1" } else { "0" }).map_err(text)
}

// ───────── 승인 대기 ─────────

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Payload {
    ids: Vec<MessageId>,
    folder_id: Option<FolderId>,
    read: Option<bool>,
    to: Vec<String>,
    cc: Vec<String>,
    subject: String,
    body: String,
    reply_to: Option<MessageId>,
}

fn payload(request: &McpRequest) -> CmdResult<Payload> {
    serde_json::from_str(&request.payload).map_err(|_| "요청 내용을 읽을 수 없습니다.".to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MailLine {
    id: MessageId,
    sender: String,
    subject: String,
    date: i64,
    folder: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Letter {
    to: Vec<String>,
    cc: Vec<String>,
    subject: String,
    body: String,
    /// 답장이면 원래 메일의 제목
    reply_to: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestView {
    id: i64,
    kind: String,
    account_id: AccountId,
    account: String,
    summary: String,
    reason: String,
    state: String,
    note: String,
    created: i64,
    decided: Option<i64>,
    /// 요청에 든 메일 (지금도 있는 것만)
    mails: Vec<MailLine>,
    /// 요청에 들었지만 지금은 없는 메일 수
    missing: usize,
    /// 보내기 요청이면 보낼 편지
    letter: Option<Letter>,
}

fn view(state: &AppState, request: McpRequest) -> RequestView {
    let p = payload(&request).unwrap_or_default();
    let mut mails = Vec::new();
    for id in &p.ids {
        if let Ok(Some(m)) = state.store.get_message(*id) {
            let s = m.summary;
            mails.push(MailLine {
                id: s.id,
                sender: s.from.as_ref().map(|a| a.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| a.email.clone())).unwrap_or_default(),
                subject: s.subject,
                date: s.date,
                folder: s.folder_path,
            });
        }
    }
    let letter = (request.kind == "send").then(|| Letter {
        reply_to: p.reply_to.and_then(|id| state.store.get_message(id).ok().flatten()).map(|m| m.summary.subject),
        to: p.to,
        cc: p.cc,
        subject: p.subject,
        body: p.body,
    });
    RequestView {
        account: state.store.get_account(request.account_id).ok().flatten().map(|a| a.label).unwrap_or_default(),
        missing: p.ids.len() - mails.len(),
        id: request.id,
        kind: request.kind,
        account_id: request.account_id,
        summary: request.summary,
        reason: request.reason,
        state: request.state,
        note: request.note,
        created: request.created,
        decided: request.decided,
        mails,
        letter,
    }
}

#[tauri::command]
pub fn mcp_requests(state: State<'_, AppState>) -> CmdResult<Vec<RequestView>> {
    Ok(state.store.list_mcp_requests(SHOWN).map_err(text)?.into_iter().map(|r| view(&state, r)).collect())
}

fn report(outcome: BulkOutcome, missing: usize) -> Result<String, String> {
    let n = outcome.done + outcome.later;
    let mut note = format!("{n}통 처리했습니다.");
    if outcome.later > 0 {
        note.push_str(" 연결이 끊겨 있어, 다시 연결되면 서버에 반영합니다.");
    }
    if missing > 0 {
        note.push_str(&format!(" {missing}통은 이미 없어서 뺐습니다."));
    }
    if outcome.failed > 0 {
        let why = outcome.error.unwrap_or_default();
        return if n == 0 { Err(format!("하지 못했습니다. {why}")) } else { Ok(format!("{note} {}통은 하지 못했습니다. {why}", outcome.failed)) };
    }
    Ok(note)
}

/// 글만 있는 본문을 HTML로 바꾼다.
fn html_of(body: &str) -> String {
    let escaped = body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    format!("<div>{}</div>", escaped.replace("\r\n", "\n").replace('\n', "<br>"))
}

/// 승인된 요청을 실행한다. 이 함수는 `mcp_approve`에서만 불린다.
async fn carry_out(app: &AppHandle, state: &AppState, request: &McpRequest) -> Result<String, String> {
    let p = payload(request)?;
    // 요청이 올라온 뒤로 계정을 닫았거나 연결을 껐으면 승인해도 실행하지 않는다.
    let account = state.store.get_account(request.account_id).map_err(text)?.ok_or("계정이 없습니다.")?;
    if account.ai_external_disabled {
        return Err("이 계정은 \"외부 AI로 보내기\"가 꺼져 있어 실행하지 않았습니다.".into());
    }
    if request.kind == "send" {
        let address = |email: &String| Address { name: None, email: email.clone() };
        let input = SendInput {
            account_id: account.id,
            to: p.to.iter().map(address).collect(),
            cc: p.cc.iter().map(address).collect(),
            bcc: Vec::new(),
            subject: p.subject.clone(),
            html: html_of(&p.body),
            text: p.body.clone(),
            reply_to: p.reply_to,
            forward_of: None,
            attachments: Vec::new(),
        };
        // 보내기를 취소하면 쓰기 창에 되살릴 내용.
        let draft = serde_json::json!({
            "id": null, "accountId": account.id, "to": p.to.join(", "), "cc": p.cc.join(", "), "bcc": "",
            "subject": p.subject, "html": input.html, "replyTo": p.reply_to, "forwardOf": null, "forwardFiles": [], "files": [],
        });
        extras::enqueue(app, state, input, draft.to_string(), None)?;
        return Ok("보낼 편지함에 넣었습니다. 10초 뒤에 나갑니다.".into());
    }
    // 지금도 이 계정에 있는 메일만 다룬다.
    let ids: Vec<MessageId> =
        p.ids.iter().copied().filter(|id| state.store.get_message(*id).ok().flatten().is_some_and(|m| m.summary.account_id == account.id)).collect();
    let missing = p.ids.len() - ids.len();
    if ids.is_empty() {
        return Err("요청에 든 메일이 이제 없습니다.".into());
    }
    let action = match request.kind.as_str() {
        "trash" => BulkAction::Trash,
        "move" => {
            let folder = p.folder_id.and_then(|id| state.store.get_folder(id).ok().flatten()).filter(|f| f.account_id == account.id).ok_or("옮길 폴더가 이제 없습니다.")?;
            BulkAction::Move(folder.id)
        }
        "mark" => BulkAction::Flag(MailFlag::Seen, p.read.unwrap_or(true)),
        _ => return Err("모르는 종류의 요청입니다.".into()),
    };
    report(state.engine.bulk(ids, action).await.map_err(text)?, missing)
}

/// 사용자가 승인했다: 요청을 실행한다. 같은 요청은 한 번만 실행된다.
#[tauri::command]
pub async fn mcp_approve(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<String> {
    let request = state.store.get_mcp_request(id).map_err(text)?.ok_or("요청을 찾을 수 없습니다.")?;
    if !state.store.decide_mcp_request(id, "done", "", now_secs()).map_err(text)? {
        return Err("이미 처리한 요청입니다.".into());
    }
    let result = carry_out(&app, &state, &request).await;
    let (final_state, note) = match &result {
        Ok(note) => ("done", note.as_str()),
        Err(why) => ("failed", why.as_str()),
    };
    state.store.finish_mcp_request(id, final_state, note).map_err(text)?;
    announce(&app, &state);
    let _ = app.emit("mail-changed", crate::MailEvent { account_id: request.account_id, new_count: 0 });
    result
}

#[tauri::command]
pub fn mcp_reject(app: AppHandle, state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    if !state.store.decide_mcp_request(id, "rejected", "", now_secs()).map_err(text)? {
        return Err("이미 처리한 요청입니다.".into());
    }
    announce(&app, &state);
    Ok(())
}

fn announce(app: &AppHandle, state: &AppState) {
    let _ = app.emit("mcp-changed", state.store.pending_mcp_count().unwrap_or(0));
}

/// 시계가 가끔 부른다: 채팅 AI 쪽(다른 프로세스)이 올린 요청이 늘었으면 화면에 알린다.
pub fn watch(app: &AppHandle, last: &mut u32) {
    use tauri_plugin_notification::NotificationExt;
    let Some(state) = app.try_state::<AppState>() else { return };
    let pending = state.store.pending_mcp_count().unwrap_or(*last);
    if pending == *last {
        return;
    }
    if pending > *last {
        let _ = app.notification().builder().title("승인 요청 · PJT Email").body("채팅 AI가 메일 작업을 요청했습니다. 앱의 \"승인 대기\"에서 확인해 주세요.").show();
    }
    *last = pending;
    let _ = app.emit("mcp-changed", pending);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_becomes_safe_html() {
        assert_eq!(html_of("안녕하세요.\r\n<b>확인</b> & 회신\n끝"), "<div>안녕하세요.<br>&lt;b&gt;확인&lt;/b&gt; &amp; 회신<br>끝</div>");
    }

    #[test]
    fn the_outcome_note_says_what_happened() {
        let ok = BulkOutcome { done: 2, later: 1, ..BulkOutcome::default() };
        assert_eq!(report(ok, 1).unwrap(), "3통 처리했습니다. 연결이 끊겨 있어, 다시 연결되면 서버에 반영합니다. 1통은 이미 없어서 뺐습니다.");
        let none = BulkOutcome { failed: 2, error: Some("휴지통이 없습니다".into()), ..BulkOutcome::default() };
        assert_eq!(report(none, 0).unwrap_err(), "하지 못했습니다. 휴지통이 없습니다");
        let some = BulkOutcome { done: 1, failed: 1, error: Some("없는 메일".into()), ..BulkOutcome::default() };
        assert!(report(some, 0).unwrap().contains("1통은 하지 못했습니다"));
    }

    #[test]
    fn a_request_payload_reads_whatever_fields_it_has() {
        let p: Payload = serde_json::from_str(r#"{"ids":[3,4],"folderId":9}"#).unwrap();
        assert_eq!((p.ids, p.folder_id, p.read), (vec![3, 4], Some(9), None));
        let p: Payload = serde_json::from_str(r#"{"to":["a@b.c"],"cc":[],"subject":"s","body":"b","replyTo":null}"#).unwrap();
        assert_eq!((p.to, p.subject.as_str(), p.reply_to), (vec!["a@b.c".to_string()], "s", None));
    }
}
