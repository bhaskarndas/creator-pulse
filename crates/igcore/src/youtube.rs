//! YouTube connector: Google OAuth (installed-app loopback), YouTube Data API v3 and
//! YouTube Analytics API v2. Read-only scopes. Writes reports/youtube/YYYY-MM.json.
//!
//! .env keys: YT_CLIENT_ID, YT_CLIENT_SECRET (Desktop OAuth client), YT_REFRESH_TOKEN (set by `youtube-login`).

use anyhow::{anyhow, bail, Context, Result};
use chrono::{Duration, NaiveDate, Utc};
use serde_json::{json, Map, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::{Path, PathBuf},
};

use crate::{ist, Settings};

const SCOPES: &str = "https://www.googleapis.com/auth/youtube.readonly https://www.googleapis.com/auth/yt-analytics.readonly";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

fn client(s: &Settings) -> Result<(String, String)> {
    match (s.get("YT_CLIENT_ID"), s.get("YT_CLIENT_SECRET")) {
        (Some(i), Some(c)) => Ok((i.to_string(), c.to_string())),
        _ => bail!("Add YT_CLIENT_ID and YT_CLIENT_SECRET (Google Cloud → Credentials → OAuth client, Desktop app) to .env"),
    }
}

pub fn configured(dir: &Path) -> bool {
    Settings::load(dir).map(|s| s.get("YT_REFRESH_TOKEN").is_some()).unwrap_or(false)
}

pub(crate) fn set_env_line(dir: &Path, key: &str, value: &str) -> Result<()> {
    let path = dir.join(".env");
    let text = fs::read_to_string(&path).unwrap_or_default();
    let mut found = false;
    let mut lines: Vec<String> = text
        .lines()
        .map(|l| {
            if l.trim_start().starts_with(&format!("{key}=")) {
                found = true;
                format!("{key}={value}")
            } else {
                l.to_string()
            }
        })
        .collect();
    if !found {
        lines.push(format!("{key}={value}"));
    }
    fs::write(&path, lines.join("\n") + "\n")?;
    Ok(())
}

pub(crate) fn pct_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// One-time sign-in: opens Google in the browser, catches the redirect on 127.0.0.1,
/// exchanges the code and saves YT_REFRESH_TOKEN to .env. The token is never printed.
pub async fn login(dir: &Path) -> Result<()> {
    let s = Settings::load(dir)?;
    let (id, secret) = client(&s)?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let redirect = format!("http://127.0.0.1:{port}");
    let url = format!(
        "https://accounts.google.com/o/oauth2/v2/auth?client_id={}&redirect_uri={}&response_type=code&scope={}&access_type=offline&prompt=consent",
        pct_encode(&id), pct_encode(&redirect), pct_encode(SCOPES)
    );
    println!("Opening Google sign-in in your browser…\nIf it doesn't open, paste this link into your browser:\n{url}\n");
    let _ = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(&url).spawn();

    let (mut stream, _) = listener.accept()?;
    let mut first = String::new();
    BufReader::new(&stream).read_line(&mut first)?;
    let q = first.split_whitespace().nth(1).unwrap_or("").split_once('?').map(|x| x.1).unwrap_or("").to_string();
    let param = |k: &str| q.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(str::to_string);
    let ok = param("code").is_some();
    let page = if ok { "Creator Pulse is connected to YouTube. You can close this tab." } else { "Sign-in was cancelled or failed. Close this tab and try again." };
    let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><body style='font-family:system-ui;padding:40px'><h2>{page}</h2></body></html>");
    let code = param("code").ok_or_else(|| anyhow!("Google returned: {}", param("error").unwrap_or_else(|| "no code".into())))?;
    let code = code.replace("%2F", "/");

    let v: Value = reqwest::Client::new()
        .post(TOKEN_URL)
        .form(&[("code", code.as_str()), ("client_id", &id), ("client_secret", &secret), ("redirect_uri", &redirect), ("grant_type", "authorization_code")])
        .send().await?.json().await?;
    let refresh = v["refresh_token"].as_str().ok_or_else(|| anyhow!("no refresh token: {}", v["error_description"].as_str().unwrap_or("unknown error")))?;
    set_env_line(dir, "YT_REFRESH_TOKEN", refresh)?;
    println!("✓ Signed in. Saved YT_REFRESH_TOKEN to .env");
    Ok(())
}

struct Yt {
    http: reqwest::Client,
    token: String,
}

impl Yt {
    async fn new(s: &Settings) -> Result<Self> {
        let (id, secret) = client(s)?;
        let rt = s.get("YT_REFRESH_TOKEN").ok_or_else(|| anyhow!("Run `igaudit youtube-login` first"))?;
        let http = reqwest::Client::new();
        let v: Value = http.post(TOKEN_URL)
            .form(&[("client_id", id.as_str()), ("client_secret", &secret), ("refresh_token", rt), ("grant_type", "refresh_token")])
            .send().await?.json().await?;
        let token = v["access_token"].as_str()
            .ok_or_else(|| anyhow!("Google refused the saved sign-in ({}). Run `igaudit youtube-login` again.", v["error"].as_str().unwrap_or("?")))?
            .to_string();
        Ok(Self { http, token })
    }

