//! igaudit — Instagram audit command-line tool and local dashboard server.
//!
//!   igaudit monthly [YYYY-MM]        audit one month (default: last month) → reports/YYYY-MM.json
//!   igaudit refresh                  extend the access token(s) in .env
//!   igaudit csv                      rebuild reports/monthly.csv and posts.csv
//!   igaudit run-monthly              refresh + monthly + csv (what the 1st-of-month job runs)
//!   igaudit deep [--days 90]         full profile/post/comment pull → reports/deep/
//!   igaudit analyze                  compute post metrics + aggregates → reports/deep/*.analysis.json
//!   igaudit recommend                Claude turns each analysis into recommendations/<user>.json
//!   igaudit analyse-now              deep + analyze + recommend (what the dashboard button runs)
//!   igaudit ask "question" [--handle meditative_urban_monk]
//!   igaudit youtube-login            one-time Google sign-in for your YouTube channel
//!   igaudit youtube [YYYY-MM]        YouTube month (default: last month) → reports/youtube/YYYY-MM.json
//!   igaudit linkedin-import          read LinkedIn analytics exports in imports/linkedin/
//!   igaudit linkedin-login           one-time LinkedIn sign-in (needs an approved app)
//!   igaudit linkedin [YYYY-MM]       LinkedIn month via API → reports/linkedin/YYYY-MM.json
//!   igaudit update-now               month-to-date for all connected platforms
//!   igaudit ai                       list AI connections (connect them in the app: Settings → AI connections)
//!   igaudit trends [topic…]          Trend Radar: your watchlist, or any topic (research, trials, news, Instagram, YouTube, web)
//!   igaudit threads-token            swap THREADS_TOKEN for a 60-day token (then it auto-refreshes)
//!   igaudit threads [YYYY-MM]        Threads month → reports/threads/<user>/YYYY-MM.json
//!   igaudit serve [--port 8000]      dashboard at http://localhost:8000
//!   igaudit export                   write web/data.json for static hosting
//!
//! Run it from the ig-audit folder (or set IG_AUDIT_DIR).

