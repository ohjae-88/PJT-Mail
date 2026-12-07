//! 비밀번호 보관: macOS Keychain (Windows에서는 자격 증명 관리자).
//!
//! 메일 비밀번호는 계정이 몇 개든 Keychain 항목 **하나**(`mail-passwords`)에 묶어 둔다.
//! 항목마다 macOS 확인 창이 따로 뜨기 때문에, 묶어 두면 앱을 켤 때 한 번만 묻는다.
//! 한 번 읽은 묶음은 앱이 켜져 있는 동안 메모리에만 기억한다. AI 서비스의 API 키도 이 묶음에 함께 둔다.
//!
//! Windows 자격 증명 관리자는 항목 하나에 2,560바이트(UTF-16으로 1,280자)까지만 담는다.
//! 계정이 많으면 묶음이 이를 넘으므로, Windows에서는 묶음을 조각으로 나눠
//! `mail-passwords`, `mail-passwords#1`, `mail-passwords#2`… 에 이어 적는다
//! (조각이 하나면 macOS와 같은 모양이다).

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use keyring::{Entry, Error};
use mail_core::model::AccountId;
use mail_core::platform::{CredentialStore, PlatformError, SecretKind};

/// 시험은 따로 둔 이름을 써서 실제로 저장해 둔 비밀번호를 건드리지 않는다.
const SERVICE: &str = if cfg!(test) { "com.pjtemail.desktop.test" } else { "com.pjtemail.desktop" };
const BUNDLE: &str = "mail-passwords";

/// 계정 번호 → 메일 비밀번호.
type Bundle = BTreeMap<AccountId, String>;

/// AI 서비스의 API 키도 같은 묶음에 둔다(확인 창이 한 번 더 뜨지 않도록).
/// 계정 번호는 1부터라 0과 음수는 비어 있다. Claude가 0(전부터 쓰던 자리), 나머지는 음수.
fn ai_key_slot(provider: &str) -> AccountId {
    match provider {
        "claude" => 0,
        "openai" => -1,
        "gemini" => -2,
        "grok" => -3,
        "kimi" => -4,
        // 모르는 서비스의 키는 어느 서비스와도 섞이지 않는 자리에 둔다.
        _ => -99,
    }
}

/// 그 밖의 비밀 값도 같은 묶음에 둔다. `None`이면 묶음이 아니라 따로 둔 항목이다.
fn shared_slot(kind: SecretKind) -> Option<AccountId> {
    match kind {
        SecretKind::AiApiKey(p) => Some(ai_key_slot(p)),
        SecretKind::RemoteNotify("slack") => Some(-10),
        SecretKind::RemoteNotify("telegram") => Some(-11),
        // Slack 채팅으로 메일 찾기: 봇 토큰과 앱 수준 토큰
        SecretKind::RemoteNotify("slack-bot") => Some(-12),
        SecretKind::RemoteNotify("slack-app") => Some(-13),
        SecretKind::RemoteNotify(_) => Some(-19),
        SecretKind::OAuthClientSecret => Some(-20),
        SecretKind::MailPassword(_) | SecretKind::VaultKey(_) => None,
    }
}

#[derive(Default)]
pub struct Keychain {
    /// `None`이면 아직 Keychain에서 읽지 않은 것.
    bundle: Mutex<Option<Bundle>>,
}

fn item(name: &str) -> Result<Entry, PlatformError> {
    Entry::new(SERVICE, name).map_err(err)
}

fn entry(kind: SecretKind) -> Result<Entry, PlatformError> {
    let name = match kind {
        // 예전 방식(계정마다 항목 하나). 묶음으로 옮길 때만 읽는다.
        SecretKind::MailPassword(account_id) => format!("mail-password:{account_id}"),
        SecretKind::AiApiKey(provider) => format!("ai-api-key:{provider}"),
        SecretKind::VaultKey(id) => format!("vault-key:{id}"),
        // 아래 둘은 묶음에만 둔다. 이 이름은 쓰이지 않는다.
        SecretKind::RemoteNotify(name) => format!("remote-notify:{name}"),
        SecretKind::OAuthClientSecret => "oauth-client-secret".to_string(),
    };
    item(&name)
}

