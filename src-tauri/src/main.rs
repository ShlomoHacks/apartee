// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Started by Claude Desktop or Claude Code as an MCP server (card 16.2): no windows, no app.
    if std::env::args().any(|a| a == "--mcp") {
        apartee_lib::run_mcp();
        return;
    }
    apartee_lib::run()
}
