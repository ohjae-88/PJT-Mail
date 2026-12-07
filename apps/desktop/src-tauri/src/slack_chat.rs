//! Slack 채팅으로 메일 찾기를 앱에 잇는 자리: 설정, 연결을 이어 두는 일, 요청에 답하기.
//!
//! 기본은 꺼져 있다. 켜고, 토큰 두 개와 내 Slack 멤버 ID를 넣고, 답할 계정을 골라야 동작한다.
//! **정해 둔 멤버 ID가 보낸 1:1 메시지에만 답한다.** 하는 일은 찾기와 읽기뿐이고 메일을 바꾸지 않는다
//! (읽음 표시도 하지 않는다). 외부 AI로 가는 것은 사용자가 Slack에 쓴 요청 한 줄과 오늘 날짜뿐이며
//! 메일 내용은 AI로 가지 않는다. 답으로 Slack에 가는 메일 내용은 사용자가 고른 계정의 것만이다.
//! 토큰은 OS 보안 저장소에만 둔다.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use mail_agent::search::{self, Filters};
use mail_agent::slack_chat::{self as wire, Dm, Request, Row, Slack};
use mail_core::model::{AccountId, FolderRole, ListQuery, MessageId, MessageSummary};
use mail_core::platform::{CredentialStore, SecretKind};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State};
use tokio::sync::Notify;

use crate::{agent, now_secs, text, AppState, CmdResult};

const KEY: &str = "slack.chat";
/// 화면이 알려 준 이 컴퓨터의 시간대(UTC보다 몇 분 빠른가). 원격 알림과 같은 값을 쓴다.
const KEY_ZONE: &str = "app.zone_minutes";
const DEFAULT_ZONE: i64 = 9 * 60;
/// 한 번에 답하는 메일 수.
const MAX_ROWS: usize = 8;
/// 읽기로 답하는 본문 글자 수.
const BODY_CHARS: usize = 1500;
/// 1분에 받는 요청 수 (넘으면 잠시 뒤에 하라고 답한다).
const PER_MINUTE: usize = 12;
/// 다시 잇기까지 기다리는 시간(초). 차례로 늘어난다.
const BACKOFF: [u64; 4] = [5, 15, 60, 300];

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    enabled: bool,
    /// 답해도 되는 사람의 Slack 멤버 ID (U…). 비어 있으면 누구에게도 메일을 답하지 않는다
    user_id: String,
    /// 찾고 읽어도 되는 계정
    accounts: Vec<AccountId>,
    /// "N번 읽어줘"에 본문을 답한다. 끄면 목록과 요약까지만 답한다
    body: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(flatten)]
    settings: Settings,
    /// 토큰을 넣어 두었는가 (토큰 자체는 화면으로 보내지 않는다)
    bot_set: bool,
    app_set: bool,
    /// 지금 연결 상태 (화면에 그대로 보인다)
    link: String,
    connected: bool,
}

/// 연결을 이어 두는 일과 화면이 함께 보는 것.
#[derive(Default)]
struct Link {
    /// 설정이 바뀌었다 (연결을 새로 맺는다)
    changed: Notify,
    status: Mutex<(bool, String)>,
    /// 사람마다 방금 찾은 목록 ("2번 읽어줘"가 가리키는 것)
    last: Mutex<HashMap<String, Vec<MessageId>>>,
    /// 최근 요청 시각 (요청 수 제한)
    recent: Mutex<Vec<i64>>,
}

fn link() -> &'static Link {
    static LINK: OnceLock<Link> = OnceLock::new();
    LINK.get_or_init(Link::default)
}

fn set_status(connected: bool, text: impl Into<String>) {
    *link().status.lock().unwrap_or_else(|e| e.into_inner()) = (connected, text.into());
}

fn settings(state: &AppState) -> Settings {
    state.store.setting(KEY).ok().flatten().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or(Settings { body: true, ..Settings::default() })
}