fn err(e: Error) -> PlatformError {
    let store = if cfg!(windows) { "자격 증명 관리자" } else { "Keychain" };
    PlatformError(format!("{store} 오류: {e}"))
}

fn read(entry: &Entry) -> Result<Option<String>, PlatformError> {
    match entry.get_password() {
        Ok(secret) => Ok(Some(secret)),
        Err(Error::NoEntry) => Ok(None),
        Err(e) => Err(err(e)),
    }
}

fn remove(entry: &Entry) -> Result<(), PlatformError> {
    match entry.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(e) => Err(err(e)),
    }
}

fn decode(text: &str) -> Result<Bundle, PlatformError> {
    serde_json::from_str(text)
        .map_err(|_| PlatformError("Keychain의 메일 비밀번호 묶음을 읽을 수 없습니다.".into()))
}

fn encode(bundle: &Bundle) -> String {
    serde_json::to_string(bundle).expect("문자열 맵은 항상 JSON으로 바뀐다")
}

/// 묶음 글을 읽는다. 없으면 `None`.
#[cfg(not(windows))]
fn read_bundle() -> Result<Option<String>, PlatformError> {
    read(&item(BUNDLE)?)
}

#[cfg(not(windows))]
fn write(bundle: &Bundle) -> Result<(), PlatformError> {
    let entry = item(BUNDLE)?;
    if bundle.is_empty() {
        remove(&entry)
    } else {
        entry.set_password(&encode(bundle)).map_err(err)
    }
}

/// 조각 하나에 담는 길이(UTF-16 단위). 한도 1,280보다 넉넉히 작게 잡는다.
#[cfg(any(windows, test))]
const PIECE_UNITS: usize = 1000;

/// 글을 UTF-16 길이가 `max`를 넘지 않는 조각으로 나눈다 (글자 중간에서 자르지 않는다).
#[cfg(any(windows, test))]
fn pieces(text: &str, max: usize) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut units = 0;
    for c in text.chars() {
        if units + c.len_utf16() > max {
            out.push(String::new());
            units = 0;
        }
        out.last_mut().expect("비어 있지 않다").push(c);
        units += c.len_utf16();
    }
    out
}

/// n번째 조각의 항목. 첫 조각은 예전과 같은 이름이다.
#[cfg(windows)]
fn piece(n: usize) -> Result<Entry, PlatformError> {
    if n == 0 { item(BUNDLE) } else { item(&format!("{BUNDLE}#{n}")) }
}

#[cfg(windows)]
fn read_bundle() -> Result<Option<String>, PlatformError> {
    let Some(mut text) = read(&piece(0)?)? else {
        return Ok(None);
    };
    for n in 1.. {
        match read(&piece(n)?)? {
            Some(more) => text.push_str(&more),
            None => break,
        }
    }
    Ok(Some(text))
}

/// n번째부터 남아 있는 조각을 지운다.
#[cfg(windows)]
fn remove_pieces_from(first: usize) -> Result<(), PlatformError> {
    for n in first.. {
        let entry = piece(n)?;
        if read(&entry)?.is_none() {
            break;
        }
        remove(&entry)?;
    }
    Ok(())
}

#[cfg(windows)]
fn write(bundle: &Bundle) -> Result<(), PlatformError> {
    if bundle.is_empty() {
        remove_pieces_from(1)?;
        return remove(&piece(0)?);
    }
    let parts = pieces(&encode(bundle), PIECE_UNITS);
    for (n, part) in parts.iter().enumerate() {
        piece(n)?.set_password(part).map_err(err)?;
    }
    remove_pieces_from(parts.len())
}

