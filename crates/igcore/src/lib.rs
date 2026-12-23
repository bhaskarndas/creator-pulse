//! igcore — Instagram Graph API audit library.
//!
//! * `monthly`  — one calendar month of account + per-post insights → reports/YYYY-MM.json
//! * `deep`     — profile, every post (full caption, hashtags, format, Reel watch metrics,
//!                comments) + thumbnails → reports/deep/<user>.json (+ /thumbs)
//! * `csv`      — flatten monthly reports → reports/monthly.csv, reports/posts.csv
//! * `refresh`  — extend the access token(s) in .env by ~60 days
//! * `ask`      — send a question + the latest data to Claude (needs ANTHROPIC_API_KEY in .env)
//!
//! Reads settings from `.env` in the repo folder (never printed). Read-only on Instagram.

pub mod analyze;
pub mod youtube;
pub mod linkedin;
pub mod ai;
pub mod trends;
pub mod auth;
pub mod threads;
pub mod studio;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, TimeZone, Utc};
use regex::Regex;
use serde_json::{json, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs,
    path::{Path, PathBuf},
};

pub fn ist() -> FixedOffset {
    FixedOffset::east_opt(5 * 3600 + 30 * 60).unwrap()
}

// ---------------------------------------------------------------- paths & settings

/// The ig-audit folder: $IG_AUDIT_DIR, else the nearest parent of the current folder holding
/// `.env` or `reports/`, else ~/rust_projects/creator-pulse.
pub fn repo_dir() -> PathBuf {
    if let Ok(d) = env::var("IG_AUDIT_DIR") {
        return PathBuf::from(d);
    }
    if let Ok(mut d) = env::current_dir() {
        loop {
            if d.join(".env").exists() || d.join("reports").is_dir() {
                return d;
            }
            if !d.pop() {
                break;
            }
        }
    }
    PathBuf::from(env::var("HOME").unwrap_or_default()).join("rust_projects").join("creator-pulse")
}

#[derive(Clone, Debug, Default)]
pub struct Settings(pub BTreeMap<String, String>);

impl Settings {
    pub fn load(dir: &Path) -> Result<Self> {
        let text = fs::read_to_string(dir.join(".env"))
            .with_context(|| format!("missing .env in {} — copy .env.example and fill it in", dir.display()))?;
        let mut m = BTreeMap::new();
        for line in text.lines() {
            let l = line.trim();
            if l.is_empty() || l.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = l.split_once('=') {
                m.insert(k.trim().to_string(), v.trim().to_string());
            }
        }
        Ok(Self(m))
    }
    pub fn get(&self, k: &str) -> Option<&str> {
        self.0.get(k).map(String::as_str).filter(|v| !v.is_empty())
    }
    pub fn host(&self) -> String {
        self.get("IG_API_HOST").unwrap_or("graph.facebook.com").to_string()
    }
    /// (label, account id or "me", token) for every IG_ID_<NAME> / IG_TOKEN_<NAME>.
    pub fn handles(&self) -> Vec<(String, String, String)> {
        let shared = self.get("IG_TOKEN").unwrap_or_default().to_string();
        let names: BTreeSet<String> = self
            .0
            .iter()
            .filter(|(k, v)| !v.is_empty() && (k.starts_with("IG_TOKEN_") || k.starts_with("IG_ID_")))
            .filter_map(|(k, _)| k.splitn(3, '_').nth(2).map(str::to_string))
            .collect();
        names
            .into_iter()
            .map(|n| {
                let id = self.get(&format!("IG_ID_{n}")).unwrap_or("me").to_string();
                let tok = self.get(&format!("IG_TOKEN_{n}")).map(str::to_string).unwrap_or_else(|| shared.clone());
                (n.to_lowercase(), id, tok)
            })
            .collect()
    }
}

// ---------------------------------------------------------------- Graph API client

pub struct Api {
    http: reqwest::Client,
    base: String,
}

