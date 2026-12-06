// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // 채팅 AI(MCP)가 띄운 경우: 창을 만들지 않고 표준 입출력으로만 이야기한다.
    if std::env::args().any(|arg| arg == "--mcp") {
        std::process::exit(desktop_lib::run_mcp());
    }
    desktop_lib::run()
}
