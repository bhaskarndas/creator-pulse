//! AI connectors: one interface over many model providers, so Ask, recommendations and Studio
//! can run on whichever AI the user connects.
//!
//! Three wire formats cover them all:
//! * Anthropic Messages API (Claude, and anything that speaks it)
//! * Google Gemini generateContent
//! * OpenAI-compatible chat completions (OpenAI, Azure, Mistral, Groq, xAI, DeepSeek, OpenRouter,
//!   Together, Fireworks, Cerebras, Hugging Face, local servers, … or any endpoint the user adds)
//!
//! How a user gets connected:
//! * Sign in (OAuth PKCE) where the provider offers it — OpenRouter, which then reaches every major model.
//! * Paste an API key for the rest.
//! * Nothing for local servers (Ollama, LM Studio, Jan, llama.cpp, vLLM).
//! * "Add your own AI" for anything not listed: name, endpoint, API style, optional key and auth header.
//!
//! Settings live in .env (never committed): AI_KEY_<ID>, AI_MODEL_<ID>, AI_BASE_<ID>, AI_ON_<ID>,
//! AI_DEFAULT=<id>; user-added connectors also keep AI_CUSTOMS=<id,id>, AI_NAME_<ID>, AI_WIRE_<ID>,
//! AI_HEADER_<ID>. Keys are never sent back to the UI — only whether one is set.
//! The older ANTHROPIC_API_KEY / ANTHROPIC_MODEL still work for Claude.

use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Mutex;

use crate::youtube::set_env_line;
use crate::Settings;

#[derive(Clone, Copy, PartialEq)]
pub enum Wire { Anthropic, Gemini, OpenAi }

