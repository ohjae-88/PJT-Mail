//! Google 로그인(OAuth2)으로 Gmail 계정을 쓰는 자리.
//!
//! 앱 비밀번호 대신, 사용자가 브라우저에서 직접 로그인·동의한다. 앱은 비밀번호를 보지 않는다.
//! 받은 "다시 로그인 없이 쓰는 토큰"(refresh token)은 Keychain의 메일 비밀번호 자리에 표시를 붙여 두고,
//! 한 시간쯤 쓰는 접근 토큰은 메모리에만 둔다. 클라이언트 보안 비밀도 Keychain에만 둔다.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use mail_core::model::{Account, AccountId, NewAccount, Security, ServerEndpoint};
use mail_core::platform::{CredentialStore, PlatformError, SecretKind};
use mail_core::store::Store;
use mail_sync::auth;
use mail_sync::oauth::{self, Callback, Endpoints, OAuthError, Tokens};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::keychain::Keychain;
use crate::{now_secs, text, AppState, CmdResult};

/// Keychain의 메일 비밀번호 자리에 이 글자로 시작하는 값이 있으면 비밀번호가 아니라 refresh token이다.
const STORED_PREFIX: &str = "\u{1}oauth2:";
const KEY_CLIENT_ID: &str = "oauth.google.client_id";
/// 브라우저에서 로그인을 마칠 때까지 기다리는 시간.
const LOGIN_WAIT: Duration = Duration::from_secs(5 * 60);
/// 접근 토큰이 이만큼(초) 남으면 새로 받는다.
const RENEW_BEFORE: i64 = 120;

pub fn is_oauth_secret(secret: &str) -> bool {
    secret.starts_with(STORED_PREFIX)
}

/// 엔진에 주는 비밀 값 보관소. OAuth 계정이면 refresh token 대신 살아 있는 접근 토큰을 내준다.
pub struct TokenStore {
    keychain: Arc<Keychain>,
    store: Arc<Store>,
    /// 계정 → (접근 토큰, 만료 시각)
    cache: Mutex<HashMap<AccountId, (String, i64)>>,
}

impl TokenStore {
    pub fn new(keychain: Arc<Keychain>, store: Arc<Store>) -> Self {
        Self { keychain, store, cache: Mutex::default() }
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, HashMap<AccountId, (String, i64)>> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 방금 로그인해 받은 접근 토큰을 기억해 둔다.
    pub fn remember(&self, account_id: AccountId, tokens: &Tokens) {
        self.cache().insert(account_id, (tokens.access_token.clone(), now_secs() + tokens.expires_in));
    }

    fn forget(&self, account_id: AccountId) {
        self.cache().remove(&account_id);
    }

    fn access_token(&self, account_id: AccountId, refresh_token: &str) -> Result<String, PlatformError> {
        let cached = self.cache().get(&account_id).cloned();
        if let Some((token, expires)) = &cached {
            if *expires - now_secs() > RENEW_BEFORE {
                return Ok(token.clone());
            }
        }
        let (client_id, client_secret) = client(&self.store, &self.keychain).map_err(PlatformError)?;
        let refresh_token = refresh_token.to_string();
        // 이 함수는 동기화 작업 안에서 불린다. 따로 둔 스레드에서 잠깐 물어보고 온다.
        let asked = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| OAuthError::Network(e.to_string()))?;
            runtime.block_on(oauth::refresh(&Endpoints::google(), &client_id, &client_secret, &refresh_token))
        })
        .join()
        .unwrap_or_else(|_| Err(OAuthError::Network("내부 작업이 멈췄습니다".into())));
        match asked {
            Ok(tokens) => {
                self.remember(account_id, &tokens);
                Ok(tokens.access_token)
            }
            // Google에 닿지 못했으면 가진 토큰을 그대로 낸다: 메일 서버 접속이 "연결 안 됨"으로 판단한다.
            Err(OAuthError::Network(_)) => Ok(cached.map(|(token, _)| token).unwrap_or_default()),
            Err(e) => Err(PlatformError(format!("Google 로그인을 이어 가지 못했습니다. 계정 화면에서 다시 로그인해 주세요. ({e})"))),
        }
    }
}

