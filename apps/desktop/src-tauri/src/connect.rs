//! 채팅 AI(Claude 데스크톱 앱·Claude Code)에 이 앱을 MCP 서버로 이어 주는 단추.
//!
//! 사용자가 구성 파일을 직접 고치지 않아도 되게, 그 파일에서 **`pjt-email` 항목 하나만** 넣거나 뺀다.
//! 다른 항목은 건드리지 않고, 고치기 전의 파일을 옆에 남겨 둔다. 파일이 JSON이 아니면 손대지 않는다.
//! Claude Code는 공식 명령(`claude mcp add`)으로 잇는다.

use std::path::{Path, PathBuf};

use mail_agent::cli;
use mail_agent::provider::Provider;
use serde::Serialize;
use serde_json::{json, Map, Value};

use crate::CmdResult;

/// 채팅 AI 쪽에 적히는 이 앱의 이름.
const NAME: &str = "pjt-email";
const FILE: &str = "claude_desktop_config.json";
const BACKUP: &str = "claude_desktop_config.json.pjt-email-backup";

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn home() -> Option<PathBuf> {
    env_dir(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
}

fn subdirs(dir: &Path, wanted: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> =
        entries.flatten().map(|e| e.path()).filter(|p| p.is_dir() && p.file_name().and_then(|n| n.to_str()).is_some_and(&wanted)).collect();
    dirs.sort();
    dirs
}

/// Claude 데스크톱 앱이 구성 파일을 두는 폴더의 후보 (있을 법한 순서).
/// Windows는 설치 방식(스토어판·설치 파일판)과 판에 따라 자리가 다르다.
fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if cfg!(windows) {
        if let Some(local) = env_dir("LOCALAPPDATA") {
            dirs.extend(subdirs(&local.join("Claude-Data"), |_| true));
            dirs.extend(
                subdirs(&local.join("Packages"), |n| n.starts_with("Claude_")).into_iter().map(|p| p.join("LocalCache").join("Roaming").join("Claude")),
            );
        }
        dirs.extend(env_dir("APPDATA").map(|d| d.join("Claude")));
    } else if cfg!(target_os = "macos") {
        dirs.extend(home().map(|h| h.join("Library/Application Support/Claude")));
    } else {
        dirs.extend(env_dir("XDG_CONFIG_HOME").or_else(|| home().map(|h| h.join(".config"))).map(|d| d.join("Claude")));
    }
    dirs
}

/// 고칠 구성 파일. 이미 있는 파일이 먼저고, 없으면 있는 폴더 가운데 첫 자리에 새로 만든다.
fn desktop_files() -> Vec<PathBuf> {
    let dirs = desktop_dirs();
    let existing: Vec<PathBuf> = dirs.iter().map(|d| d.join(FILE)).filter(|f| f.is_file()).collect();
    if !existing.is_empty() {
        return existing;
    }
    dirs.into_iter().find(|d| d.is_dir()).map(|d| d.join(FILE)).into_iter().collect()
}

/// 구성 파일의 글을 읽어 JSON 객체로 만든다. 비어 있으면 빈 객체, 객체가 아니면 손대지 않도록 오류.
fn parse(text: &str) -> Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) {
        Ok(Value::Object(map)) => Ok(map),
        _ => Err("Claude 구성 파일을 읽을 수 없어 고치지 않았습니다. 파일 내용이 올바른 JSON인지 확인해 주세요.".into()),
    }
}

fn has_entry(config: &Map<String, Value>) -> bool {
    config.get("mcpServers").and_then(|s| s.get(NAME)).is_some()
}

/// `pjt-email` 항목만 넣거나 뺀 새 구성. 다른 항목은 그대로다.
fn with_entry(mut config: Map<String, Value>, program: Option<&str>) -> Result<Map<String, Value>, String> {
    let servers = config.entry("mcpServers").or_insert_with(|| json!({}));
    let Value::Object(servers) = servers else {
        return Err("Claude 구성 파일의 mcpServers 항목이 예상한 모양이 아니어서 고치지 않았습니다.".into());
    };
    match program {
        Some(program) => {
            servers.insert(NAME.into(), json!({ "command": program, "args": ["--mcp"] }));
        }
        None => {
            servers.remove(NAME);
        }
    }
    Ok(config)
}

