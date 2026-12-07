//! 원격 알림을 앱에 잇는 자리: 설정 읽기·쓰기, 보낼지 판단, 보내기.
//!
//! 기본은 꺼져 있다. 서비스를 켜고, 알릴 계정을 고르고, 주소·토큰을 넣어야만 나간다.
//! 기본으로 나가는 것은 "계정 이름 · 보낸 사람 · 제목" 한 줄이다. AI 요약·본문 앞부분·첨부 이름은
//! 사용자가 설정에서 켰을 때만 덧붙인다(본문은 기본 꺼짐). 주소·토큰은 OS 보안 저장소에만 둔다.

use mail_agent::remote::{self as wire, Notice, Remote};
use mail_core::model::{AccountId, MailFacts};
use mail_core::platform::{CredentialStore, SecretKind};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::{now_secs, text, AppState, CmdResult};

const KEY: &str = "remote.notify";
/// 화면이 알려 준 이 컴퓨터의 시간대(UTC보다 몇 분 빠른가). 방해 금지 시간을 재는 데 쓴다.
const KEY_ZONE: &str = "app.zone_minutes";
/// 화면이 알려 주기 전에는 한국 시간으로 본다.
const DEFAULT_ZONE: i64 = 9 * 60;
/// 한 번에 알리는 메일 수(메일이 몰려 와도 알림을 쏟아 내지 않는다).
const MAX_AT_ONCE: usize = 3;

#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    slack: bool,
    telegram: bool,
    /// Telegram 대화방 번호 (비밀 값이 아니다)
    chat_id: String,
    /// 알릴 계정. 고른 계정의 중요한 메일만 나간다
    accounts: Vec<AccountId>,
    quiet: bool,
    /// "22:00"
    quiet_from: String,
    quiet_to: String,
    /// 알림에 담을 것
    parts: Parts,
}

/// 알림에 담을 것. 기본은 계정 이름·보낸 사람·제목이고, 메일 내용(요약·본문·첨부 이름)은 꺼져 있다.
#[derive(Clone, Serialize, Deserialize, PartialEq, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Parts {
    account: bool,
    sender: bool,
    subject: bool,
    /// AI가 쓴 한 줄 요약
    summary: bool,
    /// 본문 앞부분
    body: bool,
    body_chars: usize,
    /// 첨부 파일의 이름과 크기 (파일은 보내지 않는다)
    attachments: bool,
}

impl Default for Parts {
    fn default() -> Self {
        Self { account: true, sender: true, subject: true, summary: false, body: false, body_chars: 200, attachments: false }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self { slack: false, telegram: false, chat_id: String::new(), accounts: Vec::new(), quiet: false, quiet_from: "22:00".into(), quiet_to: "07:00".into(), parts: Parts::default() }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(flatten)]
    settings: Settings,
    /// Slack 웹훅 주소를 넣어 두었는가 (주소 자체는 화면으로 보내지 않는다)
    slack_set: bool,
    telegram_set: bool,
}

fn settings(state: &AppState) -> Settings {
    state.store.setting(KEY).ok().flatten().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
}

fn secret(state: &AppState, channel: &'static str) -> Option<String> {
    state.credentials.get(SecretKind::RemoteNotify(channel)).ok().flatten().filter(|v| !v.trim().is_empty())
}

fn channel(name: &str) -> CmdResult<&'static str> {
    match name {
        "slack" => Ok("slack"),
        "telegram" => Ok("telegram"),
        _ => Err("모르는 알림 서비스입니다.".into()),
    }
}

/// 지금 이 컴퓨터 시각으로 자정부터 몇 분인가.
fn minute_of_day(state: &AppState, now: i64) -> u32 {
    let zone = state.store.setting(KEY_ZONE).ok().flatten().and_then(|v| v.parse::<i64>().ok()).unwrap_or(DEFAULT_ZONE);
    ((now + zone * 60).rem_euclid(86_400) / 60) as u32
}