impl CredentialStore for TokenStore {
    fn get(&self, kind: SecretKind) -> Result<Option<String>, PlatformError> {
        let secret = self.keychain.get(kind)?;
        match (kind, secret.as_deref().and_then(|s| s.strip_prefix(STORED_PREFIX))) {
            (SecretKind::MailPassword(account_id), Some(refresh_token)) => Ok(Some(auth::bearer(&self.access_token(account_id, refresh_token)?))),
            _ => Ok(secret),
        }
    }

    fn set(&self, kind: SecretKind, secret: &str) -> Result<(), PlatformError> {
        if let SecretKind::MailPassword(account_id) = kind {
            self.forget(account_id);
        }
        self.keychain.set(kind, secret)
    }

    fn delete(&self, kind: SecretKind) -> Result<(), PlatformError> {
        if let SecretKind::MailPassword(account_id) = kind {
            self.forget(account_id);
        }
        self.keychain.delete(kind)
    }
}

/// 설정에 넣어 둔 클라이언트 ID와 보안 비밀.
fn client(store: &Store, keychain: &Keychain) -> Result<(String, String), String> {
    let id = store.setting(KEY_CLIENT_ID).ok().flatten().filter(|v| !v.trim().is_empty());
    let secret = keychain.get(SecretKind::OAuthClientSecret).map_err(text)?.filter(|v| !v.trim().is_empty());
    match (id, secret) {
        (Some(id), Some(secret)) => Ok((id, secret)),
        _ => Err("Google 로그인 준비가 안 되어 있습니다. 설정 > Google 로그인에 클라이언트 ID와 보안 비밀을 넣어 주세요.".into()),
    }
}

fn gmail_servers() -> (ServerEndpoint, ServerEndpoint) {
    (
        ServerEndpoint { host: "imap.gmail.com".into(), port: 993, security: Security::Tls },
        ServerEndpoint { host: "smtp.gmail.com".into(), port: 465, security: Security::Tls },
    )
}

/// 브라우저를 열어 로그인받고 토큰을 돌려준다. 로그인과 동의는 사용자가 브라우저에서 직접 한다.
async fn sign_in(app: &AppHandle, state: &AppState, email: &str) -> CmdResult<Tokens> {
    let (client_id, client_secret) = client(&state.store, &state.credentials)?;
    let endpoints = Endpoints::google();
    let callback = Callback::listen().await.map_err(text)?;
    let redirect = callback.redirect.clone();
    let pkce = oauth::pkce();
    let login_state = oauth::random_state();
    let url = oauth::authorize_url(&endpoints, &client_id, &redirect, &pkce.challenge, &login_state, email);
    app.opener().open_url(url, None::<&str>).map_err(text)?;
    let code = callback.wait(&login_state, LOGIN_WAIT).await.map_err(text)?;
    let tokens = oauth::exchange(&endpoints, &client_id, &client_secret, &code, &pkce.verifier, &redirect).await.map_err(text)?;
    if tokens.refresh_token.is_none() {
        return Err(OAuthError::NoRefreshToken.to_string());
    }
    Ok(tokens)
}

/// 받은 토큰으로 실제 메일 서버에 로그인되는지 본다(다른 Google 계정으로 로그인했으면 여기서 걸린다).
async fn check(state: &AppState, imap: ServerEndpoint, username: &str, tokens: &Tokens) -> CmdResult<()> {
    state.engine.verify(imap, username.to_string(), auth::bearer(&tokens.access_token)).await.map_err(|e| {
        format!("Google 로그인은 되었지만 {username}의 메일함에 들어가지 못했습니다. 같은 주소로 로그인했는지, Gmail 설정에서 IMAP을 켰는지 확인해 주세요. ({e})")
    })
}

