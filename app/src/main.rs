//! Creator Pulse — desktop app for social growth analytics (Tauri). Instagram today; YouTube and LinkedIn next.
//! Shows ../web and reads ~/rust_projects/creator-pulse (or $IG_AUDIT_DIR) directly.
//! Ask sends your question + data to Claude when ANTHROPIC_API_KEY is in .env.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde_json::Value;
use std::path::PathBuf;

fn dir() -> PathBuf {
    if std::env::var("IG_AUDIT_DIR").is_ok() {
        return igcore::repo_dir();
    }
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("rust_projects").join("creator-pulse")
}

#[tauri::command]
fn get_reports() -> Value {
    igcore::load_reports(&dir())
}

#[tauri::command]
fn get_recommendations() -> Value {
    igcore::load_recommendations(&dir())
}

#[tauri::command]
async fn ask(question: String, handle: Option<String>) -> Result<String, String> {
    let h = handle.filter(|h| h != "all");
    igcore::ask(&dir(), &question, h.as_deref()).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn get_linkedin() -> Value {
    igcore::linkedin::load(&dir())
}

#[tauri::command]
fn get_youtube() -> Value {
    igcore::youtube::load(&dir())
}

#[tauri::command]
async fn update_now() -> String {
    igcore::update_now(&dir()).await
}

#[tauri::command]
async fn analyse() -> String {
    igcore::analyse_now(&dir(), 90).await
}

#[tauri::command]
fn studio_info() -> Value {
    igcore::studio::info()
}

#[tauri::command]
fn studio_tool(tool: String, input: Value) -> Value {
    igcore::studio::tool(&tool, &input)
}

#[tauri::command]
fn studio_check(draft: String) -> Value {
    igcore::studio::check(&draft)
}

#[tauri::command]
async fn studio_write(writer: String, handle: Option<String>, brief: String, provider: Option<String>) -> Result<Value, String> {
    igcore::studio::write_with(&dir(), &writer, handle.as_deref(), &brief, provider.as_deref().filter(|p| !p.is_empty())).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn get_trends() -> Value {
    igcore::trends::load(&dir())
}

#[tauri::command]
async fn trends_scan() -> Result<Value, String> {
    igcore::trends::scan(&dir()).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn trends_search(query: String, cached: Option<bool>) -> Result<Value, String> {
    if cached == Some(true) { return Ok(igcore::trends::load_search(&dir(), &query)); }
    igcore::trends::search(&dir(), &query).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn get_threads() -> Value {
    igcore::threads::load(&dir())
}

#[tauri::command]
async fn auth(action: String, args: Value) -> Result<Value, String> {
    igcore::auth::action(&dir(), &action, &args).await.map_err(|e| e.to_string())
}

#[tauri::command]
async fn ai(action: String, args: Value) -> Result<Value, String> {
    igcore::ai::action(&dir(), &action, &args).await.map_err(|e| e.to_string())
}

#[tauri::command]
fn studio_voice(text: String) -> Result<(), String> {
    igcore::studio::save_voice(&text).map_err(|e| e.to_string())
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![get_reports, get_recommendations, ask, analyse, get_youtube, get_linkedin, update_now,
            studio_info, studio_tool, studio_check, studio_write, studio_voice, ai, get_trends, trends_scan, trends_search, auth, get_threads])
        .run(tauri::generate_context!())
        .expect("error while running Creator Pulse");
}