fn secret(state: &AppState, name: &'static str) -> Option<String> {
    state.credentials.get(SecretKind::RemoteNotify(name)).ok().flatten().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

fn token_slot(name: &str) -> CmdResult<(&'static str, &'static str)> {
    match name {
        "bot" => Ok(("slack-bot", wire::BOT_PREFIX)),
        "app" => Ok(("slack-app", wire::APP_PREFIX)),
        _ => Err("모르는 토큰입니다.".into()),
    }
}

// ───────── 날짜 ─────────

fn zone_minutes(state: &AppState) -> i64 {
    state.store.setting(KEY_ZONE).ok().flatten().and_then(|v| v.parse::<i64>().ok()).unwrap_or(DEFAULT_ZONE)
}

/// 1970-01-01부터의 날 수 → (해, 달, 날).
fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = ((doy - (153 * mp + 2) / 5 + 1) as u32, if mp < 10 { mp + 3 } else { mp - 9 } as u32);
    (yoe + era * 400 + i64::from(month <= 2), month, day)
}

/// (해, 달, 날) → 1970-01-01부터의 날 수.
fn days_of(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// 그 시각의 이 컴퓨터 날짜 "YYYY-MM-DD".
fn local_date(unix: i64, zone: i64) -> String {
    let (y, m, d) = civil((unix + zone * 60).div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// 목록에 적는 때 "MM-DD HH:MM" (올해가 아니면 해도 적는다).
fn local_stamp(unix: i64, zone: i64, now: i64) -> String {
    let local = unix + zone * 60;
    let (y, m, d) = civil(local.div_euclid(86_400));
    let minutes = local.rem_euclid(86_400) / 60;
    let this_year = civil((now + zone * 60).div_euclid(86_400)).0;
    let year = if y == this_year { String::new() } else { format!("{y:04}-") };
    format!("{year}{m:02}-{d:02} {:02}:{:02}", minutes / 60, minutes % 60)
}

/// "YYYY-MM-DD"의 이 컴퓨터 자정(unix 초). `next_day`면 그 다음 날 자정.
fn day_start(date: &str, zone: i64, next_day: bool) -> Option<i64> {
    if !search::is_date(date) {
        return None;
    }
    let (y, m, d) = (date[0..4].parse().ok()?, date[5..7].parse().ok()?, date[8..10].parse().ok()?);
    Some((days_of(y, m, d) + i64::from(next_day)) * 86_400 - zone * 60)
}

// ───────── 찾기·읽기 ─────────

fn sender_of(m: &MessageSummary) -> String {
    m.from.as_ref().map(|a| a.name.clone().filter(|n| !n.trim().is_empty()).unwrap_or_else(|| a.email.clone())).unwrap_or_else(|| "(보낸 사람 없음)".into())
}

/// 조건에 맞는 메일을 고른 계정에서 찾는다 (최근 것부터). 휴지통·스팸·격리함은 뺀다.
fn find(state: &AppState, accounts: &[AccountId], f: &Filters, zone: i64) -> Result<Vec<MessageSummary>, String> {
    let mut found = Vec::new();
    for account_id in accounts {
        let query = ListQuery {
            account_id: Some(*account_id),
            all_folders: true,
            limit: (MAX_ROWS * 3) as u32,
            search: Some(f.words.trim().to_string()).filter(|w| !w.is_empty()),
            sender: f.sender.clone(),
            category: f.category,
            unread_only: f.unread_only,
            has_attachments: f.has_attachments,
            date_from: f.date_from.as_deref().and_then(|d| day_start(d, zone, false)),
            date_to: f.date_to.as_deref().and_then(|d| day_start(d, zone, true)),
            ..ListQuery::default()
        };
        found.extend(state.store.list_messages(&query).map_err(text)?);
    }
    found.retain(|m| !matches!(m.folder_role, FolderRole::Trash | FolderRole::Spam | FolderRole::Quarantine | FolderRole::Drafts));
    found.sort_by_key(|m| std::cmp::Reverse(m.date));
    // 같은 메일이 여러 폴더에 있으면 한 번만 보여 준다.
    let mut seen = Vec::new();
    found.retain(|m| {
        let key = (m.account_id, m.date, m.subject.clone());
        !seen.contains(&key) && {
            seen.push(key);
            true
        }
    });
    Ok(found)
}

/// 요청 한 줄을 검색 조건으로 바꾼다. 외부 AI를 쓸 수 있으면 묻고(요청 한 줄과 오늘 날짜만 간다),
/// 못 쓰거나 실패하면 낱말로 찾는다.
async fn understand(state: &AppState, line: &str, zone: i64) -> Filters {
    let plain = || Filters {
        words: wire::plain_words(line).chars().take(60).collect(),
        sender: None,
        category: None,
        has_attachments: false,
        unread_only: false,
        date_from: None,
        date_to: None,
    };
    if agent::may_ask(state).is_err() {
        return plain();
    }
    let Some(client) = agent::client(state) else { return plain() };
    let (filters, usage) = search::understand(&client, line, &local_date(now_secs(), zone)).await;
    agent::record_usage(state, client.provider(), usage);
    filters.unwrap_or_else(|_| plain())
}

fn too_many() -> bool {
    let now = now_secs();
    let mut recent = link().recent.lock().unwrap_or_else(|e| e.into_inner());
    recent.retain(|t| now - *t < 60);
    if recent.len() >= PER_MINUTE {
        return true;
    }
    recent.push(now);
    false
}

/// 메시지 한 건에 답한다. `None`이면 답하지 않는다.
async fn answer(state: &AppState, dm: Dm) -> Option<String> {
    // 설정은 메시지마다 다시 읽는다 (끄거나 사람을 바꾸면 바로 따른다).
    let s = settings(state);
    if !s.enabled {
        return None;
    }
    if s.user_id.trim().is_empty() {
        // 주인이 정해지기 전에는 메일에 대해 아무것도 답하지 않는다. 넣을 값만 알려 준다.
        return Some(format!("아직 답할 사람이 정해지지 않았습니다. PJT Email 설정의 \"내 Slack 멤버 ID\"에 {} 을(를) 넣으면 이 대화에서 메일을 찾을 수 있습니다.", dm.user));
    }
    if dm.user != s.user_id.trim() {
        return None;
    }
    if too_many() {
        return Some("요청이 너무 잦습니다. 잠시 뒤에 다시 말해 주세요.".into());
    }
    if s.accounts.is_empty() {
        return Some("찾을 계정이 없습니다. PJT Email 설정에서 Slack으로 찾을 계정을 골라 주세요.".into());
    }
    let zone = zone_minutes(state);
    let now = now_secs();
    match wire::request(&dm.text) {
        Request::Help => Some(wire::HELP.to_string()),
        Request::Search(line) => {
            let line = mail_agent::provider::one_line(&line, 200);
            let filters = understand(state, &line, zone).await;
            let found = match find(state, &s.accounts, &filters, zone) {
                Ok(found) => found,
                Err(e) => return Some(format!("찾지 못했습니다: {e}")),
            };
            let more = found.len() > MAX_ROWS;
            let shown: Vec<MessageSummary> = found.into_iter().take(MAX_ROWS).collect();
            link().last.lock().unwrap_or_else(|e| e.into_inner()).insert(dm.user.clone(), shown.iter().map(|m| m.id).collect());
            let stamps: Vec<String> = shown.iter().map(|m| local_stamp(m.date, zone, now)).collect();
            let senders: Vec<String> = shown.iter().map(sender_of).collect();
            let rows: Vec<Row<'_>> = shown
                .iter()
                .enumerate()
                .map(|(i, m)| Row {
                    date: &stamps[i],
                    sender: &senders[i],
                    subject: &m.subject,
                    summary: m.classification.as_ref().map(|c| c.summary.as_str()).unwrap_or_default(),
                    has_attachments: m.has_attachments,
                })
                .collect();
            Some(wire::list_reply(&format!("\"{}\"", mail_agent::provider::one_line(&line, 40)), &rows, more))
        }
        Request::Read(n) => {
            if !s.body {
                return Some("본문은 Slack으로 보내지 않도록 설정되어 있습니다. PC의 PJT Email에서 열어 주세요.".into());
            }
            let id = link().last.lock().unwrap_or_else(|e| e.into_inner()).get(&dm.user).and_then(|ids| ids.get(n - 1).copied());
            let Some(id) = id else {
                return Some(format!("{n}번 메일이 없습니다. 먼저 메일을 찾은 뒤 그 목록의 번호로 말해 주세요."));
            };
            // 저장해 둔 것만 읽는다. 서버에서 새로 받거나 읽음으로 바꾸지 않는다.
            let mail = state.store.get_message(id).ok().flatten().filter(|m| s.accounts.contains(&m.summary.account_id));
            let Some(mail) = mail else {
                return Some(format!("{n}번 메일을 찾지 못했습니다. 지워졌거나 옮겨졌을 수 있습니다. 다시 찾아 주세요."));
            };
            let body = match (mail.body_text.as_deref().map(str::trim).filter(|t| !t.is_empty()), mail.body_html.as_deref()) {
                (Some(plain), _) => plain.to_string(),
                (None, Some(html)) => mail_mcp::plain_from_html(html),
                (None, None) if mail.body_fetched => mail.summary.snippet.clone(),
                (None, None) => format!("{}\n(본문을 아직 받아 두지 않았습니다. PC의 PJT Email에서 한 번 열면 여기서도 볼 수 있습니다.)", mail.summary.snippet),
            };
            let stamp = local_stamp(mail.summary.date, zone, now);
            let sender = mail.summary.from.as_ref().map(|a| match a.name.as_deref().filter(|n| !n.trim().is_empty()) {
                Some(name) => format!("{name} ({})", a.email),
                None => a.email.clone(),
            });
            let to = mail.to.iter().map(|a| a.email.as_str()).collect::<Vec<_>>().join(", ");
            let files: Vec<(&str, u64)> = mail.attachments.iter().map(|f| (f.name.as_str(), f.size)).collect();
            let row = Row {
                date: &stamp,
                sender: sender.as_deref().unwrap_or("(보낸 사람 없음)"),
                subject: &mail.summary.subject,
                summary: mail.summary.classification.as_ref().map(|c| c.summary.as_str()).unwrap_or_default(),
                has_attachments: mail.summary.has_attachments,
            };
            Some(wire::mail_reply(&row, &to, &body, BODY_CHARS, &files))
        }
    }
}

// ───────── 연결을 이어 두기 ─────────

/// 앱이 켜져 있는 동안 돈다. 켜져 있고 토큰이 있으면 연결을 맺어 두고, 끊기면 다시 잇는다.
pub async fn run(app: AppHandle) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let state: &AppState = &state;
    let slack = Slack::new();
    let mut failures = 0usize;
    loop {
        let s = settings(state);
        let tokens = secret(state, "slack-app").zip(secret(state, "slack-bot"));
        let Some((app_token, bot_token)) = tokens.filter(|_| s.enabled) else {
            set_status(false, if s.enabled { "토큰 두 개를 넣어 주세요." } else { "꺼져 있습니다." });
            failures = 0;
            link().changed.notified().await;
            continue;
        };
        set_status(false, "연결하는 중…");
        let served = tokio::select! {
            result = slack.serve(&app_token, &bot_token, || set_status(true, "연결되어 있습니다."), |dm| answer(state, dm)) => Some(result),
            // 설정이나 토큰이 바뀌면 지금 연결을 놓고 새로 맺는다.
            _ = link().changed.notified() => None,
        };
        let wait = match served {
            None => continue,
            // Slack이 연결을 바꾸자고 한 것은 고장이 아니다. 바로 다시 잇는다.
            Some(Ok(())) => {
                failures = 0;
                1
            }
            Some(Err(e)) => {
                set_status(false, e.to_string());
                let wait = BACKOFF[failures.min(BACKOFF.len() - 1)];
                failures += 1;
                wait
            }
        };
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(wait)) => {}
            _ = link().changed.notified() => { failures = 0; }
        }
    }
}