/// 이 계정의 메일을 지금 원격으로 알려도 되는가.
fn should_send(s: &Settings, account_id: AccountId, minute: u32) -> bool {
    if !(s.slack || s.telegram) || !s.accounts.contains(&account_id) {
        return false;
    }
    if s.quiet {
        if let (Some(from), Some(to)) = (wire::parse_clock(&s.quiet_from), wire::parse_clock(&s.quiet_to)) {
            return !wire::is_quiet(minute, from, to);
        }
    }
    true
}

/// 켜 둔 서비스마다 한 줄을 보낸다. 서비스별 결과(이름, 실패한 까닭)를 돌려준다.
async fn send(state: &AppState, s: &Settings, text: &str) -> Vec<(&'static str, Result<(), String>)> {
    let remote = Remote::new();
    let mut results = Vec::new();
    if s.slack {
        let result = match secret(state, "slack") {
            Some(url) => remote.slack(&url, text).await.map_err(|e| e.to_string()),
            None => Err("Slack 웹훅 주소를 넣어 주세요.".to_string()),
        };
        results.push(("Slack", result));
    }
    if s.telegram {
        let result = match secret(state, "telegram") {
            Some(token) => remote.telegram(&token, &s.chat_id, text).await.map_err(|e| e.to_string()),
            None => Err("Telegram 봇 토큰을 넣어 주세요.".to_string()),
        };
        results.push(("Telegram", result));
    }
    results
}

/// 중요한 새 메일을 원격으로 알린다. 꺼져 있거나 방해 금지 시간이면 아무것도 하지 않는다.
/// 실패해도 메일 받기에는 영향이 없다(다음 메일 때 다시 시도한다).
pub async fn on_important(state: &AppState, account_id: AccountId, mails: &[&MailFacts]) {
    let s = settings(state);
    if mails.is_empty() || !should_send(&s, account_id, minute_of_day(state, now_secs())) {
        return;
    }
    let label = state.store.get_account(account_id).ok().flatten().map(|a| a.label).unwrap_or_default();
    let p = &s.parts;
    for mail in mails.iter().take(MAX_AT_ONCE) {
        let sender = mail.from.as_ref().map(|a| a.name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| a.email.clone())).unwrap_or_default();
        // 요약과 첨부 이름은 저장해 둔 것에서 읽는다 (고르지 않았으면 읽지 않는다).
        let full = (p.summary || p.attachments).then(|| state.store.get_message(mail.id).ok().flatten()).flatten();
        let summary = full.as_ref().and_then(|m| m.summary.classification.as_ref()).map(|c| c.summary.as_str());
        let text = wire::notice(&Notice {
            account: p.account.then_some(label.as_str()),
            sender: p.sender.then_some(sender.as_str()),
            subject: p.subject.then_some(mail.subject.as_str()),
            summary: summary.filter(|_| p.summary),
            body: p.body.then_some((mail.body.as_str(), p.body_chars)),
            attachments: full.iter().filter(|_| p.attachments).flat_map(|m| &m.attachments).map(|f| (f.name.as_str(), f.size)).collect(),
            has_attachments: p.attachments && mail.has_attachments,
        });
        let _ = send(state, &s, &text).await;
    }
    if mails.len() > MAX_AT_ONCE {
        let _ = send(state, &s, &format!("[{label}] 중요한 메일이 {}통 더 있습니다", mails.len() - MAX_AT_ONCE)).await;
    }
}

#[tauri::command]
pub fn remote_status(state: State<'_, AppState>) -> Status {
    Status { settings: settings(&state), slack_set: secret(&state, "slack").is_some(), telegram_set: secret(&state, "telegram").is_some() }
}