impl Keychain {
    /// 묶음을 (처음 한 번만 Keychain에서) 읽어 온다. 자물쇠를 쥔 채 읽으므로 계정 여러 개가
    /// 동시에 접속해도 확인 창은 한 번만 뜬다. 읽기에 실패하면 기억하지 않고 오류를 돌려준다
    /// (빈 묶음으로 덮어써 다른 계정 비밀번호를 잃지 않도록).
    fn bundle(&self) -> Result<MutexGuard<'_, Option<Bundle>>, PlatformError> {
        let mut guard = self.bundle.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            let loaded = match read_bundle()? {
                Some(text) => decode(&text)?,
                None => Bundle::new(),
            };
            *guard = Some(loaded);
        }
        Ok(guard)
    }

    fn mail_password(&self, account_id: AccountId) -> Result<Option<String>, PlatformError> {
        let mut guard = self.bundle()?;
        let bundle = guard.as_mut().expect("bundle()이 채워 둔다");
        if let Some(secret) = bundle.get(&account_id) {
            return Ok(Some(secret.clone()));
        }
        // 예전 방식으로 저장된 계정이면 묶음으로 옮긴다(계정당 한 번만 일어난다).
        let old = entry(SecretKind::MailPassword(account_id))?;
        let Some(secret) = read(&old)? else {
            return Ok(None);
        };
        let mut moved = bundle.clone();
        moved.insert(account_id, secret.clone());
        write(&moved)?;
        *bundle = moved;
        let _ = remove(&old); // 묶음에 이미 들어갔으니 지우지 못해도 동작에는 지장 없다.
        Ok(Some(secret))
    }

    fn set_mail_password(&self, account_id: AccountId, secret: &str) -> Result<(), PlatformError> {
        let mut guard = self.bundle()?;
        let bundle = guard.as_mut().expect("bundle()이 채워 둔다");
        let mut next = bundle.clone();
        next.insert(account_id, secret.to_string());
        write(&next)?;
        *bundle = next;
        let _ = remove(&entry(SecretKind::MailPassword(account_id))?);
        Ok(())
    }

    fn delete_mail_password(&self, account_id: AccountId) -> Result<(), PlatformError> {
        let mut guard = self.bundle()?;
        let bundle = guard.as_mut().expect("bundle()이 채워 둔다");
        if bundle.contains_key(&account_id) {
            let mut next = bundle.clone();
            next.remove(&account_id);
            write(&next)?;
            *bundle = next;
        }
        remove(&entry(SecretKind::MailPassword(account_id))?)
    }
}

impl CredentialStore for Keychain {
    fn get(&self, kind: SecretKind) -> Result<Option<String>, PlatformError> {
        match kind {
            SecretKind::MailPassword(id) => self.mail_password(id),
            _ => match shared_slot(kind) {
                Some(slot) => Ok(self.bundle()?.as_ref().and_then(|b| b.get(&slot).cloned())),
                None => read(&entry(kind)?),
            },
        }
    }

    fn set(&self, kind: SecretKind, secret: &str) -> Result<(), PlatformError> {
        match kind {
            SecretKind::MailPassword(id) => self.set_mail_password(id, secret),
            _ => match shared_slot(kind) {
                Some(slot) => self.set_mail_password(slot, secret),
                None => entry(kind)?.set_password(secret).map_err(err),
            },
        }
    }

