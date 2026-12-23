//! Trend Radar: an agent that scans open sources for what's new in longevity (and healthy homes)
//! and what's working in longevity content, then has the connected AI turn it into news flashes,
//! rising trends and content ideas. Output: reports/trends/latest.json (+ dated history).
//!
//! Sources (all free and open, nothing scraped against a site's terms):
//! * PubMed (NCBI E-utilities)           — new papers
//! * bioRxiv / medRxiv                   — preprints (flagged: not peer reviewed)
//! * ClinicalTrials.gov v2               — trials recently started or updated
//! * Google News RSS                     — world news
//! * Instagram hashtag search (Graph API, your own token) — top posts on longevity hashtags
//! * YouTube search (your sign-in)       — most-viewed recent longevity videos
//! * Web-search AI (Perplexity, if connected) — the wider web, X and blogs, with sources
//! * Google Trends "Trending now" RSS (India, US) — what people are searching right now
//! * YouTube Trending chart (India, US)    — what's going viral on YouTube
//! * Wikipedia page views (Wikimedia API) — what people are suddenly reading about
//! * Mastodon (mastodon.social) and Bluesky — open social networks, free public APIs
//! Without any AI, rising topics are found by counting words and phrases against the previous scan.
//!
//! X, Reddit and TikTok have no open access, so they are only reached through the web-search AI.
//! Topics come from TRENDS_TOPICS in .env (comma-separated), with sensible defaults.

use anyhow::Result;
use chrono::{Duration, Utc};
use regex::Regex;
use serde_json::{json, Value};
use std::{fs, path::Path};

use crate::{ai, ist, Api, Settings};

/// Research / trial search terms, grouped by area. Override with TRENDS_TOPICS (comma-separated).
const DEFAULT_TOPICS: &str = "longevity,healthy aging,hallmarks of aging,senolytics,rapamycin,epigenetic clock,healthspan,\
zone 2 training,VO2 max,resistance training older adults,sarcopenia,\
time-restricted eating,protein intake aging,gut microbiome aging,polyphenols,\
ayurveda,ashwagandha,curcumin,triphala,\
yoga,pranayama,meditation stress,\
sleep and aging,building biology,indoor air quality";
/// News searches, one per area. Override with TRENDS_NEWS.
const DEFAULT_NEWS: &str = "longevity research,anti-aging drug,fitness after 40 study,nutrition study healthy aging,ayurveda research,yoga health study,healthy home toxins";
/// Instagram hashtags. Override with TRENDS_HASHTAGS (max ~30 new tags a week on Instagram's side).
const DEFAULT_TAGS: &str = "longevity,healthyaging,longevitytips,biohacking,fitnessover40,strengthtraining,guthealth,nutritiontips,ayurveda,ayurvedalifestyle,yoga,pranayama,healthyhome";
/// YouTube searches. Override with TRENDS_YOUTUBE (each search uses ~100 of the daily 10,000 quota).
const DEFAULT_YT: &str = "longevity,fitness over 40,nutrition for longevity,ayurveda,yoga for health,healthy home toxins";

fn list(s: &Settings, key: &str, default: &str) -> Vec<String> {
    s.get(key).unwrap_or(default).split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect()
}
fn topics(s: &Settings) -> Vec<String> { list(s, "TRENDS_TOPICS", DEFAULT_TOPICS) }

fn http() -> reqwest::Client {
    reqwest::Client::builder().timeout(std::time::Duration::from_secs(25))
        .user_agent("CreatorPulse/1.0 (trend radar; personal use)").build().unwrap()
}

fn item(kind: &str, source: &str, title: &str, url: &str, date: &str, extra: Value) -> Value {
    json!({"kind": kind, "source": source, "title": title.trim(), "url": url, "date": date, "extra": extra})
}

// ---------------------------------------------------------------- sources