#[tauri::command]
pub fn remote_save(state: State<'_, AppState>, settings: Settings) -> CmdResult<()> {
    let mut s = settings;
    s.chat_id = s.chat_id.trim().to_string();
    s.parts.body_chars = s.parts.body_chars.clamp(*wire::BODY_CHARS.start(), *wire::BODY_CHARS.end());
    if s.quiet && (wire::parse_clock(&s.quiet_from).is_none() || wire::parse_clock(&s.quiet_to).is_none()) {
        return Err("방해 금지 시간을 22:00 같은 모양으로 넣어 주세요.".into());
    }
    state.store.set_setting(KEY, &serde_json::to_string(&s).map_err(text)?).map_err(text)
}

/// 웹훅 주소·봇 토큰을 Keychain에 넣는다. 빈 값이면 지운다.
#[tauri::command]
pub fn remote_set_secret(state: State<'_, AppState>, channel_name: String, value: String) -> CmdResult<()> {
    let name = channel(&channel_name)?;
    let value = value.trim();
    if value.is_empty() {
        return state.credentials.delete(SecretKind::RemoteNotify(name)).map_err(text);
    }
    if name == "slack" && !value.starts_with(wire::SLACK_PREFIX) {
        return Err(format!("Slack 웹훅 주소는 {} 로 시작해야 합니다.", wire::SLACK_PREFIX));
    }
    state.credentials.set(SecretKind::RemoteNotify(name), value).map_err(text)
}

/// 시험 알림을 한 줄 보낸다.
#[tauri::command]
pub async fn remote_test(state: State<'_, AppState>, channel_name: String) -> CmdResult<String> {
    let name = channel(&channel_name)?;
    let mut s = settings(&state);
    s.slack = name == "slack";
    s.telegram = name == "telegram";
    match send(&state, &s, "PJT Email 시험 알림입니다. 이 글이 보이면 연결된 것입니다.").await.pop() {
        Some((service, Ok(()))) => Ok(format!("{service}으로 시험 알림을 보냈습니다.")),
        Some((_, Err(why))) => Err(why),
        None => Err("보낼 서비스가 없습니다.".into()),
    }
}

/// 화면이 이 컴퓨터의 시간대를 알려 준다(UTC보다 몇 분 빠른가).
#[tauri::command]
pub fn set_zone(state: State<'_, AppState>, minutes: i64) -> CmdResult<()> {
    if !(-14 * 60..=14 * 60).contains(&minutes) {
        return Err("시간대가 올바르지 않습니다.".into());
    }
    state.store.set_setting(KEY_ZONE, &minutes.to_string()).map_err(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_goes_out_unless_a_service_and_the_account_are_on() {
        let mut s = Settings::default();
        assert!(!should_send(&s, 1, 600), "기본은 꺼짐");
        s.slack = true;
        assert!(!should_send(&s, 1, 600), "계정을 고르지 않았다");
        s.accounts = vec![1];
        assert!(should_send(&s, 1, 600));
        assert!(!should_send(&s, 2, 600), "고르지 않은 계정");
    }

    #[test]
    fn quiet_hours_hold_notifications() {
        let mut s = Settings { telegram: true, accounts: vec![1], quiet: true, ..Settings::default() };
        assert!(!should_send(&s, 1, 23 * 60));
        assert!(!should_send(&s, 1, 3 * 60));
        assert!(should_send(&s, 1, 9 * 60));
        s.quiet = false;
        assert!(should_send(&s, 1, 23 * 60));
    }

    #[test]
    fn old_settings_without_new_fields_still_load() {
        let s: Settings = serde_json::from_str(r#"{"slack":true,"accounts":[2]}"#).unwrap();
        assert!(s.slack && !s.telegram);
        assert_eq!(s.quiet_from, "22:00");
        // 예전 설정은 전과 같이 한 줄만 보낸다: 메일 내용은 켜지 않는다.
        assert_eq!(s.parts, Parts::default());
        assert!(s.parts.subject && !s.parts.body && !s.parts.summary && !s.parts.attachments);
    }
}