    fn delete(&self, kind: SecretKind) -> Result<(), PlatformError> {
        match kind {
            SecretKind::MailPassword(id) => self.delete_mail_password(id),
            _ => match shared_slot(kind) {
                Some(slot) => self.delete_mail_password(slot),
                None => remove(&entry(kind)?),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_round_trips() {
        let mut bundle = Bundle::new();
        bundle.insert(1, "첫째 \"비밀\"".to_string());
        bundle.insert(12, "second".to_string());
        assert_eq!(decode(&encode(&bundle)).unwrap(), bundle);
    }

    #[test]
    fn each_ai_service_keeps_its_key_in_its_own_slot() {
        let slots: Vec<AccountId> = ["claude", "openai", "gemini", "grok", "kimi", "other"].into_iter().map(ai_key_slot).collect();
        let mut unique = slots.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), slots.len());
        assert_eq!(ai_key_slot("claude"), 0, "전에 넣어 둔 Claude 키를 그대로 읽는다");
        assert!(slots.iter().all(|s| *s <= 0), "계정 번호(1부터)와 겹치지 않는다");
        // 원격 알림·Google 로그인 값도 AI 키와 겹치지 않는 자리에 둔다.
        for kind in [
            SecretKind::RemoteNotify("slack"),
            SecretKind::RemoteNotify("telegram"),
            SecretKind::RemoteNotify("slack-bot"),
            SecretKind::RemoteNotify("slack-app"),
            SecretKind::OAuthClientSecret,
        ] {
            let slot = shared_slot(kind).unwrap();
            assert!(slot < 0 && !slots.contains(&slot));
        }
    }

    #[test]
    fn broken_bundle_is_an_error_not_empty() {
        assert!(decode("not json").is_err());
    }

    #[test]
    fn a_long_bundle_is_cut_into_pieces_that_join_back() {
        let text = format!("{}한글😀{}", "a".repeat(998), "b".repeat(1500));
        let parts = pieces(&text, PIECE_UNITS);
        assert!(parts.len() >= 3);
        assert!(parts.iter().all(|p| p.encode_utf16().count() <= PIECE_UNITS));
        assert_eq!(parts.concat(), text);
        assert_eq!(pieces("짧다", PIECE_UNITS), ["짧다"]);
    }

    /// 실제 OS 보안 저장소(Windows 자격 증명 관리자 / macOS Keychain)에 저장·읽기·지우기.
    /// 시험용 이름(`com.pjtemail.desktop.test`)에 가짜 값만 넣고, 끝나면 모두 지운다.
    /// 실제 저장소를 건드리므로 직접 돌릴 때만 돈다: `cargo test -p desktop -- --ignored`
    #[test]
    #[ignore]
    fn the_os_store_saves_reads_and_deletes() {
        let fake = |n: i64| format!("가짜-비밀번호-{n}-{}", "x".repeat(90));
        let keychain = Keychain::default();
        // 계정 30개 + AI 키: 한 항목의 한도(Windows 1,280자)를 넘는 묶음.
        for id in 1..=30 {
            keychain.set(SecretKind::MailPassword(id), &fake(id)).unwrap();
        }
        keychain.set(SecretKind::AiApiKey("claude"), "fake-key").unwrap();
        keychain.set(SecretKind::VaultKey(7), "123-45-67890").unwrap();
        // 앱을 다시 켠 것처럼 새로 읽는다.
        let again = Keychain::default();
        for id in 1..=30 {
            assert_eq!(again.get(SecretKind::MailPassword(id)).unwrap(), Some(fake(id)));
        }
        assert_eq!(again.get(SecretKind::AiApiKey("claude")).unwrap().as_deref(), Some("fake-key"));
        assert_eq!(again.get(SecretKind::AiApiKey("openai")).unwrap(), None);
        assert_eq!(again.get(SecretKind::VaultKey(7)).unwrap().as_deref(), Some("123-45-67890"));
        // 줄어든 묶음도 맞게 읽힌다(남은 조각이 섞이지 않는다).
        for id in 3..=30 {
            again.delete(SecretKind::MailPassword(id)).unwrap();
        }
        let small = Keychain::default();
        assert_eq!(small.get(SecretKind::MailPassword(2)).unwrap(), Some(fake(2)));
        assert_eq!(small.get(SecretKind::MailPassword(30)).unwrap(), None);
        // 모두 지우면 아무것도 남지 않는다.
        for id in 1..=2 {
            small.delete(SecretKind::MailPassword(id)).unwrap();
        }
        small.delete(SecretKind::AiApiKey("claude")).unwrap();
        small.delete(SecretKind::VaultKey(7)).unwrap();
        let empty = Keychain::default();
        assert_eq!(empty.get(SecretKind::MailPassword(1)).unwrap(), None);
        assert_eq!(empty.get(SecretKind::VaultKey(7)).unwrap(), None);
        assert_eq!(read(&item(BUNDLE).unwrap()).unwrap(), None);
        assert_eq!(read(&item(&format!("{BUNDLE}#1")).unwrap()).unwrap(), None);
    }
}