impl Api {
    pub fn new(s: &Settings) -> Self {
        let ver = s.get("IG_API_VERSION").unwrap_or("v24.0");
        Self { http: reqwest::Client::new(), base: format!("https://{}/{}", s.host(), ver) }
    }

    pub async fn get(&self, path: &str, token: &str, params: &[(&str, String)]) -> Result<Value> {
        let mut q: Vec<(&str, String)> = params.to_vec();
        q.push(("access_token", token.to_string()));
        let v: Value = self.http.get(format!("{}/{}", self.base, path)).query(&q).send().await?.json().await?;
        check(v, path)
    }

    /// Follow a `paging.next` URL (it already carries the token).
    pub async fn get_url(&self, url: &str) -> Result<Value> {
        let v: Value = self.http.get(url).send().await?.json().await?;
        check(v, "paging")
    }

    pub async fn bytes(&self, url: &str) -> Option<Vec<u8>> {
        let r = self.http.get(url).send().await.ok()?;
        if !r.status().is_success() {
            return None;
        }
        r.bytes().await.ok().map(|b| b.to_vec())
    }
}

fn check(v: Value, what: &str) -> Result<Value> {
    if let Some(e) = v.get("error") {
        bail!("{what}: {}", e.get("message").and_then(Value::as_str).unwrap_or("API error"));
    }
    Ok(v)
}

fn parse_ts(s: &str) -> Option<DateTime<FixedOffset>> {
    DateTime::parse_from_str(s, "%Y-%m-%dT%H:%M:%S%z").ok()
}

/// Every media item newer than `since` (and not newer than `until`, if given), newest first.
async fn media_between(api: &Api, id: &str, tok: &str, fields: &str, since: DateTime<FixedOffset>, until: Option<DateTime<FixedOffset>>) -> Result<Vec<Value>> {
    let mut out = vec![];
    let mut page = api.get(&format!("{id}/media"), tok, &[("fields", fields.into()), ("limit", "50".into())]).await?;
    loop {
        let mut stop = false;
        for m in page["data"].as_array().cloned().unwrap_or_default() {
            let ts = m["timestamp"].as_str().and_then(parse_ts);
            match ts {
                Some(t) if t < since => {
                    stop = true;
                    break;
                }
                Some(t) if until.is_some_and(|u| t > u) => {}
                _ => out.push(m),
            }
        }
        match page["paging"]["next"].as_str() {
            Some(next) if !stop => page = api.get_url(next).await?,
            _ => break,
        }
    }
    Ok(out)
}

/// Insights for one media item; asks for all metrics at once, then one by one if Meta rejects a metric.
async fn media_insights(api: &Api, mid: &str, tok: &str, metrics: &[&str]) -> Value {
    let to_obj = |v: &Value| -> Map<String, Value> {
        v["data"].as_array().into_iter().flatten()
            .filter_map(|i| Some((i["name"].as_str()?.to_string(), i["values"][0]["value"].clone())))
            .collect()
    };
    if let Ok(v) = api.get(&format!("{mid}/insights"), tok, &[("metric", metrics.join(","))]).await {
        return Value::Object(to_obj(&v));
    }
    let mut m = Map::new();
    for metric in metrics {
        if let Ok(v) = api.get(&format!("{mid}/insights"), tok, &[("metric", metric.to_string())]).await {
            m.extend(to_obj(&v));
        }
    }
    Value::Object(m)
}

fn is_reel(m: &Value) -> bool {
    m["media_product_type"] == "REELS"
}

// ---------------------------------------------------------------- monthly

pub fn this_month() -> String {
    Utc::now().with_timezone(&ist()).format("%Y-%m").to_string()
}

pub fn last_month() -> String {
    let today = Utc::now().with_timezone(&ist()).date_naive();
    let first = today.with_day(1).unwrap();
    (first - Duration::days(1)).format("%Y-%m").to_string()
}

