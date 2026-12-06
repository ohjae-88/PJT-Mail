//! 편의 기능을 앱에 잇는 자리: 나중에 다시 보기, 템플릿, 보낼 편지함(예약 발송·발송 취소),
//! 백업·내보내기, 자연어 검색.

use std::path::{Path, PathBuf};
use std::time::Duration;

use mail_agent::search::{self, Filters};
use mail_core::model::{FolderId, MessageId, OutboxItem, Template};
use mail_core::store::Store;
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::{agent, files, now_secs, text, AppState, CmdResult, MailEvent, SendInput};

/// "보내기"를 누른 뒤 실제로 나가기까지 기다리는 시간(초). 그 사이에 취소할 수 있다.
const UNDO_SECS: i64 = 10;

// ───────── 나중에 다시 보기 ─────────

/// 고른 메일을 `until`(unix 초)까지 목록에서 숨긴다. 이 PC에만 적고 서버의 메일은 그대로 둔다.
#[tauri::command]
pub fn snooze(state: State<'_, AppState>, ids: Vec<MessageId>, until: i64) -> CmdResult<u32> {
    if until <= now_secs() {
        return Err("다시 볼 시각은 지금보다 뒤여야 합니다.".into());
    }
    let mut count = 0;
    for id in ids {
        if let Some(mail) = state.store.mail_facts(id).map_err(text)? {
            state.store.set_snooze(mail.account_id, &mail.msg_key, until).map_err(text)?;
            count += 1;
        }
    }
    Ok(count)
}

#[tauri::command]
pub fn unsnooze(state: State<'_, AppState>, ids: Vec<MessageId>) -> CmdResult<()> {
    for id in ids {
        if let Some(mail) = state.store.mail_facts(id).map_err(text)? {
            state.store.clear_snooze(mail.account_id, &mail.msg_key).map_err(text)?;
        }
    }
    Ok(())
}