/// 구성 파일 하나를 고친다. 있던 파일은 옆에 남겨 두고, 새 내용은 다 쓴 뒤에 바꿔 끼운다.
fn rewrite(file: &Path, program: Option<&str>) -> Result<(), String> {
    let old = match std::fs::read_to_string(file) {
        Ok(text) => Some(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("Claude 구성 파일을 읽지 못했습니다: {e}")),
    };
    if old.is_none() && program.is_none() {
        return Ok(());
    }
    let config = with_entry(parse(old.as_deref().unwrap_or_default())?, program)?;
    let text = serde_json::to_string_pretty(&Value::Object(config)).map_err(|e| e.to_string())?;
    let write = || -> std::io::Result<()> {
        if old.is_some() {
            std::fs::copy(file, file.with_file_name(BACKUP))?;
        }
        let temp = file.with_file_name(format!("{FILE}.pjt-email-new"));
        std::fs::write(&temp, format!("{text}\n"))?;
        // macOS·Linux: 새로 쓴 파일은 누구나 읽을 수 있게 만들어지므로, 있던 파일의 권한(보통 나만 읽기)을 그대로 준다.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(file).map(|m| m.permissions().mode() & 0o777).unwrap_or(0o600);
            std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(mode))?;
        }
        std::fs::rename(&temp, file)
    };
    write().map_err(|e| format!("Claude 구성 파일을 고치지 못했습니다: {e}"))
}

fn program() -> CmdResult<String> {
    std::env::current_exe().map(|p| p.display().to_string()).map_err(|e| format!("이 프로그램의 자리를 알 수 없습니다: {e}"))
}

/// Claude Code가 사용자 범위로 적어 둔 MCP 서버에 이 앱이 있는가 (`~/.claude.json`).
fn code_connected() -> bool {
    home()
        .and_then(|h| std::fs::read_to_string(h.join(".claude.json")).ok())
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .is_some_and(|v| v.pointer(&format!("/mcpServers/{NAME}")).is_some())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// Claude 데스크톱 앱의 구성 파일 자리를 찾았다 (앱이 설치되어 있다)
    desktop_found: bool,
    desktop_connected: bool,
    /// 고치는 구성 파일 (화면에 보여 준다)
    desktop_file: String,
    /// Claude Code 프로그램을 찾았다
    code_found: bool,
    code_connected: bool,
}

#[tauri::command]
pub fn mcp_connect_status() -> Status {
    let files = desktop_files();
    let connected = |f: &PathBuf| std::fs::read_to_string(f).ok().and_then(|t| parse(&t).ok()).is_some_and(|c| has_entry(&c));
    Status {
        desktop_found: !files.is_empty(),
        desktop_connected: !files.is_empty() && files.iter().all(connected),
        desktop_file: files.first().map(|f| f.display().to_string()).unwrap_or_default(),
        code_found: cli::find_program(Provider::ClaudeCode).is_some(),
        code_connected: code_connected(),
    }
}

/// Claude 데스크톱 앱의 구성 파일에 이 앱을 넣거나(`on`) 뺀다.
#[tauri::command]
pub fn mcp_connect_desktop(on: bool) -> CmdResult<String> {
    let files = desktop_files();
    if files.is_empty() {
        return Err("Claude 데스크톱 앱의 구성 폴더를 찾지 못했습니다. Claude 데스크톱 앱을 설치해 한 번 실행한 뒤 다시 눌러 주세요.".into());
    }
    let program = program()?;
    for file in &files {
        rewrite(file, on.then_some(program.as_str()))?;
    }
    Ok(if on {
        if cfg!(target_os = "macos") {
            "Claude 데스크톱 앱에 이었습니다. Claude를 완전히 끈 뒤(⌘Q) 다시 켜면 보입니다.".into()
        } else {
            "Claude 데스크톱 앱에 이었습니다. Claude를 완전히 끈 뒤(트레이 아이콘에서 종료) 다시 켜면 보입니다.".into()
        }
    } else {
        "Claude 데스크톱 앱에서 연결을 끊었습니다. Claude를 다시 켜면 반영됩니다.".into()
    })
}