fn month_bounds(ym: &str) -> Result<(DateTime<FixedOffset>, DateTime<FixedOffset>)> {
    let first = NaiveDate::parse_from_str(&format!("{ym}-01"), "%Y-%m-%d").context("month must be YYYY-MM")?;
    let next = if first.month() == 12 {
        NaiveDate::from_ymd_opt(first.year() + 1, 1, 1).unwrap()
    } else {
        NaiveDate::from_ymd_opt(first.year(), first.month() + 1, 1).unwrap()
    };
    let start = ist().from_local_datetime(&first.and_hms_opt(0, 0, 0).unwrap()).unwrap();
    let end = ist().from_local_datetime(&next.and_hms_opt(0, 0, 0).unwrap()).unwrap() - Duration::seconds(1);
    // current month: stop at "now" (month to date)
    let end = end.min(Utc::now().with_timezone(&ist()));
    Ok((start, end))
}

const TOTALS: &[&str] = &["reach", "views", "accounts_engaged", "total_interactions", "likes", "comments",
    "saves", "shares", "profile_views", "profile_links_taps", "website_clicks"];

async fn audit_account(api: &Api, id: &str, tok: &str, ym: &str) -> Result<Value> {
    let (start, end) = month_bounds(ym)?;
    let span = [("period", "day".to_string()), ("metric_type", "total_value".to_string()),
        ("since", start.timestamp().to_string()), ("until", (end.timestamp() + 1).to_string())];
    let profile = api.get(id, tok, &[("fields", "username,name,biography,followers_count,media_count,website".into())]).await?;

    let mut totals = Map::new();
    let mut errs = Map::new();
    for m in TOTALS {
        let mut p = span.to_vec();
        p.push(("metric", m.to_string()));
        match api.get(&format!("{id}/insights"), tok, &p).await {
            Ok(v) => { totals.insert(m.to_string(), v["data"][0]["total_value"]["value"].clone()); }
            Err(e) => { totals.insert(m.to_string(), Value::Null); errs.insert(m.to_string(), e.to_string().into()); }
        }
    }
    if !errs.is_empty() {
        totals.insert("_errors".into(), Value::Object(errs));
    }

    let mut follows = Map::new();
    let mut p = span.to_vec();
    p.push(("metric", "follows_and_unfollows".into()));
    p.push(("breakdown", "follow_type".into()));
    match api.get(&format!("{id}/insights"), tok, &p).await {
        Ok(v) => {
            for b in v["data"][0]["total_value"]["breakdowns"].as_array().into_iter().flatten() {
                for r in b["results"].as_array().into_iter().flatten() {
                    if let Some(k) = r["dimension_values"][0].as_str() {
                        follows.insert(k.to_lowercase(), r["value"].clone());
                    }
                }
            }
            if follows.is_empty() {
                follows.insert("_error".into(), "not available (accounts under 100 followers)".into());
            }
        }
        Err(e) => { follows.insert("_error".into(), e.to_string().into()); }
    }

    let fields = "id,caption,media_type,media_product_type,permalink,timestamp,like_count,comments_count";
    let mut posts = media_between(api, id, tok, fields, start, Some(end)).await?;
    for m in posts.iter_mut() {
        let metrics: &[&str] = if is_reel(m) {
            &["reach", "saved", "shares", "total_interactions", "views"]
        } else {
            &["reach", "saved", "shares", "total_interactions", "views", "profile_visits"]
        };
        let ins = media_insights(api, m["id"].as_str().unwrap_or_default(), tok, metrics).await;
        m["insights"] = ins;
        let cap: String = m["caption"].as_str().unwrap_or_default().chars().take(140).collect();
        m["caption"] = cap.into();
    }
    let reels = posts.iter().filter(|p| is_reel(p)).count();
    let best = posts.iter().max_by_key(|p| p["insights"]["reach"].as_i64().unwrap_or(0)).map(|b| json!({
        "permalink": b["permalink"], "caption": b["caption"], "type": b["media_product_type"], "insights": b["insights"]
    }));

    Ok(json!({
        "month": ym,
        "fetched_at": Utc::now().with_timezone(&ist()).to_rfc3339(),
        "username": profile["username"], "followers_now": profile["followers_count"],
        "media_count": profile["media_count"], "bio": profile["biography"],
        "follows": follows, "totals": totals,
        "posts_published": posts.len(), "reels_published": reels,
        "best_post": best, "posts": posts,
    }))
}