/// 다시 볼 때가 된 메일을 열었으면 미룸 표시를 지운다.
pub fn seen_again(state: &AppState, id: MessageId) {
    let due = state.store.get_message(id).ok().flatten().and_then(|m| m.summary.snooze_until).is_some_and(|until| until <= now_secs());
    if due {
        if let Ok(Some(mail)) = state.store.mail_facts(id) {
            let _ = state.store.clear_snooze(mail.account_id, &mail.msg_key);
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    /// 미뤄 둔 메일 수
    snoozed: u32,
    /// 보낼 편지함에 있는 메일 수
    outbox: u32,
    /// 채팅 AI가 올려 승인을 기다리는 요청 수
    approvals: u32,
    /// 채팅 AI 연결(MCP)을 켰는가
    mcp_on: bool,
}

#[tauri::command]
pub fn side_counts(state: State<'_, AppState>) -> CmdResult<Counts> {
    Ok(Counts {
        snoozed: state.store.snoozed_count(now_secs()).map_err(text)?,
        outbox: state.store.list_outbox().map_err(text)?.len() as u32,
        approvals: state.store.pending_mcp_count().map_err(text)?,
        mcp_on: state.store.setting(mail_mcp::KEY_ENABLED).map_err(text)?.as_deref() == Some("1"),
    })
}

// ───────── 템플릿 ─────────

#[tauri::command]
pub fn list_templates(state: State<'_, AppState>) -> CmdResult<Vec<Template>> {
    state.store.list_templates().map_err(text)
}

#[tauri::command]
pub fn save_template(state: State<'_, AppState>, template: Template) -> CmdResult<Template> {
    if template.name.trim().is_empty() {
        return Err("템플릿 이름을 넣어 주세요.".into());
    }
    if template.html.len() > 200_000 {
        return Err("템플릿이 너무 깁니다.".into());
    }
    state.store.save_template(&template, now_secs()).map_err(text)
}

#[tauri::command]
pub fn delete_template(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.store.delete_template(id).map_err(text)
}

// ───────── 보낼 편지함 ─────────

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Queued {
    id: i64,
    send_at: i64,
    /// 예약한 메일인가 (아니면 곧 나가는 메일)
    scheduled: bool,
    subject: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OutboxEvent {
    /// 방금 보낸 메일의 제목
    sent: Option<String>,
    /// 보내지 못한 까닭
    failed: Option<String>,
    /// 방금 보낼 편지함에 넣은 메일 (쓰기 창이 별도 창이어도 본 창이 "보내기 취소"를 보여 줄 수 있게)
    queued: Option<Queued>,
}

/// 메일을 보낼 편지함에 넣는다. 사용자가 "보내기"를 눌렀을 때만 불린다(AI는 보내지 않는다).
/// `send_at`이 없으면 곧(취소할 시간을 두고) 나가고, 있으면 그 시각에 나간다.
#[tauri::command]
pub fn queue_mail(app: AppHandle, state: State<'_, AppState>, input: SendInput, draft_json: String, send_at: Option<i64>) -> CmdResult<Queued> {
    enqueue(&app, &state, input, draft_json, send_at)
}

/// 보낼 편지함에 넣는다. 부르는 곳은 둘뿐이다: 사용자의 "보내기", 사용자가 승인한 채팅 AI의 보내기 요청.
pub fn enqueue(app: &AppHandle, state: &AppState, input: SendInput, draft_json: String, send_at: Option<i64>) -> CmdResult<Queued> {
    let now = now_secs();
    state.store.get_account(input.account_id).map_err(text)?.ok_or("보내는 계정을 찾을 수 없습니다.")?;
    if input.to.is_empty() && input.cc.is_empty() && input.bcc.is_empty() {
        return Err("받는 사람을 넣어 주세요.".into());
    }
    if send_at.is_some_and(|at| at > now + 366 * 86_400) {
        return Err("예약은 1년 안으로 해 주세요.".into());
    }
    let scheduled = send_at.is_some_and(|at| at > now + UNDO_SECS);
    let send_at = send_at.filter(|_| scheduled).unwrap_or(now + UNDO_SECS);
    let recipients = input.to.iter().chain(&input.cc).chain(&input.bcc).map(|a| a.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| a.email.clone())).collect::<Vec<_>>().join(", ");
    let json = serde_json::to_string(&input).map_err(text)?;
    let id = state.store.push_outbox(input.account_id, send_at, &input.subject, &recipients, &json, &draft_json, now).map_err(text)?;
    let queued = Queued { id, send_at, scheduled, subject: input.subject };
    let _ = app.emit("outbox-changed", OutboxEvent { sent: None, failed: None, queued: Some(queued.clone()) });
    Ok(queued)
}

#[tauri::command]
pub fn list_outbox(state: State<'_, AppState>) -> CmdResult<Vec<OutboxItem>> {
    state.store.list_outbox().map_err(text)
}

/// 보내기를 취소한다. 아직 나가지 않았으면 쓰던 내용을 돌려준다(쓰기 창에 되살린다).
/// 이미 나가는 중이면 취소할 수 없다.
#[tauri::command]
pub fn cancel_outbox(state: State<'_, AppState>, id: i64) -> CmdResult<String> {
    state.store.remove_outbox(id).map_err(text)?.ok_or_else(|| "이미 보냈거나 보내는 중이라 취소할 수 없습니다.".to_string())
}

/// 실패했거나 때를 놓친 메일, 예약한 메일을 지금 보낸다.
#[tauri::command]
pub fn send_outbox_now(state: State<'_, AppState>, id: i64) -> CmdResult<()> {
    state.store.release_outbox(id, now_secs()).map_err(text)
}

/// 보낼 때가 된 메일을 보낸다.
async fn flush_outbox(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(due) = state.store.take_due_outbox(now_secs()) else { return };
    for (id, json) in due {
        let result = match serde_json::from_str::<SendInput>(&json) {
            Ok(input) => {
                let subject = input.subject.clone();
                crate::deliver(&state, input).await.map(|()| subject)
            }
            Err(e) => Err(format!("보낼 내용을 읽지 못했습니다: {e}")),
        };
        let event = match result {
            Ok(subject) => {
                let _ = state.store.finish_outbox(id);
                OutboxEvent { sent: Some(subject), failed: None, queued: None }
            }
            Err(error) => {
                let _ = state.store.fail_outbox(id, &error);
                use tauri_plugin_notification::NotificationExt;
                let _ = app.notification().builder().title("메일을 보내지 못했습니다").body(&error).show();
                OutboxEvent { sent: None, failed: Some(error), queued: None }
            }
        };
        let _ = app.emit("outbox-changed", event);
    }
}

/// 다시 볼 때가 된 메일을 알린다.
fn wake_snoozed(app: &AppHandle) {
    let state = app.state::<AppState>();
    let Ok(due) = state.store.take_due_snoozes(now_secs()) else { return };
    for (account_id, sender, subject) in &due {
        use tauri_plugin_notification::NotificationExt;
        let _ = app.notification().builder().title("다시 볼 메일").body(format!("{sender}\n{subject}")).show();
        let _ = app.emit("mail-changed", MailEvent { account_id: *account_id, new_count: 0 });
    }
}

/// 앱이 켜져 있는 동안 도는 시계: 보낼 편지함과 다시 볼 메일을 살핀다.
pub async fn run_clock(app: AppHandle) {
    // 앱이 꺼져 있던 동안 때를 놓친 메일은 혼자 보내지 않는다. 보낼 편지함에서 물어본다.
    let _ = app.state::<AppState>().store.hold_overdue_outbox(now_secs());
    let mut tick = 0u32;
    // 채팅 AI가 올린 승인 요청 수 (늘면 알린다)
    let mut pending_requests = app.state::<AppState>().store.pending_mcp_count().unwrap_or(0);
    loop {
        flush_outbox(&app).await;
        if tick % 15 == 0 {
            wake_snoozed(&app);
        }
        if tick % 3 == 0 {
            crate::mcp::watch(&app, &mut pending_requests);
        }
        tick = tick.wrapping_add(1);
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

// ───────── 백업 · 내보내기 ─────────

const RESTORE_NAME: &str = "mail.restore.sqlite";

/// 2026-12-07 15:30:00(UTC)을 "20261207-153000"으로.
fn stamp(unix_secs: i64) -> String {
    let month = agent::month_of(unix_secs); // "2026-12"
    let days = unix_secs.div_euclid(86_400);
    // 그달 1일까지의 날 수를 빼서 날짜를 얻는다.
    let mut first = days;
    while agent::month_of((first - 1) * 86_400) == month {
        first -= 1;
    }
    let secs = unix_secs.rem_euclid(86_400);
    format!("{}{:02}-{:02}{:02}{:02}", month.replace('-', ""), days - first + 1, secs / 3600, secs % 3600 / 60, secs % 60)
}

fn backup_dir(app: &AppHandle) -> CmdResult<PathBuf> {
    Ok(app.path().document_dir().map_err(text)?.join("PJT-Email 백업"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFile {
    name: String,
    path: String,
    size: u64,
    /// 만든 때 (unix 초)
    modified: i64,
}

/// 앱 자료(메일·주소록·서명·설정)의 사본을 문서 폴더에 만든다. 비밀번호·API 키는 Keychain에 있어 들어가지 않는다.
#[tauri::command]
pub fn backup_now(app: AppHandle, state: State<'_, AppState>) -> CmdResult<String> {
    let dir = backup_dir(&app)?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("백업 폴더를 만들지 못했습니다: {e}"))?;
    let path = files::free_path(&dir, &format!("mail-{}.sqlite", stamp(now_secs())));
    state.store.backup_to(&path).map_err(text)?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
pub fn list_backups(app: AppHandle) -> CmdResult<Vec<BackupFile>> {
    let dir = backup_dir(&app)?;
    let mut found: Vec<BackupFile> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "sqlite"))
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
            Some(BackupFile { name: entry.file_name().to_string_lossy().into_owned(), path: entry.path().to_string_lossy().into_owned(), size: meta.len(), modified })
        })
        .collect();
    found.sort_by(|a, b| b.modified.cmp(&a.modified));
    Ok(found)
}

/// 백업 사본으로 되돌릴 준비를 한다. 실제로 바꾸는 것은 앱을 다시 켤 때다(쓰는 중인 자료를 바꿔치지 않는다).
/// 백업 폴더 안의 파일만 받는다.
#[tauri::command]
pub fn restore_backup(app: AppHandle, name: String) -> CmdResult<()> {
    if name.contains(['/', '\\']) || !name.ends_with(".sqlite") {
        return Err("백업 파일 이름을 확인하세요.".into());
    }
    let source = backup_dir(&app)?.join(&name);
    Store::check_backup(&source).map_err(text)?;
    let target = crate::data_dir(&app).map_err(text)?.join(RESTORE_NAME);
    std::fs::copy(&source, &target).map_err(|e| format!("백업 파일을 가져오지 못했습니다: {e}"))?;
    Ok(())
}

/// 되돌리기를 마치려고 앱을 다시 켠다.
#[tauri::command]
pub fn restart_app(app: AppHandle) {
    app.restart();
}

/// 앱을 켤 때: 되돌릴 사본이 준비되어 있으면 저장소를 열기 전에 바꿔 넣는다. 지금 것은 따로 남긴다.
pub fn apply_restore(dir: &Path) {
    let restore = dir.join(RESTORE_NAME);
    if !restore.is_file() || Store::check_backup(&restore).is_err() {
        let _ = std::fs::remove_file(&restore);
        return;
    }
    let live = dir.join("mail.sqlite");
    if live.exists() && std::fs::rename(&live, dir.join("mail.before-restore.sqlite")).is_err() {
        return;
    }
    for side in ["mail.sqlite-wal", "mail.sqlite-shm"] {
        let _ = std::fs::remove_file(dir.join(side));
    }
    let _ = std::fs::rename(&restore, &live);
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportProgress {
    done: u32,
    total: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exported {
    path: String,
    count: u32,
    /// 서버에서 받지 못한 수
    missing: u32,
}

/// mbox 파일에 넣을 한 통: "From " 줄을 앞에 붙이고, 본문 안의 "From " 줄은 ">From "으로 바꾼다.
fn mbox_entry(raw: &[u8]) -> Vec<u8> {
    let mut out = b"From MAILER-DAEMON Thu Jan  1 00:00:00 1970\n".to_vec();
    for line in raw.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.starts_with(b"From ") || (line.starts_with(b">") && line.iter().skip_while(|b| **b == b'>').copied().take(5).eq(*b"From ")) {
            out.push(b'>');
        }
        out.extend_from_slice(line);
        out.push(b'\n');
    }
    if !out.ends_with(b"\n\n") {
        out.push(b'\n');
    }
    out
}

/// 원문에서 제목을 읽어 파일 이름으로 쓸 글을 만든다.
fn subject_of(raw: &[u8]) -> String {
    let subject = mail_sync::parse::parse_header(raw).subject;
    let name: String = files::safe_name(subject.trim()).chars().take(60).collect();
    if name.is_empty() { "제목 없음".into() } else { name }
}

/// 폴더의 메일을 원문 그대로 내보낸다: `.eml` 파일 묶음(폴더) 또는 `mbox` 파일 하나. 문서 폴더에 만든다.
#[tauri::command]
pub async fn export_folder(app: AppHandle, state: State<'_, AppState>, folder_id: FolderId, format: String) -> CmdResult<Exported> {
    use std::io::Write;
    let folder = state.store.get_folder(folder_id).map_err(text)?.ok_or("폴더를 찾을 수 없습니다.")?;
    let account = state.store.get_account(folder.account_id).map_err(text)?.ok_or("계정을 찾을 수 없습니다.")?;
    let base = app.path().document_dir().map_err(text)?.join("PJT-Email 내보내기");
    std::fs::create_dir_all(&base).map_err(|e| format!("내보낼 폴더를 만들지 못했습니다: {e}"))?;
    let label = files::safe_name(&format!("{}-{}-{}", account.label, folder.path.replace(['/', '.'], "_"), stamp(now_secs())));
    let progress = app.clone();
    let report = move |done: u32, total: u32| {
        if done % 10 == 0 || done == total {
            let _ = progress.emit("export-progress", ExportProgress { done, total });
        }
    };
    let (path, sink): (PathBuf, Box<dyn FnMut(u32, u32, Vec<u8>) -> bool + Send>) = match format.as_str() {
        "mbox" => {
            let path = files::free_path(&base, &format!("{label}.mbox"));
            let mut file = std::fs::File::create(&path).map_err(|e| format!("파일을 만들지 못했습니다: {e}"))?;
            (path, Box::new(move |done, total, raw| {
                report(done, total);
                file.write_all(&mbox_entry(&raw)).is_ok()
            }))
        }
        "eml" => {
            let dir = files::free_path(&base, &label);
            std::fs::create_dir_all(&dir).map_err(|e| format!("폴더를 만들지 못했습니다: {e}"))?;
            let into = dir.clone();
            (dir, Box::new(move |done, total, raw| {
                report(done, total);
                std::fs::write(into.join(format!("{done:05}-{}.eml", subject_of(&raw))), raw).is_ok()
            }))
        }
        _ => return Err("내보낼 모양을 확인하세요.".into()),
    };
    let (count, missing) = state.engine.export_folder(folder_id, sink).await.map_err(text)?;
    Ok(Exported { path: path.to_string_lossy().into_owned(), count, missing })
}

// ───────── 자연어 검색 ─────────

/// 검색 말을 검색 조건으로 바꾼다. 외부 AI로 가는 것은 검색 말 한 줄과 오늘 날짜뿐이다(메일은 가지 않는다).
#[tauri::command]
pub async fn nl_search(state: State<'_, AppState>, text: String, today: String) -> CmdResult<Filters> {
    let line = mail_agent::provider::one_line(&text, 200);
    if line.is_empty() {
        return Err("찾을 말을 넣어 주세요.".into());
    }
    if !search::is_date(&today) {
        return Err("오늘 날짜를 읽지 못했습니다.".into());
    }
    agent::may_ask(&state)?;
    let client = agent::client(&state).ok_or("AI 서비스가 준비되지 않았습니다.")?;
    let (filters, usage) = search::understand(&client, &line, &today).await;
    agent::record_usage(&state, client.provider(), usage);
    filters.map_err(|e| {
        agent::note_error(&state, &e);
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stamps_are_dates() {
        assert_eq!(stamp(0), "19700101-000000");
        assert!(stamp(1_796_571_000).starts_with("202612"));
        assert_eq!(stamp(951_782_400 + 3_661), "20000229-010101");
    }

    #[test]
    fn mbox_entries_are_separated_and_escaped() {
        let entry = mbox_entry(b"Subject: hi\r\n\r\nFrom here on\r\n>From there\r\nbye");
        let text = String::from_utf8(entry).unwrap();
        assert!(text.starts_with("From MAILER-DAEMON "));
        assert!(text.contains("\n>From here on\n>>From there\nbye\n\n"));
        assert_eq!(text.matches("\nFrom ").count(), 0, "본문의 From 줄이 다음 메일의 시작으로 읽히면 안 된다");
    }

    #[test]
    fn a_prepared_restore_replaces_the_store_on_start() {
        let dir = std::env::temp_dir().join(format!("pjt-email-restore-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let live = dir.join("mail.sqlite");
        let store = Store::open(&live).unwrap();
        store.set_setting("mark", "old").unwrap();
        let copy = dir.join("copy.sqlite");
        store.backup_to(&copy).unwrap();
        store.set_setting("mark", "new").unwrap();
        drop(store);
        // 준비된 사본이 없으면 그대로다.
        apply_restore(&dir);
        assert_eq!(Store::open(&live).unwrap().setting("mark").unwrap().as_deref(), Some("new"));
        // 엉뚱한 파일은 버린다.
        std::fs::write(dir.join(RESTORE_NAME), b"not a database").unwrap();
        apply_restore(&dir);
        assert!(!dir.join(RESTORE_NAME).exists());
        assert_eq!(Store::open(&live).unwrap().setting("mark").unwrap().as_deref(), Some("new"));
        // 사본을 준비해 두면 켤 때 바뀌고, 그 전 것은 따로 남는다.
        std::fs::copy(&copy, dir.join(RESTORE_NAME)).unwrap();
        apply_restore(&dir);
        assert_eq!(Store::open(&live).unwrap().setting("mark").unwrap().as_deref(), Some("old"));
        assert_eq!(Store::open(&dir.join("mail.before-restore.sqlite")).unwrap().setting("mark").unwrap().as_deref(), Some("new"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