impl Wire {
    fn id(self) -> &'static str { match self { Wire::Anthropic => "anthropic", Wire::Gemini => "gemini", Wire::OpenAi => "openai" } }
    fn parse(s: &str) -> Wire { match s { "anthropic" => Wire::Anthropic, "gemini" => Wire::Gemini, _ => Wire::OpenAi } }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Group { Cloud, Gateway, Local }

impl Group {
    fn id(self) -> &'static str { match self { Group::Cloud => "cloud", Group::Gateway => "gateway", Group::Local => "local" } }
}

/// A built-in connector.
struct Builtin {
    id: &'static str,
    name: &'static str,
    wire: Wire,
    group: Group,
    base: &'static str,
    needs_key: bool,
    key_url: &'static str,
    note: &'static str,
    /// Where the model list lives when it isn't `<base>/models`.
    models_url: &'static str,
    /// Header that carries the key instead of `Authorization: Bearer` (e.g. Azure's `api-key`).
    header: &'static str,
    /// The endpoint has a per-account part the user must fill in.
    base_hint: &'static str,
    /// "Sign in" works (OAuth PKCE) — no key to paste.
    oauth: bool,
}

const fn b(id: &'static str, name: &'static str, wire: Wire, group: Group, base: &'static str, key_url: &'static str, note: &'static str) -> Builtin {
    Builtin { id, name, wire, group, base, needs_key: !matches!(group, Group::Local), key_url, note, models_url: "", header: "", base_hint: "", oauth: false }
}

const BUILTINS: &[Builtin] = &[
    // --- model makers
    b("anthropic", "Claude (Anthropic)", Wire::Anthropic, Group::Cloud, "https://api.anthropic.com/v1", "https://console.anthropic.com/settings/keys", "Best for analysis and long reports"),
    b("openai", "OpenAI (ChatGPT)", Wire::OpenAi, Group::Cloud, "https://api.openai.com/v1", "https://platform.openai.com/api-keys", "GPT models"),
    b("gemini", "Google Gemini", Wire::Gemini, Group::Cloud, "https://generativelanguage.googleapis.com/v1beta", "https://aistudio.google.com/apikey", "Generous free tier"),
    b("mistral", "Mistral", Wire::OpenAi, Group::Cloud, "https://api.mistral.ai/v1", "https://console.mistral.ai/api-keys", "European models"),
    b("xai", "xAI (Grok)", Wire::OpenAi, Group::Cloud, "https://api.x.ai/v1", "https://console.x.ai", "Grok models"),
    b("deepseek", "DeepSeek", Wire::OpenAi, Group::Cloud, "https://api.deepseek.com/v1", "https://platform.deepseek.com/api_keys", "Low-cost reasoning models"),
    b("perplexity", "Perplexity", Wire::OpenAi, Group::Cloud, "https://api.perplexity.ai", "https://www.perplexity.ai/settings/api", "Answers with live web search"),
    Builtin { models_url: "https://api.cohere.com/v1/models?endpoint=chat",
        ..b("cohere", "Cohere", Wire::OpenAi, Group::Cloud, "https://api.cohere.ai/compatibility/v1", "https://dashboard.cohere.com/api-keys", "Command models, strong at business writing") },
    b("moonshot", "Moonshot (Kimi)", Wire::OpenAi, Group::Cloud, "https://api.moonshot.ai/v1", "https://platform.moonshot.ai/console/api-keys", "Kimi models, long context"),
    b("qwen", "Alibaba Qwen", Wire::OpenAi, Group::Cloud, "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", "https://modelstudio.console.alibabacloud.com/?tab=playground#/api-key", "Qwen models (international endpoint)"),
    b("zai", "Z.ai (GLM)", Wire::OpenAi, Group::Cloud, "https://api.z.ai/api/paas/v4", "https://z.ai/manage-apikey/apikey-list", "GLM models"),
    // --- clouds and gateways that host many models
    Builtin { oauth: true, ..b("openrouter", "OpenRouter", Wire::OpenAi, Group::Gateway, "https://openrouter.ai/api/v1", "https://openrouter.ai/keys", "Sign in once — reach Claude, GPT, Gemini, Llama and hundreds more") },
    Builtin { header: "api-key", base_hint: "https://<your-resource>.openai.azure.com/openai/v1",
        ..b("azure", "Azure OpenAI", Wire::OpenAi, Group::Gateway, "", "https://portal.azure.com/#view/Microsoft_Azure_ProjectOxford/CognitiveServicesHub/~/OpenAI", "Your company's Azure deployment — model = deployment name") },
    Builtin { base_hint: "https://bedrock-runtime.<region>.amazonaws.com/openai/v1",
        ..b("bedrock", "AWS Bedrock", Wire::OpenAi, Group::Gateway, "https://bedrock-runtime.us-east-1.amazonaws.com/openai/v1", "https://console.aws.amazon.com/bedrock/home#/api-keys", "Bedrock API key; change the region in the endpoint if needed") },
    Builtin { models_url: "https://models.github.ai/catalog/models",
        ..b("github", "GitHub Models", Wire::OpenAi, Group::Gateway, "https://models.github.ai/inference", "https://github.com/settings/personal-access-tokens/new", "Free tier with a GitHub token (models:read)") },
    b("huggingface", "Hugging Face", Wire::OpenAi, Group::Gateway, "https://router.huggingface.co/v1", "https://huggingface.co/settings/tokens", "Open models through HF Inference Providers"),
    b("groq", "Groq", Wire::OpenAi, Group::Gateway, "https://api.groq.com/openai/v1", "https://console.groq.com/keys", "Very fast open models"),
    b("cerebras", "Cerebras", Wire::OpenAi, Group::Gateway, "https://api.cerebras.ai/v1", "https://cloud.cerebras.ai", "Very fast open models"),
    b("together", "Together AI", Wire::OpenAi, Group::Gateway, "https://api.together.xyz/v1", "https://api.together.xyz/settings/api-keys", "Open-source models"),
    b("fireworks", "Fireworks AI", Wire::OpenAi, Group::Gateway, "https://api.fireworks.ai/inference/v1", "https://fireworks.ai/account/api-keys", "Open-source models"),
    b("deepinfra", "DeepInfra", Wire::OpenAi, Group::Gateway, "https://api.deepinfra.com/v1/openai", "https://deepinfra.com/dash/api_keys", "Low-cost open models"),
    b("sambanova", "SambaNova", Wire::OpenAi, Group::Gateway, "https://api.sambanova.ai/v1", "https://cloud.sambanova.ai/apis", "Fast Llama and DeepSeek"),
    b("nvidia", "NVIDIA NIM", Wire::OpenAi, Group::Gateway, "https://integrate.api.nvidia.com/v1", "https://build.nvidia.com", "Free credits on build.nvidia.com"),
    b("nebius", "Nebius AI Studio", Wire::OpenAi, Group::Gateway, "https://api.studio.nebius.com/v1", "https://studio.nebius.com/settings/api-keys", "Open models, EU hosting"),
    b("vercel", "Vercel AI Gateway", Wire::OpenAi, Group::Gateway, "https://ai-gateway.vercel.sh/v1", "https://vercel.com/dashboard/ai-gateway", "One key for many providers"),
    Builtin { base_hint: "https://api.cloudflare.com/client/v4/accounts/<account-id>/ai/v1",
        ..b("cloudflare", "Cloudflare Workers AI", Wire::OpenAi, Group::Gateway, "", "https://dash.cloudflare.com/profile/api-tokens", "Put your account id in the endpoint") },
    // --- on this Mac
    b("ollama", "Ollama", Wire::OpenAi, Group::Local, "http://localhost:11434/v1", "https://ollama.com/download", "Free, private, runs on this Mac"),
    b("lmstudio", "LM Studio", Wire::OpenAi, Group::Local, "http://localhost:1234/v1", "https://lmstudio.ai", "Free, private, runs on this Mac"),
    b("jan", "Jan", Wire::OpenAi, Group::Local, "http://localhost:1337/v1", "https://jan.ai", "Free, private, runs on this Mac"),
    b("llamacpp", "llama.cpp server", Wire::OpenAi, Group::Local, "http://localhost:8080/v1", "https://github.com/ggml-org/llama.cpp", "Free, private, runs on this Mac"),
    b("vllm", "vLLM", Wire::OpenAi, Group::Local, "http://localhost:8000/v1", "https://docs.vllm.ai", "Your own GPU server; change the endpoint if it's on another machine"),
    // kept for anyone who set it up before "Add your own" existed; hidden unless connected
    b("custom", "Custom (OpenAI-compatible)", Wire::OpenAi, Group::Gateway, "", "", "Any endpoint that speaks the OpenAI API"),
];

/// A connector as the rest of the module sees it: built-in or added by the user.
#[derive(Clone)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub wire: Wire,
    group: Group,
    base: String,
    needs_key: bool,
    key_url: String,
    note: String,
    models_url: String,
    header: String,
    base_hint: String,
    oauth: bool,
    custom: bool,
}