async fn pubmed(t: &[String]) -> Result<Vec<Value>> {
    let h = http();
    let term = format!("({}) AND (\"last 7 days\"[dp])", t.iter().take(30).map(|x| format!("\"{x}\"[tiab]")).collect::<Vec<_>>().join(" OR "));
    let ids: Value = h.get("https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esearch.fcgi")
        .query(&[("db", "pubmed"), ("retmode", "json"), ("retmax", "40"), ("sort", "relevance"), ("term", term.as_str())])
        .send().await?.json().await?;
    let list: Vec<String> = ids["esearchresult"]["idlist"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect();
    if list.is_empty() { return Ok(vec![]); }
    let sum: Value = h.get("https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi")
        .query(&[("db", "pubmed"), ("retmode", "json"), ("id", list.join(",").as_str())]).send().await?.json().await?;
    Ok(list.iter().filter_map(|id| {
        let r = &sum["result"][id];
        Some(item("research", "PubMed", r["title"].as_str()?, &format!("https://pubmed.ncbi.nlm.nih.gov/{id}/"),
            r["pubdate"].as_str().unwrap_or(""), json!({"journal": r["fulljournalname"], "types": r["pubtype"]})))
    }).collect())
}

async fn preprints(t: &[String]) -> Result<Vec<Value>> {
    let h = http();
    let to = Utc::now().date_naive();
    let from = to - Duration::days(7);
    let words: Vec<String> = t.iter().map(|x| x.to_lowercase()).collect();
    let mut out = vec![];
    for server in ["biorxiv", "medrxiv"] {
        let v: Value = h.get(format!("https://api.biorxiv.org/details/{server}/{from}/{to}/0")).send().await?.json().await?;
        for p in v["collection"].as_array().into_iter().flatten() {
            let title = p["title"].as_str().unwrap_or_default();
            let hay = format!("{} {}", title, p["abstract"].as_str().unwrap_or_default()).to_lowercase();
            if words.iter().any(|w| hay.contains(w.as_str())) {
                out.push(item("preprint", if server == "biorxiv" { "bioRxiv" } else { "medRxiv" }, title,
                    &format!("https://doi.org/{}", p["doi"].as_str().unwrap_or_default()), p["date"].as_str().unwrap_or(""),
                    json!({"category": p["category"], "note": "preprint, not peer reviewed"})));
            }
        }
    }
    out.truncate(30);
    Ok(out)
}

async fn trials(t: &[String]) -> Result<Vec<Value>> {
    let since = (Utc::now() - Duration::days(14)).format("%Y-%m-%d").to_string();
    let term = t.iter().take(25).map(|x| format!("\"{x}\"")).collect::<Vec<_>>().join(" OR ");
    let v: Value = http().get("https://clinicaltrials.gov/api/v2/studies")
        .query(&[("query.term", format!("({term}) AND AREA[LastUpdatePostDate]RANGE[{since},MAX]")), ("pageSize", "25".into()),
                 ("sort", "LastUpdatePostDate:desc".into()), ("fields", "NCTId,BriefTitle,OverallStatus,LastUpdatePostDate,Phase".into())])
        .send().await?.json().await?;
    Ok(v["studies"].as_array().into_iter().flatten().filter_map(|s| {
        let p = &s["protocolSection"];
        let id = p["identificationModule"]["nctId"].as_str()?;
        Some(item("trial", "ClinicalTrials.gov", p["identificationModule"]["briefTitle"].as_str()?, &format!("https://clinicaltrials.gov/study/{id}"),
            p["statusModule"]["lastUpdatePostDateStruct"]["date"].as_str().unwrap_or(""),
            json!({"status": p["statusModule"]["overallStatus"], "phase": p["designModule"]["phases"]})))
    }).collect())
}

/// Pull <item> blocks out of an RSS feed (no XML crate needed for this shape).
pub fn parse_rss(xml: &str, max: usize) -> Vec<(String, String, String, String)> {
    let it = Regex::new(r"(?s)<item>(.*?)</item>").unwrap();
    let tag = |b: &str, t: &str| Regex::new(&format!(r"(?s)<{t}[^>]*>(.*?)</{t}>")).unwrap().captures(b)
        .map(|c| c[1].replace("<![CDATA[", "").replace("]]>", "").replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"").trim().to_string())
        .unwrap_or_default();
    it.captures_iter(xml).take(max).map(|c| {
        let b = &c[1];
        (tag(b, "title"), tag(b, "link"), tag(b, "pubDate"), tag(b, "source"))
    }).collect()
}

async fn news(qs: &[String]) -> Result<Vec<Value>> {
    let h = http();
    let mut out = vec![];
    for q in qs {
        let xml = h.get("https://news.google.com/rss/search").query(&[("q", format!("{q} when:7d")), ("hl", "en-IN".into()), ("gl", "IN".into()), ("ceid", "IN:en".into())])
            .send().await?.text().await?;
        for (title, link, date, src) in parse_rss(&xml, 6) {
            if !out.iter().any(|x: &Value| x["title"] == title) {
                out.push(item("news", if src.is_empty() { "Google News" } else { &src }, &title, &link, &date, json!({"query": q})));
            }
        }
    }
    out.truncate(50);
    Ok(out)
}