pub async fn monthly(dir: &Path, ym: &str) -> Result<PathBuf> {
    let s = Settings::load(dir)?;
    let api = Api::new(&s);
    let mut accounts = vec![];
    for (label, id, tok) in s.handles() {
        match audit_account(&api, &id, &tok, ym).await {
            Ok(mut a) => {
                println!("✓ {label} (@{})", a["username"].as_str().unwrap_or("?"));
                a["label"] = label.into();
                accounts.push(a);
            }
            Err(e) => {
                println!("✗ {label}: {e}");
                accounts.push(json!({"label": label, "error": e.to_string()}));
            }
        }
    }
    let out = dir.join("reports").join(format!("{ym}.json"));
    fs::create_dir_all(out.parent().unwrap())?;
    let now = Utc::now().with_timezone(&ist());
    fs::write(&out, serde_json::to_string_pretty(&json!({"month": ym, "accounts": accounts,
        "as_of": now.to_rfc3339(), "partial": ym == this_month()}))?)?;
    Ok(out)
}

/// "Update now": month-to-date for every connected platform (plus last month if it's missing).
pub async fn update_now(dir: &Path) -> String {
    let mut log = vec![];
    let (cur, prev) = (this_month(), last_month());
    let mut months = vec![cur.clone()];
    if !dir.join("reports").join(format!("{prev}.json")).exists() { months.insert(0, prev.clone()); }
    for ym in &months {
        match monthly(dir, ym).await {
            Ok(_) => log.push(format!("✓ Instagram {ym}{}", if *ym == cur { " (to date)" } else { "" })),
            Err(e) => log.push(format!("✗ Instagram {ym}: {e}")),
        }
    }
    if let Err(e) = csv(dir) { log.push(format!("• CSV not rebuilt: {e}")); }
    if youtube::configured(dir) {
        let mut yms = vec![cur.clone()];
        if !dir.join("reports").join("youtube").join(format!("{prev}.json")).exists() { yms.insert(0, prev.clone()); }
        for ym in &yms {
            match youtube::monthly(dir, ym).await {
                Ok(_) => log.push(format!("✓ YouTube {ym}")),
                Err(e) => log.push(format!("• YouTube {ym}: {e}")),
            }
        }
    }
    if threads::configured(dir) {
        let mut tms = vec![cur.clone()];
        if !dir.join("reports").join("threads").join(format!("{prev}.json")).exists() { tms.insert(0, prev.clone()); }
        for ym in &tms {
            match threads::monthly(dir, ym).await {
                Ok(_) => log.push(format!("✓ Threads {ym}")),
                Err(e) => log.push(format!("• Threads {ym}: {e}")),
            }
        }
    }
    if linkedin::configured(dir) {
        match linkedin::monthly(dir, &cur).await {
            Ok(()) => log.push(format!("✓ LinkedIn {cur}")),
            Err(e) => log.push(format!("• LinkedIn {cur}: {e}")),
        }
    } else {
        match linkedin::import(dir) {
            Ok(v) => log.push(format!("✓ LinkedIn: {} export(s) imported (month-to-date needs a fresh export until the API is approved)", v.len())),
            Err(_) => log.push("• LinkedIn: no new export (until the API is approved, month-to-date comes from an export)".into()),
        }
    }
    log.join("\n")
}

// ---------------------------------------------------------------- refresh tokens