fn up(id: &str) -> String { id.to_uppercase() }

fn customs(s: &Settings) -> Vec<String> {
    s.get("AI_CUSTOMS").unwrap_or_default().split(',').map(str::trim).filter(|x| !x.is_empty()).map(str::to_string).collect()
}

fn all(s: &Settings) -> Vec<Provider> {
    let mut v: Vec<Provider> = BUILTINS.iter().map(|b| Provider {
        id: b.id.into(), name: b.name.into(), wire: b.wire, group: b.group, base: b.base.into(), needs_key: b.needs_key,
        key_url: b.key_url.into(), note: b.note.into(), models_url: b.models_url.into(), header: b.header.into(),
        base_hint: b.base_hint.into(), oauth: b.oauth, custom: false,
    }).collect();
    for id in customs(s) {
        let u = up(&id);
        v.push(Provider {
            name: s.get(&format!("AI_NAME_{u}")).unwrap_or(&id).to_string(),
            wire: Wire::parse(s.get(&format!("AI_WIRE_{u}")).unwrap_or("openai")),
            group: Group::Gateway, base: String::new(), needs_key: false, key_url: String::new(),
            note: "Added by you".into(), models_url: String::new(),
            header: s.get(&format!("AI_HEADER_{u}")).unwrap_or_default().to_string(),
            base_hint: "https://…/v1".into(), oauth: false, custom: true, id,
        });
    }
    v
}

fn find(s: &Settings, id: &str) -> Result<Provider> {
    all(s).into_iter().find(|p| p.id == id).ok_or_else(|| anyhow!("unknown AI provider '{id}'"))
}