    async fn get(&self, url: &str, q: &[(&str, String)]) -> Result<Value> {
        let v: Value = self.http.get(url).bearer_auth(&self.token).query(q).send().await?.json().await?;
        if let Some(e) = v.get("error") {
            bail!("{}", e["message"].as_str().unwrap_or("YouTube API error"));
        }
        Ok(v)
    }

    /// Analytics report → list of row objects keyed by column name.
    async fn report(&self, start: &str, end: &str, metrics: &str, dims: Option<&str>, extra: &[(&str, String)]) -> Result<Vec<Value>> {
        let mut q = vec![("ids", "channel==MINE".to_string()), ("startDate", start.into()), ("endDate", end.into()), ("metrics", metrics.into())];
        if let Some(d) = dims { q.push(("dimensions", d.into())); }
        q.extend_from_slice(extra);
        let v = self.get("https://youtubeanalytics.googleapis.com/v2/reports", &q).await?;
        let cols: Vec<String> = v["columnHeaders"].as_array().into_iter().flatten().filter_map(|c| c["name"].as_str().map(str::to_string)).collect();
        Ok(v["rows"].as_array().cloned().unwrap_or_default().into_iter().map(|r| {
            let m: Map<String, Value> = cols.iter().cloned().zip(r.as_array().cloned().unwrap_or_default()).collect();
            Value::Object(m)
        }).collect())
    }
}

/// ISO-8601 duration (PT1M5S) → seconds.
fn iso_secs(d: &str) -> i64 {
    let (mut total, mut num) = (0i64, String::new());
    for c in d.chars() {
        if c.is_ascii_digit() { num.push(c); continue; }
        let n: i64 = num.parse().unwrap_or(0);
        num.clear();
        total += match c { 'H' => n * 3600, 'M' => n * 60, 'S' => n, 'D' => n * 86400, _ => 0 };
    }
    total
}

pub async fn monthly(dir: &Path, ym: &str) -> Result<PathBuf> {
    let s = Settings::load(dir)?;
    let yt = Yt::new(&s).await?;
    let first = NaiveDate::parse_from_str(&format!("{ym}-01"), "%Y-%m-%d").context("month must be YYYY-MM")?;
    let next = first.checked_add_months(chrono::Months::new(1)).unwrap();
    let last = (next - Duration::days(1)).min(Utc::now().with_timezone(&ist()).date_naive() - Duration::days(1));
    if last < first { bail!("no complete day yet this month (YouTube data lags about a day)"); }
    let (start, end) = (first.format("%Y-%m-%d").to_string(), last.format("%Y-%m-%d").to_string());

    let ch = yt.get("https://www.googleapis.com/youtube/v3/channels", &[("part", "snippet,statistics".into()), ("mine", "true".into())]).await?;
    let c = ch["items"][0].clone();
    if c.is_null() { bail!("No YouTube channel on this Google account"); }

    let core = "views,estimatedMinutesWatched,averageViewDuration,averageViewPercentage,subscribersGained,subscribersLost,likes,comments,shares";
    let totals = yt.report(&start, &end, core, None, &[]).await?.into_iter().next().unwrap_or(json!({}));
    let daily = yt.report(&start, &end, "views,estimatedMinutesWatched,subscribersGained,subscribersLost", Some("day"), &[("sort", "day".into())]).await.unwrap_or_default();
    let traffic = yt.report(&start, &end, "views,estimatedMinutesWatched", Some("insightTrafficSourceType"), &[("sort", "-views".into())]).await.unwrap_or_default();
    let mut videos = yt.report(&start, &end, "views,estimatedMinutesWatched,averageViewDuration,averageViewPercentage,likes,comments,shares,subscribersGained",
        Some("video"), &[("sort", "-views".into()), ("maxResults", "50".into())]).await.unwrap_or_default();
    // optional: thumbnail impressions + CTR (not available on every channel / API version)
    let ctr = yt.report(&start, &end, "videoThumbnailImpressions,videoThumbnailImpressionsClickRate", None, &[]).await.ok().and_then(|r| r.into_iter().next());

    // video details: title, publish date, duration → Short or long
    let ids: Vec<String> = videos.iter().filter_map(|v| v["video"].as_str().map(str::to_string)).collect();
    let mut details: Map<String, Value> = Map::new();
    for chunk in ids.chunks(50) {
        if chunk.is_empty() { continue; }
        if let Ok(v) = yt.get("https://www.googleapis.com/youtube/v3/videos", &[("part", "snippet,contentDetails".into()), ("id", chunk.join(","))]).await {
            for it in v["items"].as_array().into_iter().flatten() {
                if let Some(id) = it["id"].as_str() { details.insert(id.to_string(), it.clone()); }
            }
        }
    }
    for v in videos.iter_mut() {
        let id = v["video"].as_str().unwrap_or_default().to_string();
        if let Some(d) = details.get(&id) {
            let secs = iso_secs(d["contentDetails"]["duration"].as_str().unwrap_or(""));
            v["title"] = d["snippet"]["title"].clone();
            v["published"] = d["snippet"]["publishedAt"].clone();
            v["duration_s"] = secs.into();
            v["format"] = (if secs > 0 && secs <= 180 { "Short" } else { "Long" }).into();
            v["thumbnail"] = d["snippet"]["thumbnails"]["medium"]["url"].clone();
        }
        v["url"] = format!("https://www.youtube.com/watch?v={id}").into();
    }

    let out = json!({
        "month": ym, "period": {"start": start, "end": end},
        "fetched_at": Utc::now().with_timezone(&ist()).to_rfc3339(),
        "channel": {"id": c["id"], "title": c["snippet"]["title"], "handle": c["snippet"]["customUrl"],
                    "subscribers": c["statistics"]["subscriberCount"], "total_views": c["statistics"]["viewCount"],
                    "video_count": c["statistics"]["videoCount"], "hidden_subscriber_count": c["statistics"]["hiddenSubscriberCount"]},
        "totals": totals, "impressions": ctr, "daily": daily, "traffic_sources": traffic, "videos": videos,
    });
    let path = dir.join("reports").join("youtube").join(format!("{ym}.json"));
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(&path, serde_json::to_string_pretty(&out)?)?;
    println!("✓ YouTube {}: {} videos with views this month", c["snippet"]["title"].as_str().unwrap_or("channel"), out["videos"].as_array().map_or(0, |a| a.len()));
    Ok(path)
}