fn keep(state: &AppState, account_id: AccountId, tokens: &Tokens) -> CmdResult<()> {
    let refresh = tokens.refresh_token.as_deref().unwrap_or_default();
    state.credentials.set(SecretKind::MailPassword(account_id), &format!("{STORED_PREFIX}{refresh}")).map_err(text)?;
    state.tokens.remember(account_id, tokens);
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientView {
    client_id: String,
    /// 보안 비밀을 넣어 두었는가 (값은 화면으로 보내지 않는다)
    secret_set: bool,
}

#[tauri::command]
pub fn google_client(state: State<'_, AppState>) -> ClientView {
    ClientView {
        client_id: state.store.setting(KEY_CLIENT_ID).ok().flatten().unwrap_or_default(),
        secret_set: state.credentials.get(SecretKind::OAuthClientSecret).ok().flatten().is_some_and(|v| !v.is_empty()),
    }
}

/// 클라이언트 ID를 설정에, 보안 비밀을 Keychain에 넣는다. 보안 비밀이 비어 있으면 넣어 둔 것을 그대로 둔다.
#[tauri::command]
pub fn google_save_client(state: State<'_, AppState>, client_id: String, secret: String) -> CmdResult<()> {
    let client_id = client_id.trim();
    if !client_id.is_empty() && !client_id.ends_with(".apps.googleusercontent.com") {
        return Err("클라이언트 ID는 .apps.googleusercontent.com 으로 끝납니다. Google Cloud에서 복사한 값을 확인해 주세요.".into());
    }
    state.store.set_setting(KEY_CLIENT_ID, client_id).map_err(text)?;
    let secret = secret.trim();
    if client_id.is_empty() {
        state.credentials.delete(SecretKind::OAuthClientSecret).map_err(text)?;
    } else if !secret.is_empty() {
        state.credentials.set(SecretKind::OAuthClientSecret, secret).map_err(text)?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GmailInput {
    label: String,
    email: String,
    display_name: String,
}

/// Google 로그인으로 Gmail 계정을 더한다.
#[tauri::command]
pub async fn add_gmail_account(app: AppHandle, state: State<'_, AppState>, input: GmailInput) -> CmdResult<Account> {
    let label = input.label.trim().to_string();
    let email = input.email.trim().to_string();
    if label.is_empty() {
        return Err("계정 이름을 입력하세요.".into());
    }
    if !email.contains('@') {
        return Err("메일 주소를 확인하세요.".into());
    }
    for existing in state.store.list_accounts().map_err(text)? {
        if existing.label.eq_ignore_ascii_case(&label) {
            return Err(format!("\"{label}\" 이름의 계정이 이미 있습니다. 다른 이름을 지어 주세요."));
        }
        if existing.email.eq_ignore_ascii_case(&email) {
            return Err(format!("{email} 계정은 이미 등록되어 있습니다."));
        }
    }
    let tokens = sign_in(&app, &state, &email).await?;
    let (imap, smtp) = gmail_servers();
    check(&state, imap.clone(), &email, &tokens).await?;
    let account = state
        .store
        .insert_account(&NewAccount { label, email: email.clone(), display_name: input.display_name.trim().to_string(), username: email, imap, smtp })
        .map_err(text)?;
    // 토큰은 Keychain에만 둔다. 저장하지 못하면 계정도 남기지 않는다.
    if let Err(e) = keep(&state, account.id, &tokens) {
        let _ = state.store.delete_account(account.id);
        return Err(e);
    }
    state.engine.start(account.clone());
    Ok(account)
}

/// 이미 있는 계정을 Google 로그인으로 다시 잇는다(로그인이 만료됐을 때, 앱 비밀번호에서 바꿀 때).
#[tauri::command]
pub async fn gmail_relogin(app: AppHandle, state: State<'_, AppState>, account_id: AccountId) -> CmdResult<()> {
    let account = state.store.get_account(account_id).map_err(text)?.ok_or("계정을 찾을 수 없습니다.")?;
    if !account.imap.host.to_ascii_lowercase().ends_with("gmail.com") {
        return Err("Google 로그인은 Gmail 계정에서만 됩니다.".into());
    }
    let tokens = sign_in(&app, &state, &account.email).await?;
    check(&state, account.imap.clone(), &account.username, &tokens).await?;
    keep(&state, account.id, &tokens)?;
    state.engine.start(account);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_login_is_told_apart_from_a_password() {
        assert!(is_oauth_secret(&format!("{STORED_PREFIX}1//refresh")));
        assert!(!is_oauth_secret("abcd efgh ijkl mnop"));
        assert!(!is_oauth_secret("oauth2:looks-like-it"));
    }
}