fn key_of(s: &Settings, p: &Provider) -> Option<String> {
    s.get(&format!("AI_KEY_{}", up(&p.id))).map(str::to_string)
        .or_else(|| if p.id == "anthropic" { s.get("ANTHROPIC_API_KEY").map(str::to_string) } else { None })
}

fn model_of(s: &Settings, p: &Provider) -> Option<String> {
    s.get(&format!("AI_MODEL_{}", up(&p.id))).map(str::to_string)
        .or_else(|| if p.id == "anthropic" { s.get("ANTHROPIC_MODEL").map(str::to_string) } else { None })
}

fn base_of(s: &Settings, p: &Provider) -> String {
    s.get(&format!("AI_BASE_{}", up(&p.id))).map(str::to_string).unwrap_or_else(|| p.base.clone()).trim_end_matches('/').to_string()
}

fn connected(s: &Settings, p: &Provider) -> bool {
    let has_key = key_of(s, p).is_some();
    let marked = s.get(&format!("AI_ON_{}", up(&p.id))).is_some();
    (p.needs_key && has_key) || (!p.needs_key && (marked || has_key))
}

/// Attach the key the way this provider expects it.
fn auth(rq: reqwest::RequestBuilder, p: &Provider, key: Option<&str>) -> reqwest::RequestBuilder {
    let Some(k) = key else { return rq };
    match p.wire {
        Wire::Anthropic if p.header.is_empty() => rq.header("x-api-key", k),
        Wire::Gemini if p.header.is_empty() => rq.header("x-goog-api-key", k),
        _ if !p.header.is_empty() => rq.header(p.header.as_str(), k),
        _ => rq.bearer_auth(k),
    }
}

/// Which provider answers when none is named: AI_DEFAULT, else the first connected one.
pub fn default_id(s: &Settings) -> Option<String> {
    let ps = all(s);
    if let Some(d) = s.get("AI_DEFAULT") {
        if ps.iter().any(|p| p.id == d && connected(s, p)) { return Some(d.to_string()); }
    }
    ps.iter().find(|p| connected(s, p)).map(|p| p.id.clone())
}

/// Catalog + connection state for the UI. No secrets.
pub fn status(dir: &Path) -> Value {
    let s = Settings::load(dir).unwrap_or_default();
    let def = default_id(&s);
    json!({
        "default": def,
        "providers": all(&s).iter().filter(|p| p.id != "custom" || connected(&s, p)).map(|p| json!({
            "id": p.id, "name": p.name, "note": p.note, "key_url": p.key_url, "needs_key": p.needs_key,
            "group": if p.custom { "yours" } else { p.group.id() }, "wire": p.wire.id(), "header": p.header,
            "connected": connected(&s, p), "model": model_of(&s, p), "base": base_of(&s, p), "base_hint": p.base_hint,
            "default": def.as_deref() == Some(p.id.as_str()),
            "editable_base": p.custom || p.id == "custom" || !p.base_hint.is_empty() || !p.needs_key,
            "oauth": p.oauth, "custom": p.custom,
        })).collect::<Vec<_>>(),
    })
}