// ───────── 설정 화면 ─────────

#[tauri::command]
pub fn slack_chat_status(state: State<'_, AppState>) -> Status {
    let (connected, text) = link().status.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Status { settings: settings(&state), bot_set: secret(&state, "slack-bot").is_some(), app_set: secret(&state, "slack-app").is_some(), link: text, connected }
}

#[tauri::command]
pub fn slack_chat_save(state: State<'_, AppState>, settings: Settings) -> CmdResult<()> {
    let mut s = settings;
    s.user_id = s.user_id.trim().to_uppercase();
    if !s.user_id.is_empty() && !(s.user_id.len() >= 6 && s.user_id.starts_with(['U', 'W']) && s.user_id.chars().all(|c| c.is_ascii_alphanumeric())) {
        return Err("Slack 멤버 ID는 U로 시작하는 영문자·숫자입니다(예: U01ABCD2EFG). Slack 프로필의 \"멤버 ID 복사\"로 얻습니다.".into());
    }
    state.store.set_setting(KEY, &serde_json::to_string(&s).map_err(text)?).map_err(text)?;
    link().changed.notify_one();
    Ok(())
}

/// 봇 토큰("bot")·앱 수준 토큰("app")을 OS 보안 저장소에 넣는다. 빈 값이면 지운다.
#[tauri::command]
pub fn slack_chat_set_secret(state: State<'_, AppState>, which: String, value: String) -> CmdResult<()> {
    let (name, prefix) = token_slot(&which)?;
    let value = value.trim();
    let done = if value.is_empty() {
        state.credentials.delete(SecretKind::RemoteNotify(name)).map_err(text)
    } else if !value.starts_with(prefix) || value.contains(char::is_whitespace) {
        return Err(format!("이 칸에는 {prefix} 로 시작하는 토큰을 넣습니다."));
    } else {
        state.credentials.set(SecretKind::RemoteNotify(name), value).map_err(text)
    };
    link().changed.notify_one();
    done
}

