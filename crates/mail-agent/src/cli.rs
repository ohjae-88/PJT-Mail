//! 구독 요금제로 쓰는 길: 이 컴퓨터에 설치된 공식 프로그램(Claude Code, Codex)을 대신 실행한다.
//!
//! API 키가 없다. 사용자가 그 프로그램에 직접 로그인해 두면, 요청은 그 구독의 사용량에서 나간다.
//! 로그인 정보(토큰)는 우리가 읽지 않는다 — 공식 프로그램을 그대로 실행할 뿐이다.
//!
//! 지키는 것:
//! - 메일 자료는 표준 입력으로만 준다(명령줄 인자는 다른 프로그램이 볼 수 있다).
//! - Claude Code는 도구를 모두 끈다(`--tools ""`). Codex는 도구를 끄는 지정이 없어
//!   읽기 전용 샌드박스(기본값, 네트워크 없음)로 빈 폴더에서 돌린다.
//! - 받은 답은 API로 받은 답과 똑같이 부르는 쪽이 모양·범위를 다시 확인한다.
//! - 환경 변수의 API 키는 지운다(있으면 구독이 아니라 API 요금으로 나간다).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::Value;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::provider::{one_line, AiError, Ask, Provider, TokenUse};

/// 한 번 묻는 데 기다리는 시간. 프로그램을 띄우는 시간이 들어 API보다 길게 잡는다.
const TIMEOUT: Duration = Duration::from_secs(180);
/// 요청 모양의 가짓수 (0: 갖춘 모양 / 1: 꼭 필요한 지정만)
pub(crate) const VARIANTS: usize = 2;
/// 구독이 아닌 API 요금으로 나가게 만드는 환경 변수.
const KEY_VARS: [&str; 5] = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN", "OPENAI_API_KEY", "CODEX_API_KEY"];

/// 프로그램 이름 (실행 파일 이름).
pub fn program_name(provider: Provider) -> &'static str {
    match provider {
        Provider::Codex => "codex",
        _ => "claude",
    }
}

/// 프로그램이 설치되는 흔한 자리. 앱은 터미널과 달리 PATH가 짧아 직접 찾아본다.
fn usual_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        for sub in [".local/bin", ".claude/local", ".npm-global/bin", ".local/node/bin", ".bun/bin", ".volta/bin"] {
            dirs.push(home.join(sub));
        }
    }
    for fixed in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        dirs.push(PathBuf::from(fixed));
    }
    dirs
}

/// 설치된 프로그램을 찾는다.
pub fn find_program(provider: Provider) -> Option<PathBuf> {
    let name = program_name(provider);
    usual_dirs().into_iter().map(|dir| dir.join(name)).find(|path| path.is_file())
}

static SERIAL: AtomicU64 = AtomicU64::new(0);

/// 한 번 쓰고 지우는 빈 폴더. 프로그램을 여기서 돌려 프로젝트 설정·파일이 섞이지 않게 한다.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> std::io::Result<Self> {
        let name = format!("pjt-email-ai-{}-{}", std::process::id(), SERIAL.fetch_add(1, Ordering::Relaxed));
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path)?;
        Ok(Self(path))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// 한 번 묻는다.
pub(crate) async fn run(provider: Provider, program: &Path, model: &str, ask: &Ask<'_>, variant: usize) -> (Result<Value, AiError>, TokenUse) {
    let scratch = match Scratch::new() {
        Ok(scratch) => scratch,
        Err(e) => return (Err(AiError::Network(e.to_string())), TokenUse::default()),
    };
    let mut command = Command::new(program);
    command.current_dir(&scratch.0).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    for name in KEY_VARS {
        command.env_remove(name);
    }
    // node로 도는 프로그램이 node를 찾을 수 있게 한다.
    if let Ok(path) = std::env::join_paths(usual_dirs()) {
        command.env("PATH", path);
    }
    let schema = ask.schema.to_string();
    let answer_file = scratch.0.join("answer.json");
    let input = match provider {
        Provider::Codex => {
            let schema_file = scratch.0.join("schema.json");
            if let Err(e) = std::fs::write(&schema_file, &schema) {
                return (Err(AiError::Network(e.to_string())), TokenUse::default());
            }
            // 프롬프트는 표준 입력으로("-"), 답은 파일로 받는다.
            command.args(["exec", "-", "--skip-git-repo-check", "--sandbox", "read-only"]);
            command.arg("--output-schema").arg(&schema_file).arg("--output-last-message").arg(&answer_file);
            if variant == 0 {
                command.arg("--ephemeral");
            }
            if !model.is_empty() {
                command.args(["--model", model]);
            }
            format!("{}\n\n도구를 쓰지 말고 아래 자료만 보고 답한다.\n\n자료:\n{}", ask.system, ask.user)
        }
        _ => {
            command.args(["-p", "표준 입력으로 받은 자료를 지시에 따라 처리해 정해진 JSON 모양으로 답한다.", "--output-format", "json", "--tools", ""]);
            command.arg("--json-schema").arg(&schema);
            if !model.is_empty() {
                command.args(["--model", model]);
            }
            if variant == 0 {
                command.args(["--system-prompt", ask.system, "--strict-mcp-config", "--no-session-persistence", "--disable-slash-commands"]);
                ask.user.clone()
            } else {
                format!("지시:\n{}\n\n자료:\n{}", ask.system, ask.user)
            }
        }
    };

    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(_) => return (Err(AiError::NoProgram), TokenUse::default()),
    };
    if let Some(mut stdin) = child.stdin.take() {
        // 프로그램이 입력을 다 읽기 전에 끝나도 오류로 보지 않는다(결과에서 가린다).
        let _ = stdin.write_all(input.as_bytes()).await;
    }
    let output = match tokio::time::timeout(TIMEOUT, child.wait_with_output()).await {
        Ok(Ok(output)) => output,
        Ok(Err(e)) => return (Err(AiError::Network(e.to_string())), TokenUse::default()),
        Err(_) => return (Err(AiError::Network("답을 기다리다 시간이 넘었습니다".into())), TokenUse::default()),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    match provider {
        Provider::Codex => {
            let answer = std::fs::read_to_string(&answer_file).unwrap_or_default();
            (read_codex(output.status.success(), &answer, &stderr), TokenUse::default())
        }
        _ => read_claude(output.status.success(), &stdout, &stderr),
    }
}