/// List the models a provider offers (needs the key saved first).
pub async fn models(dir: &Path, id: &str) -> Result<Vec<String>> {
    let s = Settings::load(dir)?;
    let p = find(&s, id)?;
    let base = base_of(&s, &p);
    if base.is_empty() { bail!("set the endpoint URL first"); }
    let key = key_of(&s, &p);
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build()?;
    let url = if !p.models_url.is_empty() { p.models_url.clone() } else {
        match p.wire { Wire::Anthropic => format!("{base}/models?limit=100"), Wire::Gemini => format!("{base}/models?pageSize=200"), Wire::OpenAi => format!("{base}/models") }
    };
    let mut rq = auth(http.get(&url), &p, key.as_deref());
    if p.wire == Wire::Anthropic { rq = rq.header("anthropic-version", "2023-06-01"); }
    let r = rq.send().await.map_err(|e| anyhow!("can't reach {base} ({e})"))?;
    let code = r.status();
    let v: Value = r.json().await.unwrap_or(json!({}));
    if let Some(e) = v.get("error") { bail!("{}", e["message"].as_str().or(e.as_str()).unwrap_or("provider error")); }
    if !code.is_success() { bail!("{} answered {code} — check the key and endpoint", p.name); }
    let mut ids: Vec<String> = match p.wire {
        Wire::Gemini => v["models"].as_array().into_iter().flatten()
            .filter(|m| m["supportedGenerationMethods"].as_array().is_some_and(|a| a.iter().any(|x| x == "generateContent")))
            .filter_map(|m| m["name"].as_str().map(|n| n.trim_start_matches("models/").to_string())).collect(),
        _ => v["data"].as_array().or(v["models"].as_array()).or(v.as_array()).into_iter().flatten()
            .filter_map(|m| m["id"].as_str().or(m["name"].as_str()).or(m.as_str()).map(str::to_string)).collect(),
    };
    // hide embedding / audio / image models
    ids.retain(|m| { let l = m.to_lowercase(); !["embed", "whisper", "tts", "dall-e", "image", "moderation", "audio", "transcribe", "realtime", "rerank"].iter().any(|x| l.contains(x)) });
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn check_base(b: &str) -> Result<()> {
    if !(b.starts_with("http://") || b.starts_with("https://")) { bail!("endpoint must start with http:// or https://"); }
    if b.contains('<') { bail!("replace the <…> part of the endpoint with your own value"); }
    Ok(())
}

/// Save a provider's key / model / endpoint. Empty strings leave a field unchanged.
pub fn save(dir: &Path, id: &str, key: Option<&str>, model: Option<&str>, base: Option<&str>) -> Result<()> {
    let s = Settings::load(dir)?;
    let p = find(&s, id)?;
    let u = up(&p.id);
    if let Some(k) = key.map(str::trim).filter(|k| !k.is_empty()) {
        if k.contains(char::is_whitespace) { bail!("that key has spaces in it — paste it again"); }
        set_env_line(dir, &format!("AI_KEY_{u}"), k)?;
    }
    if let Some(m) = model.map(str::trim).filter(|m| !m.is_empty()) { set_env_line(dir, &format!("AI_MODEL_{u}"), m)?; }
    if let Some(b) = base.map(str::trim).filter(|b| !b.is_empty()) {
        check_base(b)?;
        set_env_line(dir, &format!("AI_BASE_{u}"), b)?;
    } else if base_of(&s, &p).is_empty() {
        bail!("{} needs its endpoint URL — e.g. {}", p.name, if p.base_hint.is_empty() { "https://…/v1" } else { &p.base_hint });
    }
    if !p.needs_key { set_env_line(dir, &format!("AI_ON_{u}"), "1")?; }
    Ok(())
}

/// Register a connector the catalog doesn't have. Returns its id.
pub fn add_custom(dir: &Path, name: &str, base: &str, wire: &str, header: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() { bail!("give it a name"); }
    let base = base.trim();
    check_base(base)?;
    let header = header.trim();
    if !header.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') { bail!("the auth header name can only use letters, digits, - and _"); }
    let s = Settings::load(dir)?;
    let slug: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect();
    let slug = slug.trim_matches('_').chars().take(24).collect::<String>();
    let stem = format!("c_{}", if slug.is_empty() { "ai".into() } else { slug });
    let taken = all(&s).into_iter().map(|p| p.id).collect::<Vec<_>>();
    let id = (1..).map(|n| if n == 1 { stem.clone() } else { format!("{stem}{n}") }).find(|c| !taken.contains(c)).unwrap();
    let u = up(&id);
    set_env_line(dir, &format!("AI_NAME_{u}"), &name.replace(['\n', '\r', '='], " "))?;
    set_env_line(dir, &format!("AI_WIRE_{u}"), Wire::parse(wire).id())?;
    set_env_line(dir, &format!("AI_BASE_{u}"), base)?;
    set_env_line(dir, &format!("AI_HEADER_{u}"), header)?;
    set_env_line(dir, &format!("AI_ON_{u}"), "1")?;
    let mut ids = customs(&s);
    ids.push(id.clone());
    set_env_line(dir, "AI_CUSTOMS", &ids.join(","))?;
    Ok(id)
}

pub fn disconnect(dir: &Path, id: &str) -> Result<()> {
    let s = Settings::load(dir)?;
    let p = find(&s, id)?;
    let u = up(&p.id);
    for k in ["AI_KEY", "AI_MODEL", "AI_BASE", "AI_ON"] { set_env_line(dir, &format!("{k}_{u}"), "")?; }
    if p.id == "anthropic" { set_env_line(dir, "ANTHROPIC_API_KEY", "")?; }
    if p.custom {
        for k in ["AI_NAME", "AI_WIRE", "AI_HEADER"] { set_env_line(dir, &format!("{k}_{u}"), "")?; }
        let ids: Vec<String> = customs(&s).into_iter().filter(|x| x != &p.id).collect();
        set_env_line(dir, "AI_CUSTOMS", &ids.join(","))?;
    }
    Ok(())
}

pub fn set_default(dir: &Path, id: &str) -> Result<()> {
    let s = Settings::load(dir)?;
    find(&s, id)?;
    set_env_line(dir, "AI_DEFAULT", id)
}

/// Send one prompt; returns (answer, "Provider · model").
pub async fn complete(dir: &Path, provider: Option<&str>, system: &str, user: &str, max_tokens: u32) -> Result<(String, String)> {
    let s = Settings::load(dir)?;
    let id = match provider.filter(|p| !p.is_empty()) {
        Some(p) => p.to_string(),
        None => default_id(&s).ok_or_else(|| anyhow!("No AI connected yet. Open Settings → AI connections and connect one (Claude, ChatGPT, Gemini, a local Ollama model…)."))?,
    };
    let p = find(&s, &id)?;
    if !connected(&s, &p) { bail!("{} isn't connected — open Settings → AI connections.", p.name); }
    let model = model_of(&s, &p).or_else(|| if p.id == "anthropic" { Some("claude-sonnet-5-5".into()) } else { None })
        .ok_or_else(|| anyhow!("Pick a model for {} in Settings → AI connections.", p.name))?;
    let base = base_of(&s, &p);
    let key = key_of(&s, &p);
    let http = reqwest::Client::builder().timeout(std::time::Duration::from_secs(300)).build()?;
    let reach = |e: reqwest::Error| anyhow!("can't reach {} ({e})", p.name);
    let text = match p.wire {
        Wire::Anthropic => {
            let v: Value = auth(http.post(format!("{base}/messages")), &p, key.as_deref()).header("anthropic-version", "2023-06-01")
                .json(&json!({"model": model, "max_tokens": max_tokens, "system": system, "messages": [{"role": "user", "content": user}]}))
                .send().await.map_err(reach)?.json().await?;
            if let Some(e) = v.get("error") { bail!("{}: {}", p.name, e["message"].as_str().unwrap_or("error")); }
            v["content"].as_array().into_iter().flatten().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n")
        }
        Wire::Gemini => {
            let v: Value = auth(http.post(format!("{base}/models/{model}:generateContent")), &p, key.as_deref())
                .json(&json!({"systemInstruction": {"parts": [{"text": system}]},
                              "contents": [{"role": "user", "parts": [{"text": user}]}],
                              "generationConfig": {"maxOutputTokens": max_tokens}}))
                .send().await.map_err(reach)?.json().await?;
            if let Some(e) = v.get("error") { bail!("{}: {}", p.name, e["message"].as_str().unwrap_or("error")); }
            v["candidates"][0]["content"]["parts"].as_array().into_iter().flatten().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("")
        }
        Wire::OpenAi => {
            let mut rq = auth(http.post(format!("{base}/chat/completions")), &p, key.as_deref())
                .json(&json!({"model": model, "max_tokens": max_tokens,
                              "messages": [{"role": "system", "content": system}, {"role": "user", "content": user}]}));
            if p.id == "openrouter" { rq = rq.header("X-Title", "Creator Pulse"); }
            let v: Value = rq.send().await.map_err(reach)?.json().await?;
            if let Some(e) = v.get("error") { bail!("{}: {}", p.name, e["message"].as_str().or(e.as_str()).unwrap_or("error")); }
            v["choices"][0]["message"]["content"].as_str().unwrap_or_default().to_string()
        }
    };
    if text.trim().is_empty() { bail!("{} returned an empty answer", p.name); }
    Ok((text, format!("{} · {model}", p.name)))
}

/// Quick round-trip to prove the connection works.
pub async fn test(dir: &Path, id: &str) -> Result<String> {
    let (t, who) = complete(dir, Some(id), "Reply with exactly: ok", "ping", 20).await?;
    Ok(format!("✓ {who} answered: {}", t.trim().chars().take(40).collect::<String>()))
}

// ---------------------------------------------------------------- sign in (OAuth PKCE)

/// Where the last sign-in got to: "" idle, "waiting", "ok", or "error: …".
static SIGNIN: Mutex<String> = Mutex::new(String::new());

fn signin_set(v: &str) { *SIGNIN.lock().unwrap() = v.to_string(); }

fn b64url(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

/// Start "Sign in with OpenRouter": listens on a localhost port for the redirect, swaps the code
/// for a key, saves it. Returns the page to open in the browser; poll `signin_status` after.
pub async fn signin_start(dir: &Path, id: &str) -> Result<String> {
    if id != "openrouter" { bail!("sign-in isn't available for {id} — paste an API key instead"); }
    use sha2::Digest;
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|e| anyhow!("no randomness: {e}"))?;
    let verifier = b64url(&raw);
    let challenge = b64url(&sha2::Sha256::digest(verifier.as_bytes()));
    let mut st = [0u8; 16];
    getrandom::fill(&mut st).map_err(|e| anyhow!("no randomness: {e}"))?;
    let state = b64url(&st);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let port = listener.local_addr()?.port();
    let callback = format!("http://localhost:{port}/callback");
    let url = format!("https://openrouter.ai/auth?callback_url={}&code_challenge={challenge}&code_challenge_method=S256&state={state}&key_label=Creator%20Pulse",
        urlenc(&callback));
    signin_set("waiting");
    let dir = dir.to_path_buf();
    tokio::spawn(async move {
        let r = tokio::time::timeout(std::time::Duration::from_secs(600), signin_wait(listener, &dir, &verifier, &state)).await;
        match r {
            Ok(Ok(())) => signin_set("ok"),
            Ok(Err(e)) => signin_set(&format!("error: {e}")),
            Err(_) => signin_set("error: sign-in timed out — try again"),
        }
    });
    Ok(url)
}

fn urlenc(s: &str) -> String {
    s.bytes().map(|c| if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) { (c as char).to_string() } else { format!("%{c:02X}") }).collect()
}