pub async fn refresh(dir: &Path) -> Result<()> {
    let s = Settings::load(dir)?;
    let host = s.host();
    let http = reqwest::Client::new();
    let path = dir.join(".env");
    let text = fs::read_to_string(&path)?;
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    for line in lines.iter_mut() {
        let Some((k, tok)) = line.split_once('=').map(|(a, b)| (a.trim().to_string(), b.trim().to_string())) else { continue };
        if !k.starts_with("IG_TOKEN") || tok.is_empty() {
            continue;
        }
        let v: Value = if host.contains("facebook") {
            let (Some(id), Some(secret)) = (s.get("META_APP_ID"), s.get("META_APP_SECRET")) else {
                println!("✗ {k}: META_APP_ID / META_APP_SECRET missing in .env");
                continue;
            };
            http.get(format!("https://{host}/oauth/access_token"))
                .query(&[("grant_type", "fb_exchange_token"), ("client_id", id), ("client_secret", secret), ("fb_exchange_token", &tok)])
                .send().await?.json().await?
        } else {
            http.get(format!("https://{host}/refresh_access_token"))
                .query(&[("grant_type", "ig_refresh_token"), ("access_token", &tok)])
                .send().await?.json().await?
        };
        match v["access_token"].as_str() {
            Some(new) => { *line = format!("{k}={new}"); println!("✓ refreshed {k}"); }
            None => println!("✗ {k}: {}", v["error"]["message"].as_str().unwrap_or("refresh failed")),
        }
    }
    fs::write(&path, lines.join("\n") + "\n")?;
    Ok(())
}

// ---------------------------------------------------------------- deep pull

fn fmt_label(m: &Value) -> &'static str {
    if is_reel(m) { "Reel" } else if m["media_type"] == "CAROUSEL_ALBUM" { "Carousel" } else if m["media_type"] == "VIDEO" { "Video" } else { "Image" }
}

async fn deep_account(api: &Api, dir: &Path, id: &str, tok: &str, days: i64) -> Result<(String, usize)> {
    let since = Utc::now().with_timezone(&ist()) - Duration::days(days);
    let profile = api.get(id, tok, &[("fields", "username,name,biography,website,followers_count,follows_count,media_count,profile_picture_url".into())]).await?;
    let user = profile["username"].as_str().ok_or_else(|| anyhow!("no username"))?.to_string();
    let tdir = dir.join("reports").join("deep").join(&user).join("thumbs");
    fs::create_dir_all(&tdir)?;
    let mut prof = profile.clone();
    if let Some(url) = profile["profile_picture_url"].as_str() {
        if let Some(b) = api.bytes(url).await {
            fs::write(tdir.join("_profile.jpg"), b)?;
            prof["profile_picture_file"] = "_profile.jpg".into();
        }
    }
    prof.as_object_mut().unwrap().remove("profile_picture_url"); // signed URL expires; file kept instead

    let tag = Regex::new(r"#(\w+)").unwrap();
    let fields = "id,caption,media_type,media_product_type,permalink,timestamp,like_count,comments_count,thumbnail_url,media_url";
    let mut posts = vec![];
    for m in media_between(api, id, tok, fields, since, None).await? {
        let mid = m["id"].as_str().unwrap_or_default().to_string();
        let cap = m["caption"].as_str().unwrap_or_default().to_string();
        let hook = cap.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_string();
        let metrics: Vec<&str> = if is_reel(&m) {
            vec!["reach", "views", "saved", "shares", "total_interactions", "likes", "comments",
                 "ig_reels_avg_watch_time", "ig_reels_video_view_total_time", "reels_skip_rate"]
        } else {
            vec!["reach", "views", "saved", "shares", "total_interactions", "likes", "comments", "profile_visits", "follows"]
        };
        let insights = media_insights(api, &mid, tok, &metrics).await;
        let comments = if m["comments_count"].as_i64().unwrap_or(0) > 0 {
            api.get(&format!("{mid}/comments"), tok, &[("fields", "text,timestamp,like_count".into()), ("limit", "50".into())]).await
                .map(|v| v["data"].as_array().cloned().unwrap_or_default().into_iter()
                    .map(|c| json!({"text": c["text"], "likes": c["like_count"], "at": c["timestamp"]})).collect::<Vec<_>>())
                .unwrap_or_default()
        } else { vec![] };
        let img = m["thumbnail_url"].as_str().or(if m["media_type"] == "IMAGE" { m["media_url"].as_str() } else { None });
        let mut thumb = Value::Null;
        if let Some(url) = img {
            if let Some(b) = api.bytes(url).await {
                let name = format!("{mid}.jpg");
                fs::write(tdir.join(&name), b)?;
                thumb = name.into();
            }
        }
        posts.push(json!({
            "id": mid, "permalink": m["permalink"], "timestamp": m["timestamp"], "format": fmt_label(&m),
            "media_type": m["media_type"], "product_type": m["media_product_type"],
            "caption": cap, "hook_line": hook, "caption_words": cap.split_whitespace().count(),
            "hashtags": tag.captures_iter(&cap).map(|c| c[1].to_string()).collect::<Vec<_>>(),
            "likes": m["like_count"], "comments_count": m["comments_count"],
            "insights": insights, "comments": comments, "thumb_file": thumb,
        }));
    }
    let n = posts.len();
    let data = json!({
        "fetched_at": Utc::now().with_timezone(&ist()).to_rfc3339(), "days": days,
        "profile": prof, "posts": posts,
        "not_available_from_api": ["story highlights",
            "video frames/audio (first 3 seconds judged from hook line, thumbnail and Reel watch/skip metrics)"],
    });
    fs::write(dir.join("reports").join("deep").join(format!("{user}.json")), serde_json::to_string_pretty(&data)?)?;
    Ok((user, n))
}