async fn instagram(dir: &Path, tags: &[String]) -> Result<Vec<Value>> {
    let s = Settings::load(dir)?;
    let (_, uid, token) = s.handles().into_iter().find(|(_, id, _)| id != "me").ok_or_else(|| anyhow::anyhow!("no Instagram account id"))?;
    let api = Api::new(&s);
    let mut out = vec![];
    for tagname in tags {
        let found = api.get("ig_hashtag_search", &token, &[("user_id", uid.clone()), ("q", tagname.to_string())]).await?;
        let Some(hid) = found["data"][0]["id"].as_str() else { continue };
        let top = api.get(&format!("{hid}/top_media"), &token, &[("user_id", uid.clone()),
            ("fields", "caption,media_type,like_count,comments_count,permalink,timestamp".into()), ("limit", "6".into())]).await?;
        for m in top["data"].as_array().into_iter().flatten() {
            let cap: String = m["caption"].as_str().unwrap_or("").chars().take(140).collect();
            out.push(item("social", "Instagram", &format!("#{tagname}: {cap}"), m["permalink"].as_str().unwrap_or(""), m["timestamp"].as_str().unwrap_or(""),
                json!({"likes": m["like_count"], "comments": m["comments_count"], "format": m["media_type"]})));
        }
    }
    Ok(out)
}

async fn youtube(dir: &Path, qs: &[String]) -> Result<Vec<Value>> {
    let mut out = vec![];
    for q in qs {
        for v in crate::youtube::trending(dir, q, 7, 6).await? {
            out.push(item("social", "YouTube", v["title"].as_str().unwrap_or(""), v["url"].as_str().unwrap_or(""), v["published"].as_str().unwrap_or(""),
                json!({"views": v["views"], "likes": v["likes"], "channel": v["channel"], "query": q})));
        }
    }
    Ok(out)
}

/// Google Trends daily "Trending now" feed. Returns (title, traffic, link, related news headline, news url).
pub fn parse_trends_rss(xml: &str) -> Vec<Value> {
    let it = Regex::new(r"(?s)<item>(.*?)</item>").unwrap();
    let tag = |b: &str, t: &str| Regex::new(&format!(r"(?s)<{t}[^>]*>(.*?)</{t}>")).unwrap().captures(b)
        .map(|c| c[1].replace("<![CDATA[", "").replace("]]>", "").replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"").trim().to_string())
        .unwrap_or_default();
    it.captures_iter(xml).map(|c| {
        let b = &c[1];
        json!({"title": tag(b, "title"), "traffic": tag(b, "ht:approx_traffic"), "date": tag(b, "pubDate"),
               "news": tag(b, "ht:news_item_title"), "news_url": tag(b, "ht:news_item_url"), "picture": tag(b, "ht:picture")})
    }).filter(|v| !v["title"].as_str().unwrap_or("").is_empty()).collect()
}

async fn google_trends(query: Option<&str>) -> Result<Vec<Value>> {
    let h = http();
    let words: Vec<String> = query.map(|q| q.to_lowercase().split_whitespace().filter(|w| w.len() > 2).map(str::to_string).collect()).unwrap_or_default();
    let mut out = vec![];
    for geo in ["IN", "US"] {
        let xml = h.get("https://trends.google.com/trending/rss").query(&[("geo", geo)]).send().await?.text().await?;
        for t in parse_trends_rss(&xml) {
            let hay = format!("{} {}", t["title"].as_str().unwrap_or(""), t["news"].as_str().unwrap_or("")).to_lowercase();
            if !words.is_empty() && !words.iter().any(|w| hay.contains(w.as_str())) { continue; }
            let url = format!("https://trends.google.com/trends/explore?geo={geo}&q={}", crate::youtube::pct_encode(t["title"].as_str().unwrap_or("")));
            out.push(item("trend", &format!("Google Trends {geo}"), t["title"].as_str().unwrap_or(""), &url, t["date"].as_str().unwrap_or(""),
                json!({"traffic": t["traffic"], "news": t["news"], "news_url": t["news_url"], "geo": geo})));
        }
    }
    Ok(out)
}

async fn youtube_viral(dir: &Path, query: Option<&str>) -> Result<Vec<Value>> {
    let words: Vec<String> = query.map(|q| q.to_lowercase().split_whitespace().filter(|w| w.len() > 2).map(str::to_string).collect()).unwrap_or_default();
    let mut out = vec![];
    for (region, cat) in [("IN", ""), ("US", ""), ("IN", "26"), ("US", "26")] {
        for v in crate::youtube::most_popular(dir, region, cat, 25).await? {
            let t = v["title"].as_str().unwrap_or("");
            if !words.is_empty() && !words.iter().any(|w| t.to_lowercase().contains(w.as_str())) { continue; }
            if out.iter().any(|x: &Value| x["url"] == v["url"]) { continue; }
            out.push(item("viral", &format!("YouTube Trending {region}"), t, v["url"].as_str().unwrap_or(""), v["published"].as_str().unwrap_or(""),
                json!({"views": v["views"], "channel": v["channel"], "region": region, "category": if cat == "26" { "Howto & Style" } else { "All" }})));
        }
    }
    out.truncate(40);
    Ok(out)
}