/// 토큰 두 개가 맞는지 Slack에 물어 본다 (메일은 보내지 않는다).
#[tauri::command]
pub async fn slack_chat_test(state: State<'_, AppState>) -> CmdResult<String> {
    let bot = secret(&state, "slack-bot").ok_or("봇 토큰을 넣어 주세요.")?;
    let app = secret(&state, "slack-app").ok_or("앱 수준 토큰을 넣어 주세요.")?;
    let slack = Slack::new();
    let team = slack.who(&bot).await.map_err(|e| format!("봇 토큰: {e}"))?;
    slack.socket_url(&app).await.map_err(|e| format!("앱 수준 토큰: {e}"))?;
    Ok(format!("토큰 두 개가 맞습니다{}. Slack에서 봇에게 \"도움말\"이라고 보내 보세요.", if team.is_empty() { String::new() } else { format!(" · 워크스페이스 {team}") }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_follow_the_computers_zone() {
        // 2026-12-07 00:30 KST = 2026-12-06 15:30 UTC
        let t = days_of(2026, 12, 6) * 86_400 + 15 * 3600 + 30 * 60;
        assert_eq!(local_date(t, 540), "2026-12-07");
        assert_eq!(local_date(t, 0), "2026-12-06");
        assert_eq!(local_stamp(t, 540, t), "12-07 00:30");
        assert_eq!(local_stamp(t - 400 * 86_400, 540, t), "2025-11-02 00:30");
        assert_eq!(civil(days_of(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(civil(0), (1970, 1, 1));
        // "12월 7일부터 7일까지"는 그날 자정부터 다음 날 자정 전까지다.
        let (from, to) = (day_start("2026-12-07", 540, false).unwrap(), day_start("2026-12-07", 540, true).unwrap());
        assert_eq!(to - from, 86_400);
        assert_eq!(local_stamp(from, 540, from), "12-07 00:00");
        assert_eq!(day_start("12월 7일", 540, false), None);
    }

    #[test]
    fn settings_start_off_with_nobody_allowed() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert!(!s.enabled && s.user_id.is_empty() && s.accounts.is_empty());
        assert_eq!(token_slot("bot").unwrap(), ("slack-bot", "xoxb-"));
        assert_eq!(token_slot("app").unwrap(), ("slack-app", "xapp-"));
        assert!(token_slot("webhook").is_err());
    }
}