/// `claude mcp …`를 돌리고 실패하면 프로그램이 한 말을 돌려준다.
fn claude(program: &Path, args: &[&str]) -> Result<(), String> {
    let mut command = std::process::Command::new(program);
    command.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // 검은 창이 잠깐 뜨지 않게 한다.
        command.creation_flags(0x0800_0000);
    }
    let output = command.output().map_err(|e| format!("Claude Code를 실행하지 못했습니다: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let said = if output.stderr.is_empty() { &output.stdout } else { &output.stderr };
    Err(format!("Claude Code가 받아 주지 않았습니다: {}", mail_agent::provider::one_line(&String::from_utf8_lossy(said), 200)))
}

/// Claude Code에 이 앱을 사용자 범위(모든 폴더)로 넣거나(`on`) 뺀다.
#[tauri::command]
pub async fn mcp_connect_code(on: bool) -> CmdResult<String> {
    let Some(claude_program) = cli::find_program(Provider::ClaudeCode) else {
        return Err("Claude Code를 찾지 못했습니다. 설치한 뒤 다시 눌러 주세요.".into());
    };
    let program = program()?;
    tauri::async_runtime::spawn_blocking(move || {
        // 같은 이름이 있으면 더하기가 거절되므로 먼저 뺀다 (없어서 실패하는 것은 괜찮다).
        let removed = claude(&claude_program, &["mcp", "remove", "--scope", "user", NAME]);
        if !on {
            return removed.map(|()| "Claude Code에서 연결을 끊었습니다.".to_string());
        }
        claude(&claude_program, &["mcp", "add", "--scope", "user", NAME, "--", &program, "--mcp"])
            .map(|()| "Claude Code에 이었습니다. 새로 여는 Claude Code부터 보입니다.".to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_entry_is_added_and_removed() {
        let before = r#"{"preferences":{"a":1},"mcpServers":{"other":{"command":"x"}}}"#;
        let added = with_entry(parse(before).unwrap(), Some("C:\\App\\desktop.exe")).unwrap();
        assert!(has_entry(&added));
        assert_eq!(added["preferences"], json!({ "a": 1 }));
        assert_eq!(added["mcpServers"]["other"], json!({ "command": "x" }));
        assert_eq!(added["mcpServers"][NAME], json!({ "command": "C:\\App\\desktop.exe", "args": ["--mcp"] }));

        let removed = with_entry(added, None).unwrap();
        assert!(!has_entry(&removed));
        assert_eq!(Value::Object(removed), json!({ "preferences": { "a": 1 }, "mcpServers": { "other": { "command": "x" } } }));
    }

    #[test]
    fn a_file_that_is_not_a_json_object_is_left_alone() {
        assert!(parse("").unwrap().is_empty());
        assert!(parse("\u{feff}{}").unwrap().is_empty());
        assert!(parse("{ broken").is_err());
        assert!(parse("[1]").is_err());
        assert!(with_entry(parse(r#"{"mcpServers":[]}"#).unwrap(), Some("x")).is_err());
    }

    #[test]
    fn the_old_file_is_kept_next_to_the_new_one() {
        let dir = std::env::temp_dir().join(format!("pjt-connect-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(FILE);
        // 없는 파일에서 빼기는 아무것도 만들지 않는다.
        rewrite(&file, None).unwrap();
        assert!(!file.exists());

        std::fs::write(&file, r#"{"preferences":{"keep":true}}"#).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        rewrite(&file, Some("/app/desktop")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600, "나만 읽던 파일은 고친 뒤에도 나만 읽는다");
        }
        let now = parse(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert!(has_entry(&now) && now["preferences"]["keep"] == true);
        assert_eq!(std::fs::read_to_string(dir.join(BACKUP)).unwrap(), r#"{"preferences":{"keep":true}}"#);

        std::fs::write(&file, "{ broken").unwrap();
        assert!(rewrite(&file, Some("/app/desktop")).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ broken");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