/// The wider web (X, blogs, podcasts) through a web-search AI, if one is connected.
async fn web(dir: &Path, topic: Option<&str>) -> Result<Vec<Value>> {
    let st = ai::status(dir);
    let has = st["providers"].as_array().into_iter().flatten().any(|p| p["id"] == "perplexity" && p["connected"] == true);
    if !has { anyhow::bail!("connect Perplexity in Settings → AI connections to include the wider web, X and blogs"); }
    let what = match topic {
        Some(q) => format!("the latest news, discussion and posts about \"{q}\" from the past 7 days, including X/Twitter, news sites, blogs, forums and podcasts, and which creators' posts on it are getting traction"),
        None => "the most talked-about topics of the past 7 days in longevity and healthy ageing, fitness (especially strength and cardio after 40), nutrition, Ayurveda, yoga and pranayama, and healthy homes, and what creators in these areas are posting that is getting traction".into(),
    };
    let (txt, _) = ai::complete(dir, Some("perplexity"), "You are a research assistant. Reply with JSON only.",
        &format!("Search the web for {what}. Return JSON: {{\"items\":[{{\"title\":\"...\",\"url\":\"...\",\"source\":\"site or @handle\",\"date\":\"YYYY-MM-DD\",\"area\":\"short topic label\",\"why\":\"one line\"}}]}} with 15-20 items, each with a real URL."), 2500).await?;
    let j = txt.find('{').and_then(|a| txt.rfind('}').map(|b| &txt[a..=b])).unwrap_or("{}");
    let v: Value = serde_json::from_str(j).unwrap_or(json!({}));
    Ok(v["items"].as_array().into_iter().flatten().map(|i| item("web", i["source"].as_str().unwrap_or("Web"), i["title"].as_str().unwrap_or(""),
        i["url"].as_str().unwrap_or(""), i["date"].as_str().unwrap_or(""), json!({"why": i["why"], "area": i["area"]}))).collect())
}

// ---------------------------------------------------------------- free, AI-free sources

/// Wikipedia interest: last 7 days of page views vs the 7 before, per article.
async fn wikipedia(t: &[String]) -> Result<Vec<Value>> {
    let h = http();
    let end = Utc::now().date_naive() - Duration::days(1);
    let start = end - Duration::days(13);
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    for q in t.iter().take(12) {
        let os: Value = h.get("https://en.wikipedia.org/w/api.php")
            .query(&[("action", "opensearch"), ("search", q.as_str()), ("limit", "1"), ("namespace", "0"), ("format", "json")])
            .send().await?.json().await?;
        let Some(title) = os[1][0].as_str().map(str::to_string) else { continue };
        if !seen.insert(title.clone()) { continue; }
        let art = title.replace(' ', "_");
        let pv: Value = h.get(format!("https://wikimedia.org/api/rest_v1/metrics/pageviews/per-article/en.wikipedia/all-access/user/{}/daily/{}/{}",
            crate::youtube::pct_encode(&art), start.format("%Y%m%d"), end.format("%Y%m%d"))).send().await?.json().await?;
        let views: Vec<f64> = pv["items"].as_array().into_iter().flatten().filter_map(|d| d["views"].as_f64()).collect();
        if views.len() < 8 { continue; }
        let (prev, last) = views.split_at(views.len() - 7);
        let (a, b) = (prev.iter().sum::<f64>(), last.iter().sum::<f64>());
        let change = if a > 0.0 { (b - a) / a * 100.0 } else { 0.0 };
        out.push(item("interest", "Wikipedia", &title, &format!("https://en.wikipedia.org/wiki/{art}"), &end.format("%Y-%m-%d").to_string(),
            json!({"views_7d": b, "views_prev_7d": a, "change_pct": change, "query": q})));
    }
    out.sort_by(|x, y| y["extra"]["change_pct"].as_f64().unwrap_or(0.0).total_cmp(&x["extra"]["change_pct"].as_f64().unwrap_or(0.0)));
    Ok(out)
}