use anyhow::Result;
use axum::{
    extract::State,
    http::{header, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use serde_json::{json, Value};
use std::{env, net::SocketAddr, path::PathBuf, sync::Arc};
use tower_http::services::ServeDir;

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let dir = igcore::repo_dir();
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    match cmd {
        "monthly" => {
            let ym = args.get(1).filter(|a| !a.starts_with('-')).cloned().unwrap_or_else(igcore::last_month);
            let out = igcore::monthly(&dir, &ym).await?;
            println!("Saved {}", out.display());
        }
        "refresh" => igcore::refresh(&dir).await?,
        "youtube-login" => igcore::youtube::login(&dir).await?,
        "youtube" => {
            let ym = args.get(1).filter(|a| !a.starts_with('-')).cloned().unwrap_or_else(igcore::last_month);
            igcore::youtube::monthly(&dir, &ym).await?;
        }
        "linkedin-import" => { igcore::linkedin::import(&dir)?; }
        "linkedin-login" => igcore::linkedin::login(&dir).await?,
        "linkedin" => {
            let ym = args.get(1).filter(|a| !a.starts_with('-')).cloned().unwrap_or_else(igcore::last_month);
            igcore::linkedin::monthly(&dir, &ym).await?;
        }
        "update-now" => println!("{}", igcore::update_now(&dir).await),
        "ai" => {
            let st = igcore::ai::status(&dir);
            for p in st["providers"].as_array().into_iter().flatten() {
                println!("{} {:<28} {}{}", if p["connected"] == true { "✓" } else { "·" }, p["name"].as_str().unwrap_or(""),
                    p["model"].as_str().unwrap_or(""), if p["default"] == true { "  (default)" } else { "" });
            }
        }
        "trends" => {
            let q = args.iter().skip(1).filter(|a| !a.starts_with("--")).cloned().collect::<Vec<_>>().join(" ");
            let v = if q.is_empty() { igcore::trends::scan(&dir).await? } else { igcore::trends::search(&dir, &q).await? };
            for src in v["sources"].as_array().into_iter().flatten() {
                println!("{} {:<24} {}", if src["ok"] == true { "✓" } else { "·" }, src["name"].as_str().unwrap_or(""),
                    src["count"].as_u64().map(|c| format!("{c} items")).unwrap_or_else(|| src["error"].as_str().unwrap_or("").to_string()));
            }
            for f in v["analysis"]["flashes"].as_array().into_iter().flatten().take(10) {
                println!("⚡ {}\n   {}", f["title"].as_str().unwrap_or(""), f["url"].as_str().unwrap_or(""));
            }
            if let Some(e) = v["analysis_error"].as_str() { println!("(no AI summary: {e})"); }
        }
        "threads-token" => println!("{}", igcore::threads::refresh(&dir).await?),
        "threads" => {
            let ym = args.get(1).filter(|a| !a.starts_with('-')).cloned().unwrap_or_else(igcore::this_month);
            let v = igcore::threads::monthly(&dir, &ym).await?;
            for a in v.as_array().into_iter().flatten() {
                println!("✓ Threads @{} {ym}: {} views, {} posts, {} followers", a["account"]["username"].as_str().unwrap_or(""), a["totals"]["views"], a["totals"]["posts"], a["totals"]["followers"]);
            }
        }
        "csv" => igcore::csv(&dir)?,
        "run-monthly" => {
            println!("=== {} ===", chrono_now());
            if let Err(e) = igcore::refresh(&dir).await { println!("refresh: {e}"); }
            let out = igcore::monthly(&dir, &igcore::last_month()).await?;
            println!("Saved {}", out.display());
            igcore::csv(&dir)?;
            if igcore::youtube::configured(&dir) {
                if let Err(e) = igcore::youtube::monthly(&dir, &igcore::last_month()).await { println!("youtube: {e}"); }
            }
            if igcore::linkedin::configured(&dir) {
                if let Err(e) = igcore::linkedin::monthly(&dir, &igcore::last_month()).await { println!("linkedin: {e}"); }
            }
            if let Err(e) = igcore::linkedin::import(&dir) { println!("linkedin import: {e}"); }
            if igcore::threads::configured(&dir) {
                if let Err(e) = igcore::threads::monthly(&dir, &igcore::last_month()).await { println!("threads: {e}"); }
            }
        }
        "deep" => {
            let days = flag(&args, "--days").and_then(|d| d.parse().ok()).unwrap_or(90);
            igcore::deep(&dir, days).await?;
        }
        "analyze" => igcore::analyze::analyze(&dir)?,
        "recommend" => { for u in igcore::recommend(&dir).await? { println!("✓ recommendations/{u}.json"); } }
        "analyse-now" => println!("{}", igcore::analyse_now(&dir, 90).await),
        "ask" => {
            let q = args.iter().skip(1).take_while(|a| !a.starts_with("--")).cloned().collect::<Vec<_>>().join(" ");
            if q.is_empty() { anyhow::bail!("usage: igaudit ask \"your question\" [--handle name]"); }
            println!("{}", igcore::ask(&dir, &q, flag(&args, "--handle").as_deref()).await?);
        }
        "export" => {
            let out = dir.join("web").join("data.json");
            std::fs::write(&out, json!({"months": igcore::load_reports(&dir)["months"], "recommendations": igcore::load_recommendations(&dir)["handles"]}).to_string())?;
            println!("Wrote {} — upload the web/ folder to any static host.", out.display());
        }
        "serve" => serve(dir, flag(&args, "--port").and_then(|p| p.parse().ok()).unwrap_or(8000)).await?,
        _ => println!("{}", include_str!("main.rs").lines().skip(2).take(23).map(|l| l.trim_start_matches("//!")).collect::<Vec<_>>().join("\n")),
    }
    Ok(())
}

fn chrono_now() -> String {
    std::process::Command::new("date").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

type Dir = Arc<PathBuf>;

async fn reports(State(d): State<Dir>) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], igcore::load_reports(&d).to_string())
}

async fn recommendations(State(d): State<Dir>) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], igcore::load_recommendations(&d).to_string())
}

async fn ask(State(d): State<Dir>, Json(body): Json<Value>) -> impl IntoResponse {
    let q = body["question"].as_str().unwrap_or_default().trim().to_string();
    if q.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "Type a question first."})));
    }
    let handle = body["handle"].as_str().filter(|h| *h != "all");
    match igcore::ask(&d, &q, handle).await {
        Ok(a) => (StatusCode::OK, Json(json!({"answer": a}))),
        Err(e) => (StatusCode::OK, Json(json!({"error": e.to_string()}))),
    }
}

async fn youtube(State(d): State<Dir>) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], igcore::youtube::load(&d).to_string())
}

async fn linkedin(State(d): State<Dir>) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], igcore::linkedin::load(&d).to_string())
}

