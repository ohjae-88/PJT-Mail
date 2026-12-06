//! 자동 업데이트 (Windows, 설치 파일로 깐 앱만).
//!
//! GitHub 릴리스의 `latest.json`을 보고 새 판이 있으면 설치 파일을 받아 서명을 확인한 뒤 설치하고,
//! 앱을 다시 켠다. 받는 자리와 공개 열쇠는 `tauri.windows.conf.json`에 있다.
//! 이 PC의 자료(`%APPDATA%\PJT-Email`)와 자격 증명 관리자의 비밀번호·키는 건드리지 않는다.
//!
//! 개발 실행과 단독 실행 파일(설치하지 않은 exe)에서는 돌지 않는다.

use std::time::Duration;

use tauri::{AppHandle, Manager};
use tauri_plugin_updater::UpdaterExt;

use crate::{now_secs, AppState};

/// 켠 뒤 처음 살피기까지 기다리는 시간. 메일 받기가 먼저 자리를 잡게 둔다.
const FIRST_CHECK: Duration = Duration::from_secs(20);
/// 켜 둔 동안 다시 살피는 간격.
const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// 설치 파일(NSIS)로 깐 앱인가. 개발 실행이나 단독 exe를 설치본으로 바꿔 놓지 않는다.
fn installed() -> bool {
    !cfg!(debug_assertions) && matches!(tauri::utils::platform::bundle_type(), Some(tauri::utils::config::BundleType::Nsis))
}

/// 곧 나갈 메일이 있는가 (보내는 중이거나 1분 안에 나갈 것). 있으면 설치를 잠시 미룬다.
fn mail_going_out(app: &AppHandle) -> bool {
    let Some(state) = app.try_state::<AppState>() else {
        return false;
    };
    let soon = now_secs() + 60;
    state.store.list_outbox().is_ok_and(|items| items.iter().any(|item| item.state == "sending" || (item.state == "waiting" && item.send_at <= soon)))
}

/// 새 판이 있으면 받아서 설치한다. 설치가 시작되면 앱이 끝나고, 설치 프로그램이 앱을 다시 켠다.
async fn update_once(app: &AppHandle) -> Result<(), String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    let Some(update) = updater.check().await.map_err(|e| e.to_string())? else {
        return Ok(());
    };
    // 받는 동안에는 앱을 그대로 쓴다. 서명이 맞지 않으면 여기서 오류로 끝난다.
    let bytes = update.download(|_, _| {}, || {}).await.map_err(|e| e.to_string())?;
    // 나가는 중인 메일이 끊기지 않게 기다린다 (길어도 10분).
    for _ in 0..60 {
        if !mail_going_out(app) {
            break;
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
    {
        use tauri_plugin_notification::NotificationExt;
        let _ = app.notification().builder().title("PJT Email 업데이트").body(format!("새 판 {}을 설치합니다. 잠시 뒤 다시 켜집니다.", update.version)).show();
    }
    update.install(bytes).map_err(|e| e.to_string())?;
    app.restart()
}

/// 켜 둔 동안 새 판을 살핀다.
pub async fn run(app: AppHandle) {
    if !installed() {
        return;
    }
    tokio::time::sleep(FIRST_CHECK).await;
    loop {
        if let Err(e) = update_once(&app).await {
            // 인터넷이 끊겼거나 아직 릴리스가 없을 수 있다. 다음에 다시 살핀다.
            eprintln!("업데이트를 확인하지 못했습니다: {e}");
        }
        tokio::time::sleep(INTERVAL).await;
    }
}