fn strip_html(s: &str) -> String {
    let t = Regex::new(r"<[^>]+>").unwrap().replace_all(s, " ");
    t.replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Mastodon: trending hashtags (watchlist) or public posts on the topic's hashtag, most boosted first.
async fn mastodon(query: Option<&str>, tags: &[String]) -> Result<Vec<Value>> {
    let h = http();
    let base = "https://mastodon.social";
    let mut out = vec![];
    let wanted: Vec<String> = match query { Some(q) => vec![hashtag(q)], None => tags.iter().take(6).cloned().collect() };
    for tag in wanted.iter().filter(|t| t.len() >= 2) {
        let v: Value = h.get(format!("{base}/api/v1/timelines/tag/{tag}")).query(&[("limit", "40")]).send().await?.json().await?;
        let mut posts: Vec<Value> = v.as_array().cloned().unwrap_or_default();
        posts.sort_by_key(|p| -(p["reblogs_count"].as_i64().unwrap_or(0) * 2 + p["favourites_count"].as_i64().unwrap_or(0)));
        for p in posts.iter().take(6) {
            let text: String = strip_html(p["content"].as_str().unwrap_or("")).chars().take(160).collect();
            if text.is_empty() { continue; }
            out.push(item("social", "Mastodon", &text, p["url"].as_str().unwrap_or(""), p["created_at"].as_str().unwrap_or(""),
                json!({"likes": p["favourites_count"], "boosts": p["reblogs_count"], "replies": p["replies_count"], "account": p["account"]["acct"], "tag": tag})));
        }
    }
    if query.is_none() {
        let t: Value = h.get(format!("{base}/api/v1/trends/tags")).query(&[("limit", "20")]).send().await?.json().await?;
        for tg in t.as_array().into_iter().flatten() {
            let uses: i64 = tg["history"].as_array().into_iter().flatten().take(2).filter_map(|d| d["uses"].as_str()?.parse::<i64>().ok()).sum();
            out.push(item("trend", "Mastodon trending", &format!("#{}", tg["name"].as_str().unwrap_or("")), tg["url"].as_str().unwrap_or(""), "",
                json!({"traffic": format!("{uses} posts in 2 days")})));
        }
    }
    Ok(out)
}

/// Bluesky public search (top posts). Bluesky sometimes limits unauthenticated search; then this source reports why.
async fn bluesky(t: &[String], query: Option<&str>) -> Result<Vec<Value>> {
    let h = http();
    let qs: Vec<String> = match query { Some(q) => vec![q.to_string()], None => t.iter().take(4).cloned().collect() };
    let since = (Utc::now() - Duration::days(7)).format("%Y-%m-%dT00:00:00Z").to_string();
    let mut out = vec![];
    for q in qs {
        let r = h.get("https://public.api.bsky.app/xrpc/app.bsky.feed.searchPosts")
            .query(&[("q", q.as_str()), ("sort", "top"), ("limit", "15"), ("since", since.as_str()), ("lang", "en")]).send().await?;
        if !r.status().is_success() { anyhow::bail!("Bluesky search answered {} (it may need a sign-in now)", r.status()); }
        let v: Value = r.json().await?;
        for p in v["posts"].as_array().into_iter().flatten() {
            let text: String = p["record"]["text"].as_str().unwrap_or("").chars().take(160).collect();
            let handle = p["author"]["handle"].as_str().unwrap_or("");
            let rkey = p["uri"].as_str().unwrap_or("").rsplit('/').next().unwrap_or("");
            if text.is_empty() || handle.is_empty() { continue; }
            out.push(item("social", "Bluesky", &text, &format!("https://bsky.app/profile/{handle}/post/{rkey}"), p["indexedAt"].as_str().unwrap_or(""),
                json!({"likes": p["likeCount"], "reposts": p["repostCount"], "replies": p["replyCount"], "account": handle, "query": q})));
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------- rising topics without AI

const STOP: &str = "a an and are as at be by for from has have how in is it its of on or that the this to was were will with you your new study shows says said can may more than after about into over why what when who are not but all also just one two first last week year years day days top best video videos news report latest via amp https http com www";

/// Count words and two-word phrases across item titles.
pub fn term_counts(items: &[Value]) -> std::collections::HashMap<String, (u32, Vec<String>)> {
    let stop: std::collections::HashSet<&str> = STOP.split(' ').collect();
    let mut m: std::collections::HashMap<String, (u32, Vec<String>)> = Default::default();
    for i in items {
        let title = i["title"].as_str().unwrap_or("");
        let url = i["url"].as_str().unwrap_or("").to_string();
        let words: Vec<String> = title.to_lowercase().split(|c: char| !c.is_alphanumeric() && c != '-')
            .filter(|w| w.len() > 2 && !stop.contains(w) && !w.chars().all(|c| c.is_ascii_digit())).map(str::to_string).collect();
        let mut seen = std::collections::HashSet::new();
        let grams = words.iter().cloned().chain(words.windows(2).map(|w| format!("{} {}", w[0], w[1])));
        for g in grams {
            if !seen.insert(g.clone()) { continue; }
            let e = m.entry(g).or_default();
            e.0 += 1;
            if e.1.len() < 3 && !url.is_empty() { e.1.push(url.clone()); }
        }
    }
    m
}

/// Phrases that appear in several sources now, scored against the previous scan's counts.
pub fn rising(items: &[Value], prev: &Value, exclude: &[String]) -> (Vec<Value>, Value) {
    let now = term_counts(items);
    let ex: Vec<String> = exclude.iter().map(|e| e.to_lowercase()).collect();
    let mut v: Vec<Value> = now.iter().filter(|(k, (c, _))| *c >= 3 && !ex.iter().any(|e| e == *k)).map(|(k, (c, urls))| {
        let before = prev[k].as_u64().unwrap_or(0) as f64;
        let c = *c as f64;
        let bigram = k.contains(' ');
        let score = c * if bigram { 1.6 } else { 1.0 } * if before == 0.0 { 1.5 } else { (c / before).clamp(0.3, 4.0) };
        json!({"term": k, "count": c, "before": before, "score": score, "is_new": before == 0.0, "urls": urls})
    }).collect();
    v.sort_by(|a, b| b["score"].as_f64().unwrap_or(0.0).total_cmp(&a["score"].as_f64().unwrap_or(0.0)));
    // drop single words already covered by a stronger two-word phrase
    let mut keep: Vec<Value> = vec![];
    for t in v {
        let term = t["term"].as_str().unwrap_or("").to_string();
        if !term.contains(' ') && keep.iter().any(|k| k["term"].as_str().unwrap_or("").split(' ').any(|w| w == term)) { continue; }
        keep.push(t);
        if keep.len() >= 20 { break; }
    }
    let counts: serde_json::Map<String, Value> = now.into_iter().filter(|(_, (c, _))| *c >= 2).map(|(k, (c, _))| (k, json!(c))).collect();
    (keep, Value::Object(counts))
}

// ---------------------------------------------------------------- the agent

const ANALYST: &str = "You are the Trend Radar inside Creator Pulse for Bhaskar Das, a longevity fitness coach (Instagram \
@meditative_urban_monk, Physiology/Hallmarks of Ageing series) who also runs a healthy-homes / building-biology brand \
(@healthy_homes_ambassador). He covers longevity science, fitness (strength, zone 2, VO2 max, mobility), nutrition, \
Ayurveda, yoga and pranayama, and healthy homes; Ayurveda and yoga content works best for him when tied to modern evidence. \
You get this week's raw items from research databases, news, trials and social media. \
Use ONLY these items; every flash must cite the url of an item given. Be scientifically careful: say when a result is in \
mice/cells, a preprint, or a small study; never overstate. Reply with JSON only, this shape:\n\
{\"flashes\":[{\"title\":\"<=90 chars\",\"summary\":\"2 sentences, plain English\",\"kind\":\"trend|viral|news|social|web|research|preprint|trial\",\
\"url\":\"...\",\"evidence\":\"search trend|viral video|human RCT|human observational|animal|cell|preprint|news|social\",\"why_it_matters\":\"1 line for his audience\",\
\"content_idea\":\"a hook or post idea for him\",\"area\":\"longevity|fitness|nutrition|ayurveda|yoga|healthy homes\",\"brand\":\"longevity|healthy homes|both\",\"importance\":1-5}],\
\"trends\":[{\"topic\":\"...\",\"area\":\"...\",\"momentum\":\"rising|steady|fading\",\"signal\":\"what in the items shows it\",\"urls\":[\"...\"]}],\
\"content_patterns\":[\"what's working for longevity creators right now, from the social items\"],\
\"ideas\":[{\"hook\":\"...\",\"format\":\"Reel|Carousel|Short|LinkedIn|YouTube\",\"based_on\":\"url\"}]}\n\
Mix the kinds — search trends and viral videos as well as research and news. Give 12-20 flashes sorted by importance, spread across the areas that have real news this week (don't pad an area with nothing new), 5-10 trends, 3-6 patterns, 8 ideas.";

const SEARCH_ANALYST: &str = "You are the Trend Radar inside Creator Pulse, a tool for content creators. The user searched a \
topic; you get the past week's raw items about it from research databases, trials, news, Instagram, YouTube and the web. \
Use ONLY these items; every flash must cite the url of an item given, and skip items that are off-topic (a search word can \
match unrelated things). Be careful with claims: say when a result is preliminary, a preprint, animal/cell work, opinion or \
a single source. Reply with JSON only, this shape:\n\
{\"flashes\":[{\"title\":\"<=90 chars\",\"summary\":\"2 sentences, plain English\",\"kind\":\"trend|viral|news|social|web|research|preprint|trial\",\
\"url\":\"...\",\"evidence\":\"search trend|viral video|news|social|opinion|peer-reviewed|preprint|trial\",\"why_it_matters\":\"1 line\",\
\"content_idea\":\"a hook or post idea about it\",\"area\":\"sub-topic\",\"importance\":1-5}],\
\"trends\":[{\"topic\":\"...\",\"area\":\"...\",\"momentum\":\"rising|steady|fading\",\"signal\":\"what in the items shows it\",\"urls\":[\"...\"]}],\
\"content_patterns\":[\"what's working for creators posting on this topic, from the social items\"],\
\"ideas\":[{\"hook\":\"...\",\"format\":\"Reel|Carousel|Short|LinkedIn|YouTube|Thread\",\"based_on\":\"url\"}]}\n\
Mix the kinds: what people search (Google Trends), what goes viral (YouTube Trending, social), news, and research — \
don't let research crowd out the rest. Give up to 20 flashes, newest and most important first, 3-8 trends, 2-6 patterns, 6 ideas. If the items say little, return fewer.";

/// Instagram hashtag from a free-text topic: letters and digits only, lowercase.
fn hashtag(q: &str) -> String { q.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase() }

fn slug(q: &str) -> String {
    let s: String = q.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
    s.split('-').filter(|x| !x.is_empty()).collect::<Vec<_>>().join("-").chars().take(60).collect()
}

/// My watchlist: the default areas.
pub async fn scan(dir: &Path) -> Result<Value> { run(dir, None).await }

/// Any topic, typed in the search box.
pub async fn search(dir: &Path, query: &str) -> Result<Value> {
    let q = query.trim();
    if q.len() < 2 { anyhow::bail!("type a topic to search"); }
    run(dir, Some(q)).await
}

/// Run every source, then the AI. Never fails as a whole: each source reports its own status.
async fn run(dir: &Path, query: Option<&str>) -> Result<Value> {
    let s = Settings::load(dir)?;
    let (t, nq, tags, yq) = match query {
        Some(q) => {
            let one = vec![q.to_string()];
            let tag = hashtag(q);
            (one.clone(), one.clone(), if tag.len() >= 2 { vec![tag] } else { vec![] }, one)
        }
        None => (topics(&s), list(&s, "TRENDS_NEWS", DEFAULT_NEWS), list(&s, "TRENDS_HASHTAGS", DEFAULT_TAGS), list(&s, "TRENDS_YOUTUBE", DEFAULT_YT)),
    };
    let (a, b, c, d, e, f, g, h, i, w, m, bs) = tokio::join!(pubmed(&t), preprints(&t), trials(&t), news(&nq), instagram(dir, &tags), youtube(dir, &yq), web(dir, query),
        google_trends(query), youtube_viral(dir, query), wikipedia(&t), mastodon(query, &tags), bluesky(&t, query));
    let mut items = vec![];
    let mut sources = vec![];
    for (name, r) in [("Google Trends", h), ("YouTube Trending", i), ("Wikipedia interest", w), ("News", d), ("YouTube search", f),
                      ("Mastodon", m), ("Bluesky", bs), ("Instagram hashtags", e),
                      ("Wider web + X (AI search)", g), ("PubMed", a), ("bioRxiv/medRxiv", b), ("ClinicalTrials.gov", c)] {
        match r {
            Ok(v) => { sources.push(json!({"name": name, "ok": true, "count": v.len()})); items.extend(v); }
            Err(err) => {
                let e = err.to_string();
                let (msg, fix) = if e.contains("Public Content Access") {
                    ("Meta hasn't approved hashtag search for this app (needs 'Instagram Public Content Access' app review)".to_string(), "meta_review")
                } else if e.contains("invalid_grant") || e.contains("youtube-login") {
                    ("YouTube sign-in expired — sign in again".to_string(), "youtube_login")
                } else if e.contains("Perplexity") {
                    ("Connect Perplexity to search the wider web and X".to_string(), "connect_perplexity")
                } else { (e.chars().take(160).collect(), "") };
                sources.push(json!({"name": name, "ok": false, "error": msg, "fix": fix}))
            }
        }
    }
    let now = Utc::now().with_timezone(&ist());
    // rising topics without AI: compare with the previous scan of the same view
    let prev_file = match query {
        Some(q) => dir.join("reports").join("trends").join("search").join(format!("{}.json", slug(q))),
        None => dir.join("reports").join("trends").join("latest.json"),
    };
    let prev: Value = fs::read_to_string(&prev_file).ok().and_then(|x| serde_json::from_str(&x).ok()).unwrap_or(json!({}));
    let mut exclude: Vec<String> = query.map(|q| q.to_lowercase().split_whitespace().map(str::to_string).chain([q.to_lowercase()]).collect()).unwrap_or_default();
    exclude.extend(["longevity".to_string()].into_iter().filter(|_| query.is_none()));
    let (rise, term_counts) = rising(&items, &prev["term_counts"], &exclude);
    let mut out = json!({"scanned_at": now.to_rfc3339(), "query": query, "topics": t, "sources": sources, "items": items,
                         "rising": rise, "term_counts": term_counts, "compared_with": prev["scanned_at"]});

    // AI synthesis (skipped gracefully if no AI is connected)
    let compact: Vec<Value> = out["items"].as_array().unwrap().iter().map(|i| json!({"k": i["kind"], "s": i["source"], "t": i["title"], "u": i["url"], "d": i["date"], "x": i["extra"]})).collect();
    let (sys, head) = match query { Some(q) => (SEARCH_ANALYST, format!("TOPIC SEARCHED: {q}\n")), None => (ANALYST, String::new()) };
    match ai::complete(dir, None, sys, &format!("{head}TODAY: {}\nITEMS:\n{}", now.format("%Y-%m-%d"), serde_json::to_string(&compact)?), 6000).await {
        Ok((txt, who)) => {
            let j = txt.find('{').and_then(|a| txt.rfind('}').map(|b| &txt[a..=b])).unwrap_or("{}");
            match serde_json::from_str::<Value>(j) {
                Ok(mut v) => {
                    // keep only flashes that point at an item we actually fetched
                    let urls: Vec<&str> = out["items"].as_array().unwrap().iter().filter_map(|i| i["url"].as_str()).collect();
                    if let Some(fl) = v["flashes"].as_array_mut() { fl.retain(|f| f["url"].as_str().is_some_and(|u| urls.contains(&u))); }
                    out["analysis"] = v;
                    out["model"] = who.into();
                }
                Err(_) => out["analysis_error"] = "the AI's answer wasn't valid JSON".into(),
            }
        }
        Err(e) => out["analysis_error"] = e.to_string().into(),
    }

    let d = dir.join("reports").join("trends");
    let txt = serde_json::to_string_pretty(&out)?;
    match query {
        Some(q) => {
            let sd = d.join("search");
            fs::create_dir_all(&sd)?;
            fs::write(sd.join(format!("{}.json", slug(q))), &txt)?;
        }
        None => {
            fs::create_dir_all(&d)?;
            fs::write(d.join(format!("{}.json", now.format("%Y-%m-%d_%H%M"))), &txt)?;
            fs::write(d.join("latest.json"), &txt)?;
        }
    }
    Ok(out)
}

pub fn load(dir: &Path) -> Value {
    let mut v: Value = fs::read_to_string(dir.join("reports").join("trends").join("latest.json")).ok()
        .and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
    if let Some(o) = v.as_object_mut() { o.insert("recent_searches".into(), recent(dir)); }
    else { v = json!({"recent_searches": recent(dir)}); }
    v
}

/// Saved topic searches, newest first: [{query, scanned_at}].
pub fn recent(dir: &Path) -> Value {
    let mut v: Vec<Value> = fs::read_dir(dir.join("reports").join("trends").join("search")).into_iter().flatten().flatten()
        .filter_map(|e| serde_json::from_str::<Value>(&fs::read_to_string(e.path()).ok()?).ok())
        .map(|x| json!({"query": x["query"], "scanned_at": x["scanned_at"]})).collect();
    v.sort_by(|a, b| b["scanned_at"].as_str().cmp(&a["scanned_at"].as_str()));
    v.truncate(12);
    Value::Array(v)
}

/// A saved search's last result, if any.
pub fn load_search(dir: &Path, query: &str) -> Value {
    fs::read_to_string(dir.join("reports").join("trends").join("search").join(format!("{}.json", slug(query)))).ok()
        .and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}))
}

#[cfg(test)]
mod tests {
    #[test]
    fn rising_terms() {
        use serde_json::json;
        let items: Vec<_> = ["Rapamycin extends lifespan in dogs", "Rapamycin trial in older adults", "Rapamycin side effects explained", "Cold plunge myths"]
            .iter().map(|t| json!({"title": t, "url": "https://x"})).collect();
        let (r, counts) = super::rising(&items, &json!({}), &[]);
        assert_eq!(r[0]["term"], "rapamycin");
        assert_eq!(counts["rapamycin"], 3);
        let (r2, _) = super::rising(&items, &json!({"rapamycin": 1}), &[]);
        assert!(r2[0]["score"].as_f64().unwrap() > r[0]["score"].as_f64().unwrap());
    }

    #[test]
    fn trends_rss() {
        let x = r#"<rss xmlns:ht="x"><channel><item><title>creatine</title><ht:approx_traffic>20,000+</ht:approx_traffic><pubDate>Wed, 23 Dec 2026 10:00:00 -0800</pubDate><ht:news_item><ht:news_item_title>Creatine for brain health</ht:news_item_title><ht:news_item_url>https://ex.com/n</ht:news_item_url></ht:news_item></item></channel></rss>"#;
        let v = super::parse_trends_rss(x);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0]["traffic"], "20,000+");
        assert_eq!(v[0]["news_url"], "https://ex.com/n");
    }

    #[test]
    fn tags_and_slugs() {
        assert_eq!(super::hashtag("Cold plunge!"), "coldplunge");
        assert_eq!(super::slug("GLP-1 & muscle loss"), "glp-1-muscle-loss");
    }

    #[test]
    fn rss() {
        let x = r#"<rss><channel><item><title><![CDATA[Rapamycin trial &amp; ageing]]></title><link>https://ex.com/a</link><pubDate>Mon, 21 Dec 2026 10:00:00 GMT</pubDate><source url="x">Nature</source></item><item><title>B</title><link>https://ex.com/b</link></item></channel></rss>"#;
        let v = super::parse_rss(x, 5);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].0, "Rapamycin trial & ageing");
        assert_eq!(v[0].3, "Nature");
        assert_eq!(v[1].1, "https://ex.com/b");
    }
}