pub async fn deep(dir: &Path, days: i64) -> Result<()> {
    let s = Settings::load(dir)?;
    let api = Api::new(&s);
    for (label, id, tok) in s.handles() {
        match deep_account(&api, dir, &id, &tok, days).await {
            Ok((u, n)) => println!("✓ @{u}: {n} posts from the last {days} days → reports/deep/{u}.json"),
            Err(e) => println!("✗ {label}: {e}"),
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- reading what's on disk

fn month_files(dir: &Path) -> Vec<PathBuf> {
    let re = Regex::new(r"^\d{4}-\d{2}\.json$").unwrap();
    let mut v: Vec<PathBuf> = fs::read_dir(dir.join("reports")).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| re.is_match(n))).collect();
    v.sort();
    v
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(p).ok()?).ok()
}

pub fn load_reports(dir: &Path) -> Value {
    json!({ "months": month_files(dir).iter().filter_map(|p| read_json(p)).collect::<Vec<_>>() })
}

pub fn load_recommendations(dir: &Path) -> Value {
    let mut out = vec![];
    if let Ok(rd) = fs::read_dir(dir.join("recommendations")) {
        let mut ps: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
        ps.sort();
        out = ps.iter().filter_map(|p| read_json(p)).collect();
    }
    json!({ "handles": out })
}

// ---------------------------------------------------------------- CSV export