/// 글 안의 JSON 객체를 읽는다 (앞뒤에 다른 글이나 ``` 울타리가 붙어 있어도).
fn json_in(text: &str) -> Option<Value> {
    let (from, to) = (text.find('{')?, text.rfind('}')?);
    serde_json::from_str(text.get(from..=to)?).ok().filter(Value::is_object)
}

/// 실패한 까닭을 가린다. 프로그램이 적은 글에서 로그인·한도 문제를 알아본다.
fn failure(text: &str) -> AiError {
    let lower = text.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    if has(&["log in", "login", "logged in", "sign in", "signed in", "authenticat", "unauthorized", "credential", "401"]) {
        AiError::NotSignedIn
    } else if has(&["usage limit", "rate limit", "limit reached", "quota", "429", "too many requests"]) {
        AiError::RateLimited
    } else {
        AiError::BadRequest(one_line(text, 200))
    }
}

/// Claude Code의 `--output-format json` 결과를 읽는다.
fn read_claude(success: bool, stdout: &str, stderr: &str) -> (Result<Value, AiError>, TokenUse) {
    let Some(body) = json_in(stdout) else {
        let said = if stderr.trim().is_empty() { stdout } else { stderr };
        return (Err(if success { AiError::Invalid } else { failure(said) }), TokenUse::default());
    };
    let count = |name: &str| body.pointer(&format!("/usage/{name}")).and_then(Value::as_u64).unwrap_or(0);
    let usage = TokenUse {
        input: count("input_tokens") + count("cache_creation_input_tokens") + count("cache_read_input_tokens"),
        output: count("output_tokens"),
    };
    // 답의 모양을 지정했으므로 맞는 답은 structured_output에 온다.
    if let Some(answer) = body.get("structured_output").filter(|v| v.is_object()) {
        return (Ok(answer.clone()), usage);
    }
    let result = body.get("result").and_then(Value::as_str).unwrap_or_default();
    let failed = !success || body.get("is_error").and_then(Value::as_bool) == Some(true);
    let answer = if failed { Err(failure(result)) } else { json_in(result).ok_or(AiError::Invalid) };
    (answer, usage)
}

/// Codex가 파일에 적은 마지막 답을 읽는다.
fn read_codex(success: bool, answer: &str, stderr: &str) -> Result<Value, AiError> {
    match json_in(answer) {
        Some(json) => Ok(json),
        None if success => Err(AiError::Invalid),
        // 진행 글이 길다. 까닭은 보통 끝에 있다.
        None => Err(failure(&stderr.lines().rev().take(6).collect::<Vec<_>>().join(" "))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_code_results_are_read() {
        let ok = json!({ "result": "", "structured_output": { "ok": true }, "usage": { "input_tokens": 12, "cache_read_input_tokens": 30, "output_tokens": 4 } }).to_string();
        let (answer, usage) = read_claude(true, &ok, "");
        assert_eq!(answer.unwrap()["ok"], true);
        assert_eq!(usage, TokenUse { input: 42, output: 4 });
        // 모양 지정이 듣지 않았을 때: 글로 온 답에서 JSON을 꺼낸다.
        let text = json!({ "result": "```json\n{\"ok\": true}\n```" }).to_string();
        assert_eq!(read_claude(true, &text, "").0.unwrap()["ok"], true);
        // 로그인하지 않았거나 한도에 닿으면 그 까닭으로 가린다.
        let login = json!({ "is_error": true, "result": "Not logged in · Please run /login" }).to_string();
        assert_eq!(read_claude(false, &login, "").0.unwrap_err(), AiError::NotSignedIn);
        let limit = json!({ "is_error": true, "result": "Claude usage limit reached. Your limit will reset at 3pm" }).to_string();
        assert_eq!(read_claude(true, &limit, "").0.unwrap_err(), AiError::RateLimited);
        assert_eq!(read_claude(false, "", "error: unknown option '--tools'").0.unwrap_err(), AiError::BadRequest("error: unknown option '--tools'".into()));
        assert_eq!(read_claude(true, "hello", "").0.unwrap_err(), AiError::Invalid);
    }

    #[test]
    fn codex_answers_are_read_from_the_file() {
        assert_eq!(read_codex(true, "{\"ok\":true}\n", "").unwrap()["ok"], true);
        assert_eq!(read_codex(true, "", "").unwrap_err(), AiError::Invalid);
        assert_eq!(read_codex(false, "", "thinking…\nerror: Not signed in. Run `codex login`").unwrap_err(), AiError::NotSignedIn);
        assert_eq!(read_codex(false, "", "You've hit your usage limit.").unwrap_err(), AiError::RateLimited);
    }
}