fn query_param(target: &str, name: &str) -> Option<String> {
    let q = target.split_once('?')?.1;
    q.split('&').filter_map(|kv| kv.split_once('=')).find(|(k, _)| *k == name).map(|(_, v)| {
        let mut out = Vec::new();
        let b = v.as_bytes();
        let mut i = 0;
        while i < b.len() {
            match b[i] {
                b'%' if i + 2 < b.len() => {
                    out.push(u8::from_str_radix(&v[i + 1..i + 3], 16).unwrap_or(b'?'));
                    i += 3;
                }
                b'+' => { out.push(b' '); i += 1; }
                c => { out.push(c); i += 1; }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    })
}

async fn signin_wait(listener: tokio::net::TcpListener, dir: &Path, verifier: &str, state: &str) -> Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    loop {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 8192];
        let n = sock.read(&mut buf).await.unwrap_or(0);
        let head = String::from_utf8_lossy(&buf[..n]).to_string();
        let target = head.split_whitespace().nth(1).unwrap_or("").to_string();
        if !target.starts_with("/callback") {
            let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            continue;
        }
        let page = |msg: &str| format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n<!doctype html><meta charset=utf-8><title>Creator Pulse</title><body style=\"font:16px system-ui;padding:40px\"><h2>{msg}</h2><p>You can close this tab and go back to Creator Pulse.</p>");
        let result: Result<()> = async {
            if query_param(&target, "state").as_deref() != Some(state) { bail!("the sign-in reply didn't match — try again"); }
            let code = query_param(&target, "code").ok_or_else(|| anyhow!("OpenRouter didn't send a code (sign-in cancelled?)"))?;
            let v: Value = reqwest::Client::new().post("https://openrouter.ai/api/v1/auth/keys")
                .json(&json!({"code": code, "code_verifier": verifier, "code_challenge_method": "S256"}))
                .send().await?.json().await?;
            let key = v["key"].as_str().ok_or_else(|| anyhow!("OpenRouter: {}", v["error"]["message"].as_str().unwrap_or("no key returned")))?;
            save(dir, "openrouter", Some(key), None, None)?;
            Ok(())
        }.await;
        let msg = match &result { Ok(()) => "✓ Signed in to OpenRouter".to_string(), Err(e) => format!("✗ {}", e.to_string().replace('<', "&lt;")) };
        let _ = sock.write_all(page(&msg).as_bytes()).await;
        return result;
    }
}

