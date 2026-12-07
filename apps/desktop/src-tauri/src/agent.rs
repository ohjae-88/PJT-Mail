//! AI 에이전트를 앱에 잇는 자리: 새 메일 → 분류 → 딱지 저장 → (스팸이면) 격리 → 알림.
//!
//! 판단은 `mail-agent`가 하고, 여기서는 그 판단을 저장소·메일 서버·알림에 반영한다.
//! 에이전트가 메일에 하는 일은 딱지 붙이기와 격리 폴더로 옮기기뿐이다. 지우거나 보내지 않는다.

use mail_agent::pipeline::{self, Policy};
use mail_agent::cli;
use mail_agent::provider::{self, AiError, Client, Provider, TokenUse};
use mail_agent::rules::Context;
use mail_core::model::{AccountId, AgentRule, Category, ClassSource, Classification, MailFacts, MessageId, RuleKind};
use mail_core::platform::{CredentialStore, SecretKind};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::{now_secs, AppState, MailEvent};

const KEY_ENABLED: &str = "ai.enabled";
const KEY_CAP: &str = "ai.cap_usd";
/// 쓸 AI 서비스 (하나만 고른다)
const KEY_PROVIDER: &str = "ai.provider";
const DEFAULT_CAP_USD: f64 = 3.0;
/// 이보다 오래된 메일은 "새 메일"로 보지 않는다(처음 받아 오는 옛 메일은 단추로만 분류한다).
const NEW_MAIL_WINDOW: i64 = 24 * 60 * 60;
/// 알림은 방금 도착한 메일에만 띄운다.
const NOTIFY_WINDOW: i64 = 15 * 60;
/// "받은편지함 분류하기" 한 번에 다루는 메일 수.
const BACKFILL_BATCH: u32 = 200;

pub fn enabled(state: &AppState) -> bool {
    state.store.setting(KEY_ENABLED).ok().flatten().as_deref() == Some("1")
}

pub fn set_enabled(state: &AppState, on: bool) -> Result<(), String> {
    state.store.set_setting(KEY_ENABLED, if on { "1" } else { "0" }).map_err(|e| e.to_string())
}

pub fn cap_usd(state: &AppState) -> f64 {
    state.store.setting(KEY_CAP).ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_CAP_USD)
}

pub fn set_cap_usd(state: &AppState, usd: f64) -> Result<(), String> {
    if !(0.0..=1000.0).contains(&usd) {
        return Err("월 한도는 0에서 1000 사이로 넣어 주세요.".into());
    }
    state.store.set_setting(KEY_CAP, &usd.to_string()).map_err(|e| e.to_string())
}

/// 이번 달 ("2026-12" 모양, UTC).
pub fn month_of(unix_secs: i64) -> String {
    // 날짜 계산: Howard Hinnant의 civil_from_days.
    let z = unix_secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}")
}

// ───────── AI 서비스 ─────────

/// 지금 고른 서비스. 고른 적이 없으면 Claude.
pub fn active(state: &AppState) -> Provider {
    state.store.setting(KEY_PROVIDER).ok().flatten().and_then(|v| Provider::parse(&v)).unwrap_or(Provider::Claude)
}

pub fn set_active(state: &AppState, provider: Provider) -> Result<(), String> {
    state.store.set_setting(KEY_PROVIDER, provider.as_str()).map_err(|e| e.to_string())?;
    set_error(state, None);
    Ok(())
}

fn own(state: &AppState, provider: Provider, what: &str) -> Option<String> {
    let key = format!("ai.{what}.{}", provider.as_str());
    state.store.setting(&key).ok().flatten().filter(|v| !v.trim().is_empty())
}

/// 100만 토큰당 값(달러): 입력, 출력. 사용자가 고친 값이 있으면 그 값.
fn price(state: &AppState, provider: Provider) -> (f64, f64) {
    let preset = provider.preset().price;
    let read = |what: &str, fallback: f64| own(state, provider, what).and_then(|v| v.parse().ok()).unwrap_or(fallback);
    (read("price_in", preset.0), read("price_out", preset.1))
}