fn cell(v: &Value) -> String {
    let s = match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    if s.contains([',', '"', '\n']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
}

pub fn csv(dir: &Path) -> Result<()> {
    let mcols = ["month", "handle", "followers", "reach", "views", "accounts_engaged", "interactions", "likes", "comments",
        "saves", "shares", "profile_views", "link_taps", "follows", "unfollows", "posts", "reels"];
    let pcols = ["post_id", "handle", "date", "type", "reach", "views", "interactions", "shares", "saves", "caption", "permalink"];
    let (mut mrows, mut prows) = (vec![mcols.join(",")], vec![pcols.join(",")]);
    for f in month_files(dir) {
        let Some(r) = read_json(&f) else { continue };
        for a in r["accounts"].as_array().into_iter().flatten().filter(|a| a.get("error").is_none()) {
            let h = Value::String(format!("@{}", a["username"].as_str().unwrap_or_default()));
            let t = &a["totals"];
            mrows.push([&r["month"], &h, &a["followers_now"], &t["reach"], &t["views"], &t["accounts_engaged"], &t["total_interactions"],
                &t["likes"], &t["comments"], &t["saves"], &t["shares"], &t["profile_views"], &t["profile_links_taps"],
                &a["follows"]["follower"], &a["follows"]["non_follower"], &a["posts_published"], &a["reels_published"]]
                .iter().map(|v| cell(v)).collect::<Vec<_>>().join(","));
            for p in a["posts"].as_array().into_iter().flatten() {
                let i = &p["insights"];
                let date = Value::String(p["timestamp"].as_str().unwrap_or_default().chars().take(10).collect());
                let typ = Value::String(if is_reel(p) { "Reel" } else { "Post" }.into());
                let cap = Value::String(p["caption"].as_str().unwrap_or_default().replace('\n', " ").chars().take(90).collect());
                prows.push([&p["id"], &h, &date, &typ, &i["reach"], &i["views"], &i["total_interactions"], &i["shares"], &i["saved"], &cap, &p["permalink"]]
                    .iter().map(|v| cell(v)).collect::<Vec<_>>().join(","));
            }
        }
    }
    let rep = dir.join("reports");
    fs::write(rep.join("monthly.csv"), mrows.join("\n") + "\n")?;
    fs::write(rep.join("posts.csv"), prows.join("\n") + "\n")?;
    println!("monthly.csv: {} rows\nposts.csv: {} rows", mrows.len() - 1, prows.len() - 1);
    Ok(())
}

// ---------------------------------------------------------------- AI advice (Claude)

const ADVISOR: &str = "You are Bhaskar's Instagram growth advisor. He runs @meditative_urban_monk (longevity fitness) \
and @healthy_homes_ambassador (building biology / healthy homes). Answer using ONLY the data provided: cite exact \
numbers and name specific posts by date and topic. No generic advice. If the data is too thin to conclude, say so \
and suggest a test. Be concise: short sections, bullet points, concrete next actions (hooks written out, formats, \
days/times, captions/CTAs).";

/// A compact view of the data for one handle (or all), small enough for one request.
fn context_for(dir: &Path, handle: Option<&str>) -> Value {
    let want = |u: &str| handle.map_or(true, |h| h.trim_start_matches('@').eq_ignore_ascii_case(u));
    let months: Vec<Value> = month_files(dir).iter().filter_map(|p| read_json(p)).map(|r| {
        let accts: Vec<Value> = r["accounts"].as_array().cloned().unwrap_or_default().into_iter()
            .filter(|a| want(a["username"].as_str().unwrap_or_default()))
            .map(|a| json!({"user": a["username"], "followers": a["followers_now"], "totals": a["totals"], "follows": a["follows"],
                "posts": a["posts_published"], "reels": a["reels_published"]}))
            .collect();
        json!({"month": r["month"], "accounts": accts})
    }).collect();
    let mut deep = vec![];
    if let Ok(rd) = fs::read_dir(dir.join("reports").join("deep")) {
        for p in rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")) {
            let Some(d) = read_json(&p) else { continue };
            if !want(d["profile"]["username"].as_str().unwrap_or_default()) { continue; }
            let posts: Vec<Value> = d["posts"].as_array().cloned().unwrap_or_default().into_iter().map(|q| json!({
                "date": q["timestamp"], "format": q["format"], "hook": q["hook_line"],
                "caption": q["caption"].as_str().unwrap_or_default().chars().take(400).collect::<String>(),
                "hashtags": q["hashtags"], "insights": q["insights"],
                "comments": q["comments"].as_array().cloned().unwrap_or_default().into_iter().take(8).map(|c| c["text"].clone()).collect::<Vec<_>>(),
            })).collect();
            deep.push(json!({"profile": d["profile"], "posts": posts}));
        }
    }
    json!({"monthly": months, "deep": deep, "recommendations": load_recommendations(dir)})
}

pub async fn ask(dir: &Path, question: &str, handle: Option<&str>) -> Result<String> {
    ask_with(dir, question, handle, None).await.map(|(t, _)| t)
}

/// Ask with a chosen AI provider (None = the default connection). Returns (answer, "Provider · model").
pub async fn ask_with(dir: &Path, question: &str, handle: Option<&str>, provider: Option<&str>) -> Result<(String, String)> {
    let ctx = context_for(dir, handle);
    ai::complete(dir, provider, ADVISOR, &format!("DATA (JSON):\n{ctx}\n\nQUESTION: {question}"), 2000).await
}