async fn update(State(d): State<Dir>) -> impl IntoResponse {
    Json(json!({"log": igcore::update_now(&d).await}))
}

async fn analyse(State(d): State<Dir>) -> impl IntoResponse {
    Json(json!({"log": igcore::analyse_now(&d, 90).await}))
}

async fn studio(State(_): State<Dir>) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], igcore::studio::info().to_string())
}

async fn studio_tool(Json(body): Json<Value>) -> impl IntoResponse {
    Json(igcore::studio::tool(body["tool"].as_str().unwrap_or_default(), &body["input"]))
}

async fn studio_check(Json(body): Json<Value>) -> impl IntoResponse {
    Json(igcore::studio::check(body["draft"].as_str().unwrap_or_default()))
}

async fn studio_write(State(d): State<Dir>, Json(body): Json<Value>) -> impl IntoResponse {
    let writer = body["writer"].as_str().unwrap_or_default();
    let provider = body["provider"].as_str().filter(|p| !p.is_empty());
    match igcore::studio::write_with(&d, writer, body["handle"].as_str(), body["brief"].as_str().unwrap_or_default(), provider).await {
        Ok(v) => Json(v),
        Err(e) => Json(json!({"error": e.to_string()})),
    }
}

async fn trends(State(d): State<Dir>) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], igcore::trends::load(&d).to_string())
}

async fn trends_scan(State(d): State<Dir>) -> impl IntoResponse {
    match igcore::trends::scan(&d).await {
        Ok(v) => Json(v),
        Err(e) => Json(json!({"error": e.to_string()})),
    }
}

async fn trends_search(State(d): State<Dir>, Json(body): Json<Value>) -> impl IntoResponse {
    let q = body["query"].as_str().unwrap_or_default().to_string();
    let r = if body["cached"] == true { Ok(igcore::trends::load_search(&d, &q)) } else { igcore::trends::search(&d, &q).await };
    match r { Ok(v) => Json(v), Err(e) => Json(json!({"error": e.to_string()})) }
}

async fn threads(State(d): State<Dir>) -> impl IntoResponse {
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], igcore::threads::load(&d).to_string())
}

async fn auth(State(d): State<Dir>, axum::extract::Path(action): axum::extract::Path<String>, Json(body): Json<Value>) -> impl IntoResponse {
    match igcore::auth::action(&d, &action, &body).await {
        Ok(v) => Json(v),
        Err(e) => Json(json!({"error": e.to_string()})),
    }
}

async fn ai(State(d): State<Dir>, axum::extract::Path(action): axum::extract::Path<String>, Json(body): Json<Value>) -> impl IntoResponse {
    match igcore::ai::action(&d, &action, &body).await {
        Ok(v) => Json(v),
        Err(e) => Json(json!({"error": e.to_string()})),
    }
}

async fn studio_voice(Json(body): Json<Value>) -> impl IntoResponse {
    match igcore::studio::save_voice(body["text"].as_str().unwrap_or_default()) {
        Ok(()) => Json(json!({"ok": true})),
        Err(e) => Json(json!({"error": e.to_string()})),
    }
}

async fn serve(dir: PathBuf, port: u16) -> Result<()> {
    let web = dir.join("web");
    let app = Router::new()
        .route("/api/reports", get(reports))
        .route("/api/recommendations", get(recommendations))
        .route("/api/ask", post(ask))
        .route("/api/ai/:action", post(ai))
        .route("/api/auth/:action", post(auth))
        .route("/api/threads", get(threads))
        .route("/api/trends", get(trends))
        .route("/api/trends/scan", post(trends_scan))
        .route("/api/trends/search", post(trends_search))
        .route("/api/analyse", post(analyse))
        .route("/api/update", post(update))
        .route("/api/youtube", get(youtube))
        .route("/api/linkedin", get(linkedin))
        .route("/api/studio", get(studio))
        .route("/api/studio/tool", post(studio_tool))
        .route("/api/studio/check", post(studio_check))
        .route("/api/studio/write", post(studio_write))
        .route("/api/studio/voice", post(studio_voice))
        .with_state(Arc::new(dir))
        .fallback_service(ServeDir::new(web));
    let listener = tokio::net::TcpListener::bind(SocketAddr::from(([127, 0, 0, 1], port))).await?;
    println!("Instagram dashboard running at http://localhost:{port}  (Ctrl+C to stop)");
    axum::serve(listener, app).with_graceful_shutdown(async { tokio::signal::ctrl_c().await.ok(); }).await?;
    Ok(())
}
