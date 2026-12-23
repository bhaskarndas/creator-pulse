//! Threads connector (Meta's Threads API). Same output shape as LinkedIn: reports/threads/<username>/YYYY-MM.json, one folder per account.
//!
//! Setup (once): in the Meta app dashboard add the "Access the Threads API" use case with
//! threads_basic + threads_manage_insights, add your Threads account as a Threads tester and accept the
//! invite in the Threads app, then generate a user token there. Put it in .env as THREADS_TOKEN and the
//! use case's Threads app secret as THREADS_APP_SECRET, then run `igaudit threads-token` once: it swaps the
//! 1-hour token for a 60-day one, and every pull after that refreshes it, so it never runs out.

use anyhow::{anyhow, bail, Result};
use chrono::{Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}};

use crate::youtube::set_env_line;
use crate::{ist, Settings};

fn host(s: &Settings) -> String { format!("https://{}/v1.0", s.get("THREADS_API_HOST").unwrap_or("graph.threads.net")) }

/// Token slots in .env: THREADS_TOKEN (first account), THREADS_TOKEN_2 (second account).
pub const SLOTS: [&str; 2] = ["THREADS_TOKEN", "THREADS_TOKEN_2"];

fn slots(s: &Settings) -> Vec<&'static str> { SLOTS.iter().copied().filter(|k| s.get(k).is_some()).collect() }

pub fn configured(dir: &Path) -> bool {
    Settings::load(dir).map(|s| !slots(&s).is_empty()).unwrap_or(false)
}

async fn get(s: &Settings, token: &str, path: &str, q: &[(&str, String)]) -> Result<Value> {
    let r = reqwest::Client::new().get(format!("{}/{path}", host(s))).query(q).query(&[("access_token", token)]).send().await?;
    let v: Value = r.json().await?;
    if let Some(e) = v.get("error") {
        let m = e["message"].as_str().unwrap_or("Threads API error");
        if e["code"] == 190 { bail!("Threads token expired or revoked: {m} — generate a new one and run `igaudit threads-token`"); }
        bail!("Threads: {m}");
    }
    Ok(v)
}

/// Swap a short-lived token for a 60-day one (needs THREADS_APP_SECRET), or refresh a long-lived one.
pub async fn refresh(dir: &Path) -> Result<String> {
    let s = Settings::load(dir)?;
    let ks = slots(&s);
    if ks.is_empty() { return Err(anyhow!("Add THREADS_TOKEN (and THREADS_TOKEN_2 for a second account) to .env first")); }
    let mut out = vec![];
    for k in ks { out.push(format!("{k}: {}", refresh_one(dir, k).await?)); }
    Ok(out.join("\n"))
}

async fn refresh_one(dir: &Path, key: &str) -> Result<String> {
    let s = Settings::load(dir)?;
    let token = s.get(key).ok_or_else(|| anyhow!("Add {key} to .env first"))?.to_string();
    let base = format!("https://{}", s.get("THREADS_API_HOST").unwrap_or("graph.threads.net"));
    let h = reqwest::Client::new();
    // try refresh (works for long-lived tokens older than 24h), else exchange (short-lived)
    let v: Value = h.get(format!("{base}/refresh_access_token")).query(&[("grant_type", "th_refresh_token"), ("access_token", token.as_str())]).send().await?.json().await?;
    let v = if v["access_token"].is_string() { v } else if let Some(secret) = s.get("THREADS_APP_SECRET") {
        h.get(format!("{base}/access_token")).query(&[("grant_type", "th_exchange_token"), ("client_secret", secret), ("access_token", token.as_str())]).send().await?.json().await?
    } else { v };
    match v["access_token"].as_str() {
        Some(t) => {
            set_env_line(dir, key, t)?;
            let days = v["expires_in"].as_i64().unwrap_or(0) / 86400;
            Ok(format!("✓ Threads token saved (valid ~{days} days, refreshed on every pull)"))
        }
        None => Ok(format!("• Threads token not renewed: {}", v["error"]["message"].as_str().unwrap_or("keeping the current one"))),
    }
}

fn root(dir: &Path) -> PathBuf { dir.join("reports").join("threads") }
fn out(dir: &Path, user: &str, ym: &str) -> PathBuf { root(dir).join(user).join(format!("{ym}.json")) }

/// True if some connected account has no file for this month yet.
pub fn missing(dir: &Path, ym: &str) -> bool {
    let n = Settings::load(dir).map(|s| slots(&s).len()).unwrap_or(0);
    let have = fs::read_dir(root(dir)).into_iter().flatten().flatten().filter(|e| e.path().join(format!("{ym}.json")).exists()).count();
    have < n
}

/// Pull one month for every connected Threads account. Returns one report per account.
pub async fn monthly(dir: &Path, ym: &str) -> Result<Value> {
    let s = Settings::load(dir)?;
    let ks = slots(&s);
    if ks.is_empty() { return Err(anyhow!("Add THREADS_TOKEN to .env (see `igaudit threads-token`)")); }
    let mut all = vec![];
    for k in ks { all.push(monthly_one(dir, k, ym).await.map_err(|e| anyhow!("{k}: {e}"))?); }
    Ok(Value::Array(all))
}