// ---------------------------------------------------------------- recommendations (Claude)

const RECOMMENDER: &str = "You are an Instagram growth analyst. You get one handle's computed analysis (aggregates by \
format, topic, hook style, CTA, weekday, hour block, hashtag lift, cadence, top/bottom posts, per-post metrics). \
Return ONLY a JSON object, no prose, with keys: summary (one sentence with the key numbers), fixes (5 strings, highest \
impact first), keep (3-4 strings), test (3-4 new content angles), tips (6 objects {text, why}; text = one action, why = \
the number behind it), schedule (array of {day, time, format} in IST). Every item must cite a number or a named post \
from the data. Use medians where one viral post skews means; say 'direction only' when n<5. No generic advice.";

/// Ask Claude to turn reports/deep/<user>.analysis.json into recommendations/<user>.json.
pub async fn recommend(dir: &Path) -> Result<Vec<String>> {
    let deep = dir.join("reports").join("deep");
    let out_dir = dir.join("recommendations");
    fs::create_dir_all(&out_dir)?;
    let mut done = vec![];
    for e in fs::read_dir(&deep)?.flatten() {
        let p = e.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()).filter(|n| n.ends_with(".analysis.json")) else { continue };
        let user = name.trim_end_matches(".analysis.json").to_string();
        let mut a = read_json(&p).ok_or_else(|| anyhow!("unreadable {name}"))?;
        // keep the request compact: per-post essentials only
        if let Some(posts) = a.get_mut("posts").and_then(Value::as_array_mut) {
            for q in posts.iter_mut() {
                if let Some(o) = q.as_object_mut() {
                    o.remove("caption");
                    o.remove("comment_texts");
                    o.remove("thumb_file");
                }
            }
        }
        let (text, who) = ai::complete(dir, None, RECOMMENDER, &format!("HANDLE: @{user}\nANALYSIS:\n{a}"), 2500).await?;
        let start = text.find('{').ok_or_else(|| anyhow!("no JSON in Claude's answer for @{user}"))?;
        let end = text.rfind('}').ok_or_else(|| anyhow!("no JSON in Claude's answer for @{user}"))?;
        let mut rec: Value = serde_json::from_str(&text[start..=end]).context("Claude's JSON didn't parse")?;
        let path = out_dir.join(format!("{user}.json"));
        if let Some(prev) = read_json(&path) {
            if let Some(doc) = prev.get("doc") { rec["doc"] = doc.clone(); } // keep the link to the full written report
        }
        rec["handle"] = format!("@{user}").into();
        rec["model"] = who.into();
        rec["generated_at"] = Utc::now().with_timezone(&ist()).to_rfc3339().into();
        fs::write(&path, serde_json::to_string_pretty(&rec)?)?;
        done.push(user);
    }
    Ok(done)
}

/// The dashboard's "Analyse now": fresh deep pull → Rust analysis → Claude recommendations.
/// Returns a readable log of each step.
pub async fn analyse_now(dir: &Path, days: i64) -> String {
    let mut log = vec![];
    match deep(dir, days).await {
        Ok(()) => log.push(format!("✓ Fetched the last {days} days of posts")),
        Err(e) => { log.push(format!("✗ Fetch failed: {e}")); return log.join("\n"); }
    }
    match analyze::analyze(dir) {
        Ok(()) => log.push("✓ Computed metrics, topics and per-post verdicts".into()),
        Err(e) => { log.push(format!("✗ Analysis failed: {e}")); return log.join("\n"); }
    }
    match recommend(dir).await {
        Ok(users) => log.push(format!("✓ New recommendations for {}", users.iter().map(|u| format!("@{u}")).collect::<Vec<_>>().join(", "))),
        Err(e) => log.push(format!("• Recommendations not updated: {e}")),
    }
    log.join("\n")
}