/// 서비스의 모델·주소·값을 정한다. 빈 칸은 기본값으로 되돌린다.
pub fn save_provider(
    state: &AppState,
    provider: Provider,
    model: &str,
    base_url: &str,
    price_in: Option<f64>,
    price_out: Option<f64>,
) -> Result<(), String> {
    let preset = provider.preset();
    let model = model.trim();
    let base_url = base_url.trim().trim_end_matches('/');
    if model.contains(char::is_whitespace) || model.chars().count() > 100 {
        return Err("모델 이름을 확인하세요.".into());
    }
    // 메일 내용이 가는 곳이다. 암호화된 주소만 받는다(이 PC 안의 주소는 예외).
    let local = base_url.starts_with("http://127.0.0.1") || base_url.starts_with("http://localhost");
    if provider.is_cli() {
        // 주소 자리에 프로그램 자리를 적는다. 그 프로그램 이름의 파일만 받는다(아무 프로그램이나 실행하지 않는다).
        let path = std::path::Path::new(base_url);
        let named = cli::is_program_file(provider, path);
        if !base_url.is_empty() && !(path.is_absolute() && named && path.is_file()) {
            let name = cli::program_name(provider);
            let file = if cfg!(windows) { format!("{name}.exe\" 또는 \"{name}.cmd") } else { name.to_string() };
            return Err(format!("프로그램 자리를 확인하세요. \"{file}\" 파일의 전체 경로여야 합니다."));
        }
    } else if !base_url.is_empty() && !(base_url.starts_with("https://") || local) || base_url.contains(char::is_whitespace) {
        return Err("주소는 https:// 로 시작해야 합니다.".into());
    }
    for value in [price_in, price_out].into_iter().flatten() {
        if !(0.0..=10_000.0).contains(&value) {
            return Err("값은 0에서 10000 사이로 넣어 주세요.".into());
        }
    }
    let number = |v: Option<f64>, fallback: f64| v.filter(|v| *v != fallback).map(|v| v.to_string()).unwrap_or_default();
    let pairs = [
        ("model", if model == preset.model { "" } else { model }.to_string()),
        ("base", if base_url == preset.base_url { "" } else { base_url }.to_string()),
        ("price_in", number(price_in, preset.price.0)),
        ("price_out", number(price_out, preset.price.1)),
    ];
    for (what, value) in pairs {
        state.store.set_setting(&format!("ai.{what}.{}", provider.as_str()), &value).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn api_key(state: &AppState, provider: Provider) -> Option<String> {
    state.credentials.get(SecretKind::AiApiKey(provider.as_str())).ok().flatten().filter(|k| !k.is_empty())
}

/// 구독 방식 서비스가 실행할 프로그램의 자리 (설정에 적은 자리, 없으면 찾은 자리).
fn program(state: &AppState, provider: Provider) -> Option<String> {
    own(state, provider, "base")
        .or_else(|| cli::find_program(provider).map(|p| p.display().to_string()))
        .filter(|path| std::path::Path::new(path).is_file())
}

/// 그 서비스를 쓸 준비가 되었는가: API 방식은 키가 있고, 구독 방식은 프로그램이 설치되어 있다.
/// (구독 방식의 로그인 여부는 "연결 시험"으로 확인한다.)
fn ready(state: &AppState, provider: Provider) -> bool {
    if provider.is_cli() {
        program(state, provider).is_some()
    } else {
        api_key(state, provider).is_some()
    }
}

/// 왜 아직 쓸 수 없는가.
fn not_ready(provider: Provider) -> String {
    if provider.is_cli() {
        format!("{} 프로그램({})을 찾지 못했습니다. 설치한 뒤 터미널에서 로그인해 주세요.", provider.preset().name, cli::program_name(provider))
    } else {
        format!("{}의 API 키가 없습니다(설정에서 넣을 수 있습니다).", provider.preset().name)
    }
}

/// 그 서비스로 가는 연결. 준비되지 않았으면 없다.
fn client_for(state: &AppState, provider: Provider) -> Option<Client> {
    if provider.is_cli() {
        return Some(Client::new(provider, String::new(), own(state, provider, "model"), Some(program(state, provider)?)));
    }
    Some(Client::new(provider, api_key(state, provider)?, own(state, provider, "model"), own(state, provider, "base")))
}

/// 지금 고른 서비스로 가는 연결.
pub fn client(state: &AppState) -> Option<Client> {
    client_for(state, active(state))
}

/// 이번 달에 쓴 예상 금액(달러). 서비스마다 그 서비스의 값으로 셈한다.
fn used_usd(state: &AppState, month: &str) -> Result<f64, String> {
    let usage = state.store.usage(month).map_err(|e| e.to_string())?;
    Ok(usage.iter().map(|(name, used)| Provider::parse(name).map_or(0.0, |p| provider::cost_usd(used, price(state, p)))).sum())
}

/// 쓴 토큰을 적는다.
pub fn record_usage(state: &AppState, provider: Provider, usage: TokenUse) {
    // 구독 방식은 토큰 수를 알려 주지 않을 수 있다. 물은 횟수는 센다.
    if usage.input + usage.output > 0 || provider.is_cli() {
        let _ = state.store.add_usage(&month_of(now_secs()), provider.as_str(), usage.input, usage.output);
    }
}

/// 이 계정의 메일을 지금 외부 AI로 보내도 되는가. 안 되면 까닭을 돌려준다.
pub fn may_send(state: &AppState, account_id: AccountId) -> Result<(), String> {
    let account = state.store.get_account(account_id).map_err(|e| e.to_string())?;
    if !account.is_some_and(|a| !a.ai_external_disabled) {
        return Err("이 계정은 \"외부 AI로 보내기\"가 꺼져 있습니다(설정에서 켤 수 있습니다).".into());
    }
    may_ask(state)
}

/// 지금 고른 AI 서비스에 물을 수 있는가(준비되어 있고 한도 안인가). 메일이 가지 않는 물음에도 쓴다.
pub fn may_ask(state: &AppState) -> Result<(), String> {
    let provider = active(state);
    if !ready(state, provider) {
        return Err(not_ready(provider));
    }
    if used_usd(state, &month_of(now_secs()))? >= cap_usd(state) {
        return Err("이번 달 한도를 다 썼습니다.".into());
    }
    Ok(())
}

/// 설정의 모델 고르기: 이 서비스에서 쓸 수 있는 모델 이름을 받아 온다.
pub async fn models(state: &AppState, provider: Provider) -> Result<Vec<String>, String> {
    let client = client_for(state, provider).ok_or_else(|| not_ready(provider))?;
    client.models().await.map_err(|e| e.to_string())
}

/// 설정의 "연결 시험": 키와 모델이 맞는지 짧게 물어 본다.
pub async fn check(state: &AppState, provider: Provider) -> Result<String, String> {
    let client = client_for(state, provider).ok_or_else(|| not_ready(provider))?;
    let answer = client.check().await;
    record_usage(state, provider, answer.usage);
    match answer.json {
        Ok(_) => {
            if provider == active(state) {
                set_error(state, None);
            }
            Ok(format!("연결되었습니다 · 모델 {}", if client.model().is_empty() { "프로그램 기본값" } else { client.model() }))
        }
        Err(e) => Err(e.to_string()),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView {
    id: Provider,
    name: &'static str,
    /// 쓸 준비가 되었는가 (API 방식: 키가 있음 / 구독 방식: 프로그램이 설치됨)
    has_key: bool,
    /// 구독 방식인가 (API 키 대신 이 컴퓨터의 공식 프로그램을 쓴다)
    cli: bool,
    model: String,
    default_model: &'static str,
    base_url: String,
    default_base_url: &'static str,
    /// 100만 토큰당 값(달러)
    price_in: f64,
    price_out: f64,
    note: &'static str,
    /// 이번 달 사용량
    requests: u64,
    input_tokens: u64,
    output_tokens: u64,
    used_usd: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    enabled: bool,
    /// 지금 고른 서비스
    provider: Provider,
    providers: Vec<ProviderView>,
    /// 고른 서비스의 키가 있는가
    has_key: bool,
    cap_usd: f64,
    used_usd: f64,
    requests: u64,
    month: String,
    /// 외부 AI를 쓰지 못한 가장 최근 까닭 (키 오류 등)
    last_error: Option<String>,
    quarantined: u32,
}

pub fn status(state: &AppState) -> Result<Status, String> {
    let month = month_of(now_secs());
    let usage = state.store.usage(&month).map_err(|e| e.to_string())?;
    let provider = active(state);
    let providers: Vec<ProviderView> = Provider::ALL
        .into_iter()
        .map(|p| {
            let preset = p.preset();
            let used = usage.iter().find(|(name, _)| name == p.as_str()).map(|(_, u)| *u).unwrap_or_default();
            let (price_in, price_out) = price(state, p);
            ProviderView {
                id: p,
                name: preset.name,
                has_key: ready(state, p),
                cli: p.is_cli(),
                model: own(state, p, "model").unwrap_or_else(|| preset.model.to_string()),
                default_model: preset.model,
                base_url: if p.is_cli() { program(state, p).or_else(|| own(state, p, "base")).unwrap_or_default() } else { own(state, p, "base").unwrap_or_else(|| preset.base_url.to_string()) },
                default_base_url: preset.base_url,
                price_in,
                price_out,
                note: preset.note,
                requests: used.requests,
                input_tokens: used.input_tokens,
                output_tokens: used.output_tokens,
                used_usd: provider::cost_usd(&used, (price_in, price_out)),
            }
        })
        .collect();
    Ok(Status {
        enabled: enabled(state),
        provider,
        has_key: providers.iter().any(|p| p.id == provider && p.has_key),
        cap_usd: cap_usd(state),
        used_usd: providers.iter().map(|p| p.used_usd).sum(),
        requests: providers.iter().map(|p| p.requests).sum(),
        providers,
        month,
        last_error: state.ai_error.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        quarantined: state.store.quarantine_count().map_err(|e| e.to_string())?,
    })
}

pub fn set_error(state: &AppState, error: Option<String>) {
    *state.ai_error.lock().unwrap_or_else(|e| e.into_inner()) = error;
}

/// 외부 AI가 답하지 못한 까닭을 설정 화면에 보이도록 적는다.
pub fn note_error(state: &AppState, error: &AiError) {
    set_error(state, Some(format!("{}: {error}", active(state).preset().name)));
}

/// 한 묶음을 분류하는 동안 쓰는 것들.
struct Run {
    client: Option<Client>,
    rules: Vec<AgentRule>,
    own_addresses: Vec<String>,
    important_words: Vec<String>,
    /// 사용자가 적어 둔 분류 기준 (AI에 물을 때 지시문에 붙인다)
    guidance: String,
    /// 외부 AI가 막혀(키 오류·제한·연결 끊김) 이번 묶음에서는 더 묻지 않는다
    ai_blocked: bool,
    may_quarantine: bool,
}

impl Run {
    fn new(state: &AppState, may_quarantine: bool) -> Result<Self, String> {
        let accounts = state.store.list_accounts().map_err(|e| e.to_string())?;
        Ok(Self {
            client: client(state),
            rules: state.store.list_rules().map_err(|e| e.to_string())?,
            own_addresses: accounts.into_iter().map(|a| a.email.to_lowercase()).collect(),
            important_words: important_words(state),
            guidance: guidance(state),
            ai_blocked: false,
            may_quarantine,
        })
    }

    /// 메일 한 통을 분류해 저장하고, 필요하면 격리한다. 돌려주는 값: (분류, 격리했는가, AI에 물었는가).
    async fn one(&mut self, state: &AppState, mail: &MailFacts) -> Result<(Classification, bool, bool), String> {
        let store = &state.store;
        // 사용자가 직접 정한 분류는 건드리지 않는다(되돌린 메일이 다시 격리되는 일을 막는다).
        let full = store.get_message(mail.id).map_err(|e| e.to_string())?;
        let existing = full.as_ref().and_then(|m| m.summary.classification.clone());
        if let Some(existing) = existing.filter(|c| c.source == ClassSource::User) {
            return Ok((existing, false, false));
        }
        let sender = mail.from.as_ref().map(|a| a.email.to_lowercase()).unwrap_or_default();
        let ctx = Context {
            known_sender: !sender.is_empty()
                && store.is_known_sender(mail.account_id, &sender, &mail.thread_key).map_err(|e| e.to_string())?,
            ..self.local_context(&sender, full.as_ref())
        };
        // 외부로 보내도 되는가: 계정에서 켰고, 고른 서비스의 키가 있고, 이번 달 한도가 남았을 때만.
        let use_ai = !self.ai_blocked && self.client.is_some() && may_send(state, mail.account_id).is_ok();
        let policy = Policy { use_ai, may_quarantine: self.may_quarantine };

        let ai = self.client.as_ref().map(|client| mail_agent::classify::Guided { client, guidance: &self.guidance });
        let decision = pipeline::decide(mail, &ctx, policy, ai.as_ref()).await;
        if let (Some(usage), Some(client)) = (decision.usage, &self.client) {
            record_usage(state, client.provider(), usage);
        }
        match &decision.ai_error {
            Some(e) => {
                self.ai_blocked |= e.is_blocking();
                note_error(state, e);
            }
            None if decision.classification.source == ClassSource::Ai => set_error(state, None),
            None => {}
        }
        store.save_classification(mail.account_id, &mail.msg_key, &decision.classification, now_secs()).map_err(|e| e.to_string())?;

        let mut quarantined = false;
        if decision.quarantine {
            // 격리하지 못하면(연결 끊김 등) 받은편지함에 "스팸" 딱지만 붙은 채로 남는다.
            if state.engine.quarantine(mail.id).await.is_ok() {
                quarantined = true;
                let _ = store.log_action(
                    mail.account_id,
                    &mail.msg_key,
                    "quarantine",
                    "agent",
                    &sender,
                    &mail.subject,
                    &format!("{} (스팸 점수 {})", decision.classification.reason, decision.classification.spam_score),
                    now_secs(),
                );
            }
        }
        Ok((decision.classification, quarantined, decision.usage.is_some()))
    }
}

impl Run {
    /// 이 PC에 적어 둔 것만으로 아는 사실 (아는 상대인지는 따로 채운다).
    fn local_context<'a>(&'a self, sender: &str, full: Option<&mail_core::model::MessageFull>) -> Context<'a> {
        let important_person = |email: &str| {
            self.rules.iter().any(|r| r.kind == RuleKind::Category && r.category == Some(Category::Important) && r.matches(email))
        };
        Context {
            known_sender: false,
            own_address: self.own_addresses.iter().any(|a| a == sender),
            rules: &self.rules,
            important_words: &self.important_words,
            to_important: full.is_some_and(|m| m.to.iter().chain(&m.cc).any(|a| important_person(&a.email))),
        }
    }
}

/// 사용자가 AI에게 전하는 분류 기준을 적어 두는 설정 칸 (글).
const GUIDANCE: &str = "agent.guidance";
/// 법원·소송 메일이 "청구"로 잘못 분류되어 있던 것을 한 번 바로잡았다는 표시.
const FIXED_LEGAL: &str = "agent.fixed.legal_bill";

pub fn guidance(state: &AppState) -> String {
    state.store.setting(GUIDANCE).ok().flatten().unwrap_or_default()
}

/// 분류 기준을 저장한다. 새로 AI에 묻는 메일부터 적용된다.
pub fn set_guidance(state: &AppState, text: &str) -> Result<String, String> {
    let text = text.trim();
    let limit = mail_agent::classify::GUIDANCE_CHARS;
    if text.chars().count() > limit {
        return Err(format!("분류 기준은 {limit}자까지 적을 수 있습니다."));
    }
    state.store.set_setting(GUIDANCE, text).map_err(|e| e.to_string())?;
    Ok(text.to_string())
}

/// 제목이 법원·소송 문서인데 규칙이나 AI가 "청구"로 붙여 둔 메일을 "중요"로 고친다. 앱을 켤 때 한 번만 한다.
/// 이 PC 안에서만 하며, 사용자가 직접 정한 분류는 건드리지 않는다.
pub fn fix_legal_bills(state: &AppState) -> Result<usize, String> {
    let store = &state.store;
    if store.setting(FIXED_LEGAL).ok().flatten().is_some() {
        return Ok(0);
    }
    let mut changed = 0;
    for id in store.recent_mail(REAPPLY_LIMIT).map_err(|e| e.to_string())? {
        let Some(mail) = store.mail_facts(id).map_err(|e| e.to_string())? else { continue };
        if !mail_agent::rules::legal(&mail.subject.to_lowercase()) {
            continue;
        }
        let existing = store.get_message(id).map_err(|e| e.to_string())?.and_then(|m| m.summary.classification);
        let Some(mut c) = existing.filter(|c| c.source != ClassSource::User && c.category == Category::Bill) else { continue };
        c.category = Category::Important;
        c.importance = c.importance.max(70);
        c.reason = "법원·소송 관련 메일".into();
        store.save_classification(mail.account_id, &mail.msg_key, &c, now_secs()).map_err(|e| e.to_string())?;
        changed += 1;
    }
    store.set_setting(FIXED_LEGAL, "1").map_err(|e| e.to_string())?;
    Ok(changed)
}

/// 중요 낱말을 적어 두는 설정 칸 (JSON 목록).
const IMPORTANT_WORDS: &str = "agent.important_words";
/// 바뀐 중요 설정을 적용할 때 살펴보는 최근 메일 수.
const REAPPLY_LIMIT: u32 = 2000;

pub fn important_words(state: &AppState) -> Vec<String> {
    state.store.setting(IMPORTANT_WORDS).ok().flatten().and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
}

/// 중요 낱말 목록을 저장한다. 빈 줄·겹치는 낱말은 뺀다.
pub fn set_important_words(state: &AppState, words: Vec<String>) -> Result<Vec<String>, String> {
    let mut list: Vec<String> = Vec::new();
    for word in words {
        let word = word.trim().to_string();
        if word.chars().count() < 2 {
            if word.is_empty() {
                continue;
            }
            return Err("낱말은 두 글자 이상으로 넣어 주세요. 한 글자는 너무 많은 메일에 걸립니다.".into());
        }
        if !list.iter().any(|w| w.to_lowercase() == word.to_lowercase()) {
            list.push(word);
        }
    }
    state.store.set_setting(IMPORTANT_WORDS, &serde_json::to_string(&list).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    Ok(list)
}

/// 중요한 사람·중요 낱말을 이미 받아 둔 메일에 적용한다. 이 PC 안에서만 하며 외부 AI에 묻지 않는다.
/// 직접 고친 분류와 스팸 딱지는 건드리지 않는다. 돌려주는 값은 새로 "중요"가 된 메일 수.
pub fn apply_important(state: &AppState) -> Result<usize, String> {
    let run = Run::new(state, false)?;
    let store = &state.store;
    let mut changed = 0;
    for id in store.recent_mail(REAPPLY_LIMIT).map_err(|e| e.to_string())? {
        let Some(mail) = store.mail_facts(id).map_err(|e| e.to_string())? else { continue };
        let full = store.get_message(id).map_err(|e| e.to_string())?;
        let existing = full.as_ref().and_then(|m| m.summary.classification.clone());
        if existing.as_ref().is_some_and(|c| c.source == ClassSource::User || matches!(c.category, Category::Important | Category::Spam)) {
            continue;
        }
        let sender = mail.from.as_ref().map(|a| a.email.to_lowercase()).unwrap_or_default();
        let Some(reason) = mail_agent::rules::important_reason(&mail, &run.local_context(&sender, full.as_ref())) else { continue };
        // AI가 붙여 둔 요약과 답장 필요 표시는 그대로 둔다.
        let mut c = existing.unwrap_or(Classification {
            category: Category::Important,
            importance: 80,
            spam_score: 0,
            needs_reply: false,
            summary: String::new(),
            reason: String::new(),
            source: ClassSource::Rule,
        });
        c.category = Category::Important;
        c.importance = c.importance.max(80);
        c.reason = reason;
        store.save_classification(mail.account_id, &mail.msg_key, &c, now_secs()).map_err(|e| e.to_string())?;
        changed += 1;
    }
    Ok(changed)
}

/// 새로 받은 메일을 분류하고 알린다. 동기화가 새 메일을 받을 때마다 불린다.
pub async fn on_new_mail(app: AppHandle, account_id: AccountId, new_messages: Vec<MessageId>) {
    let Some(state) = app.try_state::<AppState>() else { return };
    let state: &AppState = &state;
    let now = now_secs();
    let mails: Vec<MailFacts> = new_messages.iter().filter_map(|id| state.store.mail_facts(*id).ok().flatten()).collect();
    let is_fresh = |m: &MailFacts| !m.seen && now - m.date < NOTIFY_WINDOW;

    if !enabled(state) {
        // 자동 분류를 꺼 두었으면 예전처럼 방금 온 메일을 모두 알린다.
        notify(&app, state, account_id, &mails.iter().filter(|m| is_fresh(m)).collect::<Vec<_>>());
        return;
    }
    let Ok(mut run) = Run::new(state, true) else { return };
    let mut to_notify = Vec::new();
    // 원격 알림(Slack·Telegram)은 "중요"로 분류된 메일만.
    let mut important = Vec::new();
    let mut changed = false;
    for mail in mails.iter().filter(|m| now - m.date < NEW_MAIL_WINDOW) {
        match run.one(state, mail).await {
            Ok((classification, quarantined, _)) => {
                changed = true;
                if is_fresh(mail) && !quarantined && pipeline::worth_notifying(&classification) {
                    to_notify.push(mail);
                    if classification.category == Category::Important {
                        important.push(mail);
                    }
                }
            }
            // 분류하지 못한 메일은 놓치지 않도록 알린다.
            Err(_) if is_fresh(mail) => to_notify.push(mail),
            Err(_) => {}
        }
    }
    notify(&app, state, account_id, &to_notify);
    crate::remote::on_important(state, account_id, &important).await;
    if changed {
        let _ = app.emit("mail-changed", MailEvent { account_id, new_count: 0 });
    }
}

fn notify(app: &AppHandle, state: &AppState, account_id: AccountId, mails: &[&MailFacts]) {
    use tauri_plugin_notification::NotificationExt;
    let Some(first) = mails.first() else { return };
    let label = state.store.get_account(account_id).ok().flatten().map(|a| a.label).unwrap_or_default();
    let sender = first.from.as_ref().map(|a| a.name.clone().unwrap_or_else(|| a.email.clone())).unwrap_or_default();
    let title = if mails.len() == 1 { format!("새 메일 · {label}") } else { format!("새 메일 {}통 · {label}", mails.len()) };
    let _ = app.notification().builder().title(title).body(format!("{sender}\n{}", first.subject)).show();
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackfillResult {
    /// 이번에 분류한 메일 수
    classified: usize,
    /// 그중 외부 AI에 물은 수
    by_ai: usize,
    /// 아직 분류하지 않은 메일이 더 있다
    more: bool,
}

/// 받은편지함의 아직 분류하지 않은 메일에 딱지를 붙인다. 격리하지 않는다.
pub async fn classify_inbox(state: &AppState) -> Result<BackfillResult, String> {
    let ids = state.store.unclassified_inbox(BACKFILL_BATCH + 1).map_err(|e| e.to_string())?;
    let more = ids.len() as u32 > BACKFILL_BATCH;
    let mut run = Run::new(state, false)?;
    let (mut classified, mut by_ai) = (0, 0);
    for id in ids.into_iter().take(BACKFILL_BATCH as usize) {
        let Some(mail) = state.store.mail_facts(id).map_err(|e| e.to_string())? else { continue };
        let (_, _, asked) = run.one(state, &mail).await?;
        classified += 1;
        by_ai += usize::from(asked);
    }
    Ok(BackfillResult { classified, by_ai, more })
}

/// 사용자가 분류를 직접 정한다. 규칙·AI는 이 분류를 덮어쓰지 못한다.
pub fn relabel(state: &AppState, mail: &MailFacts, category: Category, reason: &str) -> Result<(), String> {
    let classification = Classification {
        category,
        importance: match category {
            Category::Important => 80,
            Category::Spam => 0,
            _ => 40,
        },
        spam_score: if category == Category::Spam { 100 } else { 0 },
        needs_reply: false,
        summary: String::new(),
        reason: reason.to_string(),
        source: ClassSource::User,
    };
    state.store.save_classification(mail.account_id, &mail.msg_key, &classification, now_secs()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn month_is_read_from_unix_time() {
        assert_eq!(month_of(0), "1970-01");
        assert_eq!(month_of(1_796_525_220), "2026-12"); // 2026-12-06 02:47 UTC
        assert_eq!(month_of(1_798_761_599), "2026-12"); // 2026-12-31 23:59:59 UTC
        assert_eq!(month_of(1_798_761_600), "2027-01");
        assert_eq!(month_of(1_709_164_800), "2024-02"); // 윤년 2월 29일
    }
}