pub fn signin_status() -> String { SIGNIN.lock().unwrap().clone() }

/// After a save: the fresh status plus the model list (or why it couldn't be read).
async fn saved(dir: &Path, id: String) -> Value {
    match models(dir, &id).await {
        Ok(ms) => json!({"ok": true, "id": id, "models": ms, "status": status(dir)}),
        Err(e) => json!({"ok": true, "id": id, "models": [], "models_error": e.to_string(), "status": status(dir)}),
    }
}

/// One entry point for the UI (desktop command and local server share it).
pub async fn action(dir: &Path, name: &str, a: &Value) -> Result<Value> {
    let st = |k: &str| a[k].as_str().map(str::to_string);
    let id = st("id").unwrap_or_default();
    Ok(match name {
        "status" => status(dir),
        "models" => json!({"models": models(dir, &id).await?}),
        "save" => {
            save(dir, &id, st("key").as_deref(), st("model").as_deref(), st("base").as_deref())?;
            saved(dir, id).await
        }
        "add" => {
            let nid = add_custom(dir, &st("name").unwrap_or_default(), &st("base").unwrap_or_default(),
                &st("wire").unwrap_or_default(), &st("header").unwrap_or_default())?;
            if let Some(k) = st("key").filter(|k| !k.trim().is_empty()) { save(dir, &nid, Some(&k), None, None)?; }
            saved(dir, nid).await
        }
        "signin" => json!({"url": signin_start(dir, &id).await?}),
        "signin_status" => {
            let v = signin_status();
            json!({"state": v, "status": if v == "ok" { status(dir) } else { Value::Null }})
        }
        "disconnect" => { disconnect(dir, &id)?; status(dir) }
        "default" => { set_default(dir, &id)?; status(dir) }
        "test" => json!({"message": test(dir, &id).await?}),
        "ask" => {
            let h = st("handle").filter(|h| h != "all");
            let (text, who) = crate::ask_with(dir, &st("question").unwrap_or_default(), h.as_deref(), st("provider").as_deref().filter(|p| !p.is_empty())).await?;
            json!({"answer": text, "model": who})
        }
        _ => bail!("unknown action {name}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_param_decodes() {
        assert_eq!(query_param("/callback?code=a%2Fb+c&state=x", "code").as_deref(), Some("a/b c"));
        assert_eq!(query_param("/callback?code=abc&state=x", "state").as_deref(), Some("x"));
        assert_eq!(query_param("/callback", "code"), None);
    }

    #[test]
    fn urlenc_encodes_callback() {
        assert_eq!(urlenc("http://localhost:5/callback"), "http%3A%2F%2Flocalhost%3A5%2Fcallback");
    }

    #[test]
    fn catalog_ids_unique() {
        let s = Settings::default();
        let ids: Vec<_> = all(&s).into_iter().map(|p| p.id).collect();
        let mut d = ids.clone(); d.sort(); d.dedup();
        assert_eq!(ids.len(), d.len());
    }
}