async fn monthly_one(dir: &Path, key: &str, ym: &str) -> Result<Value> {
    let _ = refresh_one(dir, key).await; // keep the token alive; harmless if it is already fresh
    let s = Settings::load(dir)?;
    let token = s.get(key).ok_or_else(|| anyhow!("{key} missing"))?.to_string();
    let first = NaiveDate::parse_from_str(&format!("{ym}-01"), "%Y-%m-%d").map_err(|_| anyhow!("month must be YYYY-MM"))?;
    let next = first.checked_add_months(chrono::Months::new(1)).unwrap();
    let now = Utc::now();
    let ts = |d: NaiveDate| ist().from_local_datetime(&d.and_time(NaiveTime::MIN)).unwrap().timestamp();
    let (since, until) = (ts(first), ts(next).min(now.timestamp()));

    let me = get(&s, &token, "me", &[("fields", "id,username,name,threads_biography".into())]).await?;
    let uid = me["id"].as_str().ok_or_else(|| anyhow!("Threads didn't return your user id"))?.to_string();

    // account insights: views (daily series), likes/replies/reposts/quotes (totals), followers (lifetime)
    let ins = get(&s, &token, &format!("{uid}/threads_insights"), &[("metric", "views,likes,replies,reposts,quotes".into()), ("since", since.to_string()), ("until", until.to_string())]).await?;
    let mut totals = serde_json::Map::new();
    let mut daily: Vec<Value> = vec![];
    for m in ins["data"].as_array().into_iter().flatten() {
        let name = m["name"].as_str().unwrap_or("").to_string();
        if let Some(vals) = m["values"].as_array() {
            let sum: f64 = vals.iter().filter_map(|x| x["value"].as_f64()).sum();
            totals.insert(name.clone(), json!(sum));
            if name == "views" {
                daily = vals.iter().map(|x| json!({"date": x["end_time"].as_str().unwrap_or("").chars().take(10).collect::<String>(), "views": x["value"]})).collect();
            }
        } else if let Some(v) = m["total_value"]["value"].as_f64() { totals.insert(name, json!(v)); }
    }
    let fol = get(&s, &token, &format!("{uid}/threads_insights"), &[("metric", "followers_count".into())]).await.ok();
    let followers = fol.and_then(|f| f["data"][0]["total_value"]["value"].as_f64());

    // posts published this month, with their own insights
    let mut posts = vec![];
    let mut url = Some(format!("{uid}/threads"));
    let mut q = vec![("fields", "id,text,timestamp,permalink,media_type,is_quote_post".to_string()), ("since", since.to_string()), ("until", until.to_string()), ("limit", "50".into())];
    while let Some(path) = url.take() {
        let page = get(&s, &token, &path, &q).await?;
        for p in page["data"].as_array().into_iter().flatten() { posts.push(p.clone()); }
        if let Some(after) = page["paging"]["cursors"]["after"].as_str() {
            if page["paging"]["next"].is_string() && posts.len() < 300 { url = Some(format!("{uid}/threads")); q.retain(|(k, _)| *k != "after"); q.push(("after", after.to_string())); }
        }
    }
    let mut rows = vec![];
    for p in &posts {
        let id = p["id"].as_str().unwrap_or("");
        let mi = get(&s, &token, &format!("{id}/insights"), &[("metric", "views,likes,replies,reposts,quotes,shares".into())]).await.unwrap_or(json!({}));
        let mut m = serde_json::Map::new();
        for x in mi["data"].as_array().into_iter().flatten() {
            m.insert(x["name"].as_str().unwrap_or("").into(), x["values"][0]["value"].clone());
        }
        let n = |k: &str| m.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let eng = n("likes") + n("replies") + n("reposts") + n("quotes") + n("shares");
        rows.push(json!({"id": id, "url": p["permalink"], "published": p["timestamp"].as_str().unwrap_or("").chars().take(10).collect::<String>(),
            "type": p["media_type"], "text": p["text"].as_str().unwrap_or("").chars().take(200).collect::<String>(),
            "views": n("views"), "likes": n("likes"), "replies": n("replies"), "reposts": n("reposts"), "quotes": n("quotes"), "shares": n("shares"), "engagements": eng}));
    }
    rows.sort_by(|a, b| b["views"].as_f64().unwrap_or(0.0).total_cmp(&a["views"].as_f64().unwrap_or(0.0)));

    let f = |k: &str| totals.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let eng = f("likes") + f("replies") + f("reposts") + f("quotes");
    let views = f("views");
    let last = (next - Duration::days(1)).min(now.with_timezone(&ist()).date_naive());
    let v = json!({
        "month": ym, "account": {"username": me["username"], "name": me["name"], "bio": me["threads_biography"]},
        "period": {"start": first.format("%Y-%m-%d").to_string(), "end": last.format("%Y-%m-%d").to_string()},
        "fetched_at": now.with_timezone(&ist()).to_rfc3339(), "partial": first.year() == last.year() && first.month() == last.month() && last < next - Duration::days(1),
        "totals": {"followers": followers, "views": views, "likes": f("likes"), "replies": f("replies"), "reposts": f("reposts"), "quotes": f("quotes"),
                   "engagements": eng, "posts": rows.len(), "engagement_rate": if views > 0.0 { Some(eng / views * 100.0) } else { None }},
        "daily": daily, "posts": rows,
    });
    let user: String = me["username"].as_str().unwrap_or("account").chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.').collect();
    let p = out(dir, &user, ym);
    fs::create_dir_all(p.parent().unwrap())?;
    fs::write(&p, serde_json::to_string_pretty(&v)?)?;
    Ok(v)
}

pub fn load(dir: &Path) -> Value {
    let d = root(dir);
    let mut files: Vec<PathBuf> = vec![];
    for e in fs::read_dir(&d).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() { files.extend(fs::read_dir(&p).into_iter().flatten().flatten().map(|e| e.path())); } else { files.push(p); }
    }
    files.retain(|p| p.extension().is_some_and(|e| e == "json"));
    files.sort();
    let months: Vec<Value> = files.iter().filter_map(|p| serde_json::from_str(&fs::read_to_string(p).ok()?).ok()).collect();
    json!({"configured": configured(dir), "months": months})
}