pub fn load(dir: &Path) -> Value {
    let d = dir.join("reports").join("youtube");
    let mut files: Vec<PathBuf> = fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    files.sort();
    json!({"configured": configured(dir), "months": files.iter().filter_map(|p| serde_json::from_str::<Value>(&fs::read_to_string(p).ok()?).ok()).collect::<Vec<_>>()})
}

/// Most-viewed recent videos for a search (trend radar). Costs ~101 quota units per call.
pub async fn trending(dir: &Path, query: &str, days: i64, max: u32) -> Result<Vec<Value>> {
    let s = Settings::load(dir)?;
    let yt = Yt::new(&s).await?;
    let after = (chrono::Utc::now() - chrono::Duration::days(days)).format("%Y-%m-%dT00:00:00Z").to_string();
    let v = yt.get("https://www.googleapis.com/youtube/v3/search", &[
        ("part", "snippet".into()), ("q", query.into()), ("type", "video".into()), ("order", "viewCount".into()),
        ("publishedAfter", after), ("maxResults", max.to_string()), ("relevanceLanguage", "en".into())]).await?;
    let ids: Vec<String> = v["items"].as_array().into_iter().flatten().filter_map(|i| i["id"]["videoId"].as_str().map(str::to_string)).collect();
    if ids.is_empty() { return Ok(vec![]); }
    let st = yt.get("https://www.googleapis.com/youtube/v3/videos", &[("part", "snippet,statistics".into()), ("id", ids.join(","))]).await?;
    Ok(st["items"].as_array().into_iter().flatten().map(|i| json!({
        "title": i["snippet"]["title"], "channel": i["snippet"]["channelTitle"], "published": i["snippet"]["publishedAt"],
        "views": i["statistics"]["viewCount"].as_str().and_then(|x| x.parse::<f64>().ok()),
        "likes": i["statistics"]["likeCount"].as_str().and_then(|x| x.parse::<f64>().ok()),
        "url": format!("https://www.youtube.com/watch?v={}", i["id"].as_str().unwrap_or_default()),
    })).collect())
}

/// YouTube's own "Trending" chart for a country (1 quota unit). category: "" for all, "26" Howto & Style, "17" Sports, "27" Education.
pub async fn most_popular(dir: &Path, region: &str, category: &str, max: u32) -> Result<Vec<Value>> {
    let s = Settings::load(dir)?;
    let yt = Yt::new(&s).await?;
    let mut q = vec![("part", "snippet,statistics".to_string()), ("chart", "mostPopular".into()), ("regionCode", region.into()), ("maxResults", max.to_string())];
    if !category.is_empty() { q.push(("videoCategoryId", category.into())); }
    let v = yt.get("https://www.googleapis.com/youtube/v3/videos", &q).await?;
    Ok(v["items"].as_array().into_iter().flatten().map(|i| json!({
        "title": i["snippet"]["title"], "channel": i["snippet"]["channelTitle"], "published": i["snippet"]["publishedAt"],
        "views": i["statistics"]["viewCount"].as_str().and_then(|x| x.parse::<f64>().ok()),
        "url": format!("https://www.youtube.com/watch?v={}", i["id"].as_str().unwrap_or_default()),
    })).collect())
}
