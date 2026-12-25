//! Sign-in for the Creator Pulse app (desktop app and local server).
//!
//! Works today, with nothing to set up:
//! * Passkey: Touch ID, Face ID, iCloud Keychain, Google Password Manager, Windows Hello or a phone.
//!   Add one from Settings → Account once signed in; then sign in with no password. Only the public key
//!   is stored (auth.json). Needs a browser at http://localhost (WebAuthn does not allow bare IPs).
//! * Email + password: a local account; the password is stored only as an Argon2 hash in auth.json.
//! * Google: reuses the YouTube OAuth client (YT_CLIENT_ID / YT_CLIENT_SECRET), scopes openid email profile.
//!
//! Switch on by adding keys to .env (each provider's own developer console; redirect URL
//! http://127.0.0.1:8766/callback):
//! * GitHub     AUTH_GITHUB_CLIENT_ID / _SECRET
//! * LinkedIn   AUTH_LINKEDIN_CLIENT_ID / _SECRET   (a separate app with "Sign In with LinkedIn using OpenID Connect")
//! * Phone      TWILIO_ACCOUNT_SID / TWILIO_AUTH_TOKEN / TWILIO_VERIFY_SID (Twilio Verify: SMS or WhatsApp codes)
//! * Apple      needs an Apple Developer account and a signed client secret; listed, not enabled yet.
//!
//! Who may sign in: the first account created is the owner. Later sign-ins must be that email, or one
//! listed in AUTH_ALLOWED_EMAILS (comma-separated). Sessions last 30 days.

use anyhow::{anyhow, bail, Context, Result};
use argon2::{password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString}, Argon2};
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::{Path, PathBuf},
};

use crate::youtube::pct_encode;
use crate::Settings;

const REDIRECT: &str = "http://127.0.0.1:8766/callback";

struct Provider { id: &'static str, name: &'static str, auth: &'static str, token: &'static str, user: &'static str, scope: &'static str, key: &'static str }

const PROVIDERS: &[Provider] = &[
    Provider { id: "google", name: "Google", auth: "https://accounts.google.com/o/oauth2/v2/auth", token: "https://oauth2.googleapis.com/token", user: "https://openidconnect.googleapis.com/v1/userinfo", scope: "openid email profile", key: "GOOGLE" },
    Provider { id: "github", name: "GitHub", auth: "https://github.com/login/oauth/authorize", token: "https://github.com/login/oauth/access_token", user: "https://api.github.com/user", scope: "read:user user:email", key: "GITHUB" },
    Provider { id: "linkedin", name: "LinkedIn", auth: "https://www.linkedin.com/oauth/v2/authorization", token: "https://www.linkedin.com/oauth/v2/accessToken", user: "https://api.linkedin.com/v2/userinfo", scope: "openid profile email", key: "LINKEDIN" },
];

fn store_path(dir: &Path) -> PathBuf { dir.join("auth.json") }

fn load_store(dir: &Path) -> Value {
    fs::read_to_string(store_path(dir)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({"users": [], "sessions": []}))
}

fn save_store(dir: &Path, v: &Value) -> Result<()> {
    let p = store_path(dir);
    fs::write(&p, serde_json::to_string_pretty(v)?)?;
    #[cfg(unix)]
    { use std::os::unix::fs::PermissionsExt; let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o600)); }
    Ok(())
}

fn random_hex(n: usize) -> Result<String> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).map_err(|e| anyhow!("no randomness: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn client(s: &Settings, p: &Provider) -> Option<(String, String)> {
    let id = s.get(&format!("AUTH_{}_CLIENT_ID", p.key)).map(str::to_string)
        .or_else(|| if p.id == "google" { s.get("YT_CLIENT_ID").map(str::to_string) } else { None })?;
    let secret = s.get(&format!("AUTH_{}_CLIENT_SECRET", p.key)).map(str::to_string)
        .or_else(|| if p.id == "google" { s.get("YT_CLIENT_SECRET").map(str::to_string) } else { None })?;
    Some((id, secret))
}

fn phone_ready(s: &Settings) -> bool {
    ["TWILIO_ACCOUNT_SID", "TWILIO_AUTH_TOKEN", "TWILIO_VERIFY_SID"].iter().all(|k| s.get(k).is_some())
}

fn norm_email(e: &str) -> String { e.trim().to_lowercase() }

/// Is this email allowed to sign in? First account = owner; others need AUTH_ALLOWED_EMAILS.
fn allowed(s: &Settings, store: &Value, email: &str) -> bool {
    let users = store["users"].as_array().cloned().unwrap_or_default();
    if users.is_empty() { return true; }
    if users.iter().any(|u| u["email"].as_str() == Some(email)) { return true; }
    s.get("AUTH_ALLOWED_EMAILS").unwrap_or("").split(',').map(norm_email).any(|a| a == email)
}

fn new_session(dir: &Path, store: &mut Value, email: &str, method: &str) -> Result<Value> {
    // Two-step verification: a passkey already proves the device and the person, so it skips the code.
    let has_mfa = store["users"].as_array().and_then(|l| l.iter().find(|u| u["email"].as_str() == Some(email))).is_some_and(|u| u["totp"]["secret"].is_string());
    if has_mfa && method != "passkey" {
        let ticket = random_hex(24)?;
        let now = Utc::now();
        if !store["mfa_tickets"].is_array() { store["mfa_tickets"] = json!([]); }
        let l = store["mfa_tickets"].as_array_mut().unwrap();
        l.retain(|t| t["expires"].as_str().is_some_and(|e| e > now.to_rfc3339().as_str()));
        l.push(json!({"ticket": ticket, "email": email, "method": method, "tries": 0, "expires": (now + Duration::minutes(5)).to_rfc3339()}));
        save_store(dir, store)?;
        return Ok(json!({"ok": true, "need_2fa": true, "ticket": ticket}));
    }
    open_session(dir, store, email, method)
}

fn open_session(dir: &Path, store: &mut Value, email: &str, method: &str) -> Result<Value> {
    let token = random_hex(32)?;
    let now = Utc::now();
    let sessions = store["sessions"].as_array_mut().unwrap();
    sessions.retain(|x| x["expires"].as_str().is_some_and(|e| e > now.to_rfc3339().as_str()));
    sessions.push(json!({"token": token, "email": email, "method": method, "created": now.to_rfc3339(), "expires": (now + Duration::days(30)).to_rfc3339()}));
    save_store(dir, store)?;
    let user = store["users"].as_array().unwrap().iter().find(|u| u["email"].as_str() == Some(email)).cloned().unwrap_or(json!({}));
    Ok(json!({"ok": true, "token": token, "user": {"name": user["name"], "email": email}, "method": method}))
}

/// Create or update a user from a provider sign-in.
fn upsert_user(store: &mut Value, email: &str, name: &str, method: &str) {
    let users = store["users"].as_array_mut().unwrap();
    if let Some(u) = users.iter_mut().find(|u| u["email"].as_str() == Some(email)) {
        let ms = u["methods"].as_array_mut();
        if let Some(ms) = ms { if !ms.iter().any(|m| m == method) { ms.push(json!(method)); } }
        if u["name"].as_str().unwrap_or("").is_empty() && !name.is_empty() { u["name"] = json!(name); }
    } else {
        let role = if users.is_empty() { "owner" } else { "member" };
        users.push(json!({"email": email, "name": name, "methods": [method], "role": role, "created": Utc::now().to_rfc3339()}));
    }
}

pub fn status(dir: &Path, token: Option<&str>) -> Value {
    let s = Settings::load(dir).unwrap_or_default();
    let store = load_store(dir);
    let now = Utc::now().to_rfc3339();
    let session = token.and_then(|t| store["sessions"].as_array()?.iter().find(|x| x["token"].as_str() == Some(t) && x["expires"].as_str().is_some_and(|e| e > now.as_str())).cloned());
    let user = session.as_ref().and_then(|se| store["users"].as_array()?.iter().find(|u| u["email"] == se["email"]).cloned());
    let mut methods = vec![json!({"id": "password", "name": "Email and password", "enabled": true})];
    for p in PROVIDERS { methods.push(json!({"id": p.id, "name": p.name, "enabled": client(&s, p).is_some()})); }
    methods.push(json!({"id": "phone", "name": "Phone", "enabled": phone_ready(&s)}));
    methods.push(json!({"id": "apple", "name": "Apple", "enabled": false, "note": "needs an Apple Developer account"}));
    methods.insert(0, json!({"id": "passkey", "name": "Passkey", "enabled": true, "has_any": store["users"].as_array().is_some_and(|u| u.iter().any(|x| x["passkeys"].as_array().is_some_and(|p| !p.is_empty())))}));
    json!({
        "has_account": store["users"].as_array().is_some_and(|u| !u.is_empty()),
        "signed_in": user.is_some(),
        "user": user.map(|u| json!({"name": u["name"], "email": u["email"], "role": u["role"], "methods": u["methods"],
            "passkeys": u["passkeys"].as_array().map(|p| p.iter().map(|k| json!({"label": k["label"], "created": k["created"]})).collect::<Vec<_>>()).unwrap_or_default(),
            "mfa": {"enabled": u["totp"]["secret"].is_string(), "since": u["totp"]["created"], "backup_left": u["totp"]["backup"].as_array().map(|b| b.len()).unwrap_or(0)}})),
        "methods": methods,
    })
}

fn hash_password(pw: &str) -> Result<String> {
    let mut salt = [0u8; 16];
    getrandom::fill(&mut salt).map_err(|e| anyhow!("no randomness: {e}"))?;
    let salt = SaltString::encode_b64(&salt).map_err(|e| anyhow!("{e}"))?;
    Ok(Argon2::default().hash_password(pw.as_bytes(), &salt).map_err(|e| anyhow!("{e}"))?.to_string())
}

pub fn signup(dir: &Path, name: &str, email: &str, password: &str) -> Result<Value> {
    let s = Settings::load(dir).unwrap_or_default();
    let email = norm_email(email);
    if !email.contains('@') { bail!("enter a valid email"); }
    if password.chars().count() < 8 { bail!("use at least 8 characters for the password"); }
    let mut store = load_store(dir);
    if !allowed(&s, &store, &email) { bail!("this Creator Pulse belongs to someone else — ask the owner to add your email"); }
    let users = store["users"].as_array_mut().unwrap();
    if let Some(u) = users.iter().find(|u| u["email"].as_str() == Some(email.as_str())) {
        if u["password"].is_string() { bail!("an account with this email exists — sign in instead"); }
    }
    let h = hash_password(password)?;
    upsert_user(&mut store, &email, name.trim(), "password");
    if let Some(u) = store["users"].as_array_mut().unwrap().iter_mut().find(|u| u["email"].as_str() == Some(email.as_str())) { u["password"] = json!(h); }
    new_session(dir, &mut store, &email, "password")
}

pub fn login(dir: &Path, email: &str, password: &str) -> Result<Value> {
    let email = norm_email(email);
    let mut store = load_store(dir);
    let hash = store["users"].as_array().unwrap().iter().find(|u| u["email"].as_str() == Some(email.as_str()))
        .and_then(|u| u["password"].as_str().map(str::to_string));
    let ok = hash.as_deref().and_then(|h| PasswordHash::new(h).ok())
        .is_some_and(|ph| Argon2::default().verify_password(password.as_bytes(), &ph).is_ok());
    if !ok { std::thread::sleep(std::time::Duration::from_millis(600)); bail!("email or password is wrong"); }
    new_session(dir, &mut store, &email, "password")
}

pub fn logout(dir: &Path, token: &str) -> Result<Value> {
    let mut store = load_store(dir);
    store["sessions"].as_array_mut().unwrap().retain(|x| x["token"].as_str() != Some(token));
    save_store(dir, &store)?;
    Ok(json!({"ok": true}))
}

/// Browser sign-in with a provider: opens the system browser, waits for the callback on 127.0.0.1:8766.
pub async fn oauth(dir: &Path, provider: &str) -> Result<Value> {
    let s = Settings::load(dir)?;
    let p = PROVIDERS.iter().find(|p| p.id == provider).ok_or_else(|| anyhow!("unknown sign-in provider"))?;
    let (id, secret) = client(&s, p).ok_or_else(|| anyhow!("{} sign-in isn't set up yet — add AUTH_{}_CLIENT_ID and _SECRET to .env", p.name, p.key))?;
    let state = random_hex(16)?;
    let listener = TcpListener::bind("127.0.0.1:8766").context("port 8766 is busy — close other sign-in windows")?;
    listener.set_nonblocking(false)?;
    let mut url = format!("{}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={state}",
        p.auth, pct_encode(&id), pct_encode(REDIRECT), pct_encode(p.scope));
    if p.id == "google" { url.push_str("&prompt=select_account"); }
    let _ = std::process::Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" }).arg(&url).spawn();

    let (code, got_state) = tokio::task::spawn_blocking(move || -> Result<(String, String)> {
        let (mut stream, _) = listener.accept()?;
        let mut first = String::new();
        BufReader::new(&stream).read_line(&mut first)?;
        let q = first.split_whitespace().nth(1).unwrap_or("").split_once('?').map(|x| x.1).unwrap_or("").to_string();
        let param = |k: &str| q.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).map(|v| v.replace('+', " ")).unwrap_or_default();
        let ok = !param("code").is_empty();
        let msg = if ok { "You're signed in to Creator Pulse. You can close this tab." } else { "Sign-in was cancelled. Close this tab and try again." };
        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<html><body style='font-family:system-ui;padding:40px'><h2>{msg}</h2></body></html>");
        if !ok { bail!("sign-in was cancelled ({})", param("error")); }
        Ok((param("code"), param("state")))
    }).await??;
    if got_state != state { bail!("sign-in didn't match this request — try again"); }

    let http = reqwest::Client::new();
    let tok: Value = http.post(p.token).header("Accept", "application/json")
        .form(&[("grant_type", "authorization_code"), ("code", code.as_str()), ("redirect_uri", REDIRECT), ("client_id", &id), ("client_secret", &secret)])
        .send().await?.json().await?;
    let at = tok["access_token"].as_str().ok_or_else(|| anyhow!("{} didn't return a token: {}", p.name, tok["error_description"].as_str().or(tok["error"].as_str()).unwrap_or("unknown error")))?;
    let me: Value = http.get(p.user).bearer_auth(at).header("User-Agent", "CreatorPulse").send().await?.json().await?;
    let mut email = me["email"].as_str().map(norm_email).unwrap_or_default();
    if email.is_empty() && p.id == "github" {
        let es: Value = http.get("https://api.github.com/user/emails").bearer_auth(at).header("User-Agent", "CreatorPulse").send().await?.json().await?;
        email = es.as_array().into_iter().flatten().find(|e| e["primary"] == true).and_then(|e| e["email"].as_str()).map(norm_email).unwrap_or_default();
    }
    if email.is_empty() { bail!("{} didn't share an email address", p.name); }
    let name = me["name"].as_str().or(me["login"].as_str()).unwrap_or("").to_string();
    let mut store = load_store(dir);
    if !allowed(&s, &store, &email) { bail!("{email} isn't allowed on this Creator Pulse — the owner can add it to AUTH_ALLOWED_EMAILS"); }
    upsert_user(&mut store, &email, &name, p.id);
    new_session(dir, &mut store, &email, p.id)
}

fn twilio(s: &Settings) -> Result<(reqwest::Client, String, String, String)> {
    if !phone_ready(s) { bail!("phone sign-in needs a Twilio Verify service — add TWILIO_ACCOUNT_SID, TWILIO_AUTH_TOKEN and TWILIO_VERIFY_SID to .env"); }
    Ok((reqwest::Client::new(), s.get("TWILIO_ACCOUNT_SID").unwrap().into(), s.get("TWILIO_AUTH_TOKEN").unwrap().into(), s.get("TWILIO_VERIFY_SID").unwrap().into()))
}

fn e164(n: &str) -> Result<String> {
    let d: String = n.chars().filter(|c| c.is_ascii_digit() || *c == '+').collect();
    if !d.starts_with('+') || d.len() < 9 { bail!("enter the number with its country code"); }
    Ok(d)
}

pub async fn phone_start(dir: &Path, number: &str, channel: &str) -> Result<Value> {
    let s = Settings::load(dir)?;
    let (h, sid, tok, svc) = twilio(&s)?;
    let to = e164(number)?;
    let ch = if channel == "whatsapp" { "whatsapp" } else { "sms" };
    let v: Value = h.post(format!("https://verify.twilio.com/v2/Services/{svc}/Verifications")).basic_auth(&sid, Some(&tok))
        .form(&[("To", to.as_str()), ("Channel", ch)]).send().await?.json().await?;
    if v["status"].as_str() != Some("pending") { bail!("couldn't send the code: {}", v["message"].as_str().unwrap_or("unknown error")); }
    Ok(json!({"ok": true, "to": to, "channel": ch}))
}

pub async fn phone_verify(dir: &Path, number: &str, code: &str) -> Result<Value> {
    let s = Settings::load(dir)?;
    let (h, sid, tok, svc) = twilio(&s)?;
    let to = e164(number)?;
    let v: Value = h.post(format!("https://verify.twilio.com/v2/Services/{svc}/VerificationCheck")).basic_auth(&sid, Some(&tok))
        .form(&[("To", to.as_str()), ("Code", code.trim())]).send().await?.json().await?;
    if v["status"].as_str() != Some("approved") { bail!("that code didn't work — check it or ask for a new one"); }
    // phone users are keyed by a pseudo-email so the same allow rules apply
    let email = format!("{to}@phone");
    let mut store = load_store(dir);
    if !allowed(&s, &store, &email) { bail!("this number isn't allowed on this Creator Pulse — the owner can add {email} to AUTH_ALLOWED_EMAILS"); }
    upsert_user(&mut store, &email, &to, "phone");
    new_session(dir, &mut store, &email, "phone")
}

/// One entry point for the UI (desktop command and local server share it).
pub async fn action(dir: &Path, name: &str, a: &Value) -> Result<Value> {
    let st = |k: &str| a[k].as_str().unwrap_or("").to_string();
    match name {
        "status" => Ok(status(dir, a["token"].as_str())),
        "signup" => signup(dir, &st("name"), &st("email"), &st("password")),
        "login" => login(dir, &st("email"), &st("password")),
        "logout" => logout(dir, &st("token")),
        "oauth" => oauth(dir, &st("provider")).await,
        "phone_start" => phone_start(dir, &st("number"), &st("channel")).await,
        "phone_verify" => phone_verify(dir, &st("number"), &st("code")).await,
        "mfa_verify" => mfa_verify(dir, &st("ticket"), &st("code")),
        "mfa_setup" => mfa_setup(dir, &st("token"), &st("code")),
        "mfa_enable" => mfa_enable(dir, &st("token"), &st("code")),
        "mfa_backup" => mfa_backup(dir, &st("token"), &st("code")),
        "mfa_disable" => mfa_disable(dir, &st("token"), &st("code")),
        "passkey_challenge" => passkey_challenge(dir, a["token"].as_str()),
        "passkey_register" => passkey_register(dir, &st("token"), a),
        "passkey_login" => passkey_login(dir, a),
        _ => bail!("unknown action"),
    }
}

// ---------- passkeys (WebAuthn, ES256) ----------
// The page sends the browser's getPublicKey() (SPKI DER) and getAuthenticatorData(), so no CBOR is needed.

use base64::{engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD}, Engine};
use sha2::{Digest, Sha256};

fn b64u(s: &str) -> Result<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(s.trim_end_matches('=')).or_else(|_| STANDARD.decode(s)).map_err(|_| anyhow!("bad passkey data"))
}

/// A one-time challenge, kept for 5 minutes. For registration it is tied to the signed-in session.
fn passkey_challenge(dir: &Path, token: Option<&str>) -> Result<Value> {
    let mut store = load_store(dir);
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| anyhow!("no randomness: {e}"))?;
    let ch = URL_SAFE_NO_PAD.encode(b);
    let now = Utc::now();
    if !store["challenges"].is_array() { store["challenges"] = json!([]); }
    let list = store["challenges"].as_array_mut().unwrap();
    list.retain(|c| c["expires"].as_str().is_some_and(|e| e > now.to_rfc3339().as_str()));
    list.push(json!({"challenge": ch, "token": token, "expires": (now + Duration::minutes(5)).to_rfc3339()}));
    let user = token.and_then(|t| {
        let em = store["sessions"].as_array()?.iter().find(|x| x["token"].as_str() == Some(t))?["email"].clone();
        store["users"].as_array()?.iter().find(|u| u["email"] == em).cloned()
    });
    save_store(dir, &store)?;
    let exclude: Vec<Value> = user.as_ref().and_then(|u| u["passkeys"].as_array()).into_iter().flatten().map(|k| k["id"].clone()).collect();
    Ok(json!({"challenge": ch, "rp_name": "Creator Pulse",
        "user": user.map(|u| json!({"id": URL_SAFE_NO_PAD.encode(Sha256::digest(u["email"].as_str().unwrap_or("").as_bytes())), "name": u["email"], "display": u["name"]})),
        "exclude": exclude}))
}

fn take_challenge(store: &mut Value, ch: &str) -> Option<Value> {
    let now = Utc::now().to_rfc3339();
    let list = store["challenges"].as_array_mut()?;
    let i = list.iter().position(|c| c["challenge"].as_str() == Some(ch) && c["expires"].as_str().is_some_and(|e| e > now.as_str()))?;
    Some(list.remove(i))
}

/// Checks clientDataJSON (type, challenge, origin on localhost) and authenticatorData (rpId hash, user present).
fn check_client(store: &mut Value, client_b64: &str, auth: &[u8], kind: &str) -> Result<(Vec<u8>, Value)> {
    let client = b64u(client_b64)?;
    let cd: Value = serde_json::from_slice(&client).map_err(|_| anyhow!("bad passkey response"))?;
    if cd["type"].as_str() != Some(kind) { bail!("wrong passkey response type"); }
    let ch = cd["challenge"].as_str().unwrap_or("");
    let pending = take_challenge(store, ch).ok_or_else(|| anyhow!("passkey request expired, try again"))?;
    let origin = cd["origin"].as_str().unwrap_or("");
    let host = origin.strip_prefix("http://").or_else(|| origin.strip_prefix("https://")).unwrap_or("").split(':').next().unwrap_or("");
    if host != "localhost" { bail!("passkeys work at http://localhost, not {origin}"); }
    if auth.len() < 37 || auth[..32] != Sha256::digest(host.as_bytes())[..] { bail!("passkey is for a different site"); }
    if auth[32] & 0x01 == 0 { bail!("passkey needs you to confirm on the device"); }
    Ok((client, pending))
}

fn signed(auth: &[u8], client: &[u8]) -> Vec<u8> { let mut m = auth.to_vec(); m.extend_from_slice(&Sha256::digest(client)); m }

fn passkey_register(dir: &Path, token: &str, a: &Value) -> Result<Value> {
    let mut store = load_store(dir);
    let auth = b64u(a["authenticator_data"].as_str().unwrap_or(""))?;
    let (_, pending) = check_client(&mut store, a["client_data"].as_str().unwrap_or(""), &auth, "webauthn.create")?;
    if pending["token"].as_str() != Some(token) || token.is_empty() { bail!("sign in first, then add a passkey"); }
    let email = store["sessions"].as_array().and_then(|l| l.iter().find(|x| x["token"].as_str() == Some(token))).map(|x| x["email"].clone())
        .ok_or_else(|| anyhow!("sign in first, then add a passkey"))?;
    if a["algorithm"].as_i64() != Some(-7) { bail!("this passkey uses an algorithm Creator Pulse doesn't support yet"); }
    let der = b64u(a["public_key"].as_str().unwrap_or(""))?;
    use p256::pkcs8::DecodePublicKey;
    p256::ecdsa::VerifyingKey::from_public_key_der(&der).map_err(|_| anyhow!("unreadable passkey public key"))?;
    let id = a["id"].as_str().unwrap_or("").to_string();
    if id.is_empty() { bail!("passkey has no id"); }
    let label = a["label"].as_str().filter(|l| !l.is_empty()).unwrap_or("Passkey").chars().take(60).collect::<String>();
    let u = store["users"].as_array_mut().unwrap().iter_mut().find(|u| u["email"] == email).ok_or_else(|| anyhow!("account not found"))?;
    if !u["passkeys"].is_array() { u["passkeys"] = json!([]); }
    u["passkeys"].as_array_mut().unwrap().push(json!({"id": id, "public_key": URL_SAFE_NO_PAD.encode(&der), "label": label, "created": Utc::now().to_rfc3339()}));
    if let Some(ms) = u["methods"].as_array_mut() { if !ms.iter().any(|m| m == "passkey") { ms.push(json!("passkey")); } }
    save_store(dir, &store)?;
    Ok(json!({"ok": true, "label": label}))
}

fn passkey_login(dir: &Path, a: &Value) -> Result<Value> {
    let mut store = load_store(dir);
    let auth = b64u(a["authenticator_data"].as_str().unwrap_or(""))?;
    let (client, _) = check_client(&mut store, a["client_data"].as_str().unwrap_or(""), &auth, "webauthn.get")?;
    let id = a["id"].as_str().unwrap_or("");
    let (email, pk) = store["users"].as_array().into_iter().flatten()
        .find_map(|u| u["passkeys"].as_array()?.iter().find(|k| k["id"].as_str() == Some(id)).map(|k| (u["email"].as_str().unwrap_or("").to_string(), k["public_key"].as_str().unwrap_or("").to_string())))
        .ok_or_else(|| anyhow!("this passkey isn't registered here; sign in another way and add it in Settings → Account"))?;
    use p256::ecdsa::{signature::Verifier, Signature, VerifyingKey};
    use p256::pkcs8::DecodePublicKey;
    let key = VerifyingKey::from_public_key_der(&b64u(&pk)?).map_err(|_| anyhow!("stored passkey is damaged"))?;
    let sig = Signature::from_der(&b64u(a["signature"].as_str().unwrap_or(""))?).map_err(|_| anyhow!("bad passkey signature"))?;
    key.verify(&signed(&auth, &client), &sig).map_err(|_| anyhow!("passkey signature didn't match"))?;
    new_session(dir, &mut store, &email, "passkey")
}

// ---------- two-step verification (TOTP, RFC 6238) ----------
// Works with Google Authenticator, Microsoft Authenticator, 1Password, Authy, Apple Passwords and others.
// The secret lives in auth.json (chmod 600) next to the password hash; backup codes are kept only as hashes.

const B32: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
fn b32_encode(b: &[u8]) -> String {
    let (mut out, mut buf, mut bits) = (String::new(), 0u32, 0);
    for &x in b { buf = (buf << 8) | x as u32; bits += 8; while bits >= 5 { bits -= 5; out.push(B32[((buf >> bits) & 31) as usize] as char); } }
    if bits > 0 { out.push(B32[((buf << (5 - bits)) & 31) as usize] as char); }
    out
}
fn b32_decode(s: &str) -> Option<Vec<u8>> {
    let (mut out, mut buf, mut bits) = (vec![], 0u32, 0);
    for c in s.chars().filter(|c| c.is_ascii_alphanumeric()) {
        buf = (buf << 5) | B32.iter().position(|&x| x as char == c.to_ascii_uppercase())? as u32; bits += 5;
        if bits >= 8 { bits -= 8; out.push((buf >> bits) as u8); }
    }
    Some(out)
}
fn totp_at(secret: &[u8], step: u64) -> u32 {
    use hmac::{Hmac, Mac};
    let mut m = Hmac::<sha1::Sha1>::new_from_slice(secret).expect("any key length");
    m.update(&step.to_be_bytes());
    let h = m.finalize().into_bytes();
    let o = (h[19] & 15) as usize;
    (u32::from_be_bytes([h[o], h[o + 1], h[o + 2], h[o + 3]]) & 0x7fff_ffff) % 1_000_000
}
fn now_step() -> u64 { (Utc::now().timestamp() / 30) as u64 }
/// Matches a 6-digit code within ±30 s; returns the step it matched so it can't be used twice.
fn totp_check(secret_b32: &str, code: &str, last: Option<u64>) -> Option<u64> {
    let code: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if code.len() != 6 { return None; }
    let want: u32 = code.parse().ok()?;
    let secret = b32_decode(secret_b32)?;
    let n = now_step();
    [n - 1, n, n + 1].into_iter().find(|&st| totp_at(&secret, st) == want && last.is_none_or(|l| st > l))
}
fn hash_backup(c: &str) -> String { let c: String = c.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase(); Sha256::digest(c.as_bytes()).iter().map(|b| format!("{b:02x}")).collect() }
fn new_backup_codes() -> Result<(Vec<String>, Vec<String>)> {
    let mut plain = vec![];
    for _ in 0..10 { let h = random_hex(5)?; plain.push(format!("{}-{}", &h[..5], &h[5..10])); }
    let hashed = plain.iter().map(|c| hash_backup(c)).collect();
    Ok((plain, hashed))
}

fn session_email(store: &Value, token: &str) -> Result<String> {
    let now = Utc::now().to_rfc3339();
    store["sessions"].as_array().and_then(|l| l.iter().find(|x| x["token"].as_str() == Some(token) && !token.is_empty() && x["expires"].as_str().is_some_and(|e| e > now.as_str())))
        .and_then(|x| x["email"].as_str().map(str::to_string)).ok_or_else(|| anyhow!("sign in again first"))
}
fn user_mut<'a>(store: &'a mut Value, email: &str) -> Result<&'a mut Value> {
    store["users"].as_array_mut().and_then(|l| l.iter_mut().find(|u| u["email"].as_str() == Some(email))).ok_or_else(|| anyhow!("account not found"))
}
/// Checks an authenticator code or a backup code against the user's current 2FA; consumes what it used.
fn second_factor(u: &mut Value, code: &str) -> bool {
    let secret = u["totp"]["secret"].as_str().unwrap_or("").to_string();
    if let Some(st) = totp_check(&secret, code, u["totp"]["last_step"].as_u64()) { u["totp"]["last_step"] = json!(st); return true; }
    let h = hash_backup(code);
    if let Some(b) = u["totp"]["backup"].as_array_mut() { if let Some(i) = b.iter().position(|x| x.as_str() == Some(h.as_str())) { b.remove(i); return true; } }
    false
}

fn mfa_verify(dir: &Path, ticket: &str, code: &str) -> Result<Value> {
    let mut store = load_store(dir);
    let now = Utc::now().to_rfc3339();
    let t = store["mfa_tickets"].as_array().and_then(|l| l.iter().find(|t| t["ticket"].as_str() == Some(ticket) && t["expires"].as_str().is_some_and(|e| e > now.as_str()))).cloned()
        .ok_or_else(|| anyhow!("that took too long; sign in again"))?;
    let (email, method) = (t["email"].as_str().unwrap_or("").to_string(), t["method"].as_str().unwrap_or("").to_string());
    let ok = second_factor(user_mut(&mut store, &email)?, code);
    let l = store["mfa_tickets"].as_array_mut().unwrap();
    if !ok {
        let tries = t["tries"].as_u64().unwrap_or(0) + 1;
        if tries >= 5 { l.retain(|x| x["ticket"].as_str() != Some(ticket)); } else if let Some(x) = l.iter_mut().find(|x| x["ticket"].as_str() == Some(ticket)) { x["tries"] = json!(tries); }
        save_store(dir, &store)?;
        std::thread::sleep(std::time::Duration::from_millis(600));
        bail!(if tries >= 5 { "too many wrong codes; sign in again" } else { "that code didn't work; check the time on your phone and try the newest code" });
    }
    l.retain(|x| x["ticket"].as_str() != Some(ticket));
    open_session(dir, &mut store, &email, &method)
}

/// Starts setup (or replacing the authenticator app). Replacing needs a current code or backup code.
fn mfa_setup(dir: &Path, token: &str, code: &str) -> Result<Value> {
    let mut store = load_store(dir);
    let email = session_email(&store, token)?;
    let u = user_mut(&mut store, &email)?;
    if u["totp"]["secret"].is_string() && !second_factor(u, code) { bail!("enter a code from your current authenticator app (or a backup code) to replace it"); }
    let mut raw = [0u8; 20];
    getrandom::fill(&mut raw).map_err(|e| anyhow!("no randomness: {e}"))?;
    let secret = b32_encode(&raw);
    u["totp_pending"] = json!({"secret": secret, "expires": (Utc::now() + Duration::minutes(15)).to_rfc3339()});
    save_store(dir, &store)?;
    let uri = format!("otpauth://totp/Creator%20Pulse:{}?secret={secret}&issuer=Creator%20Pulse&algorithm=SHA1&digits=6&period=30", pct_encode(&email));
    let qr = qrcode::QrCode::new(uri.as_bytes()).map_err(|e| anyhow!("{e}"))?
        .render::<qrcode::render::svg::Color>().min_dimensions(200, 200).quiet_zone(true).build();
    let grouped = secret.as_bytes().chunks(4).map(|c| std::str::from_utf8(c).unwrap_or("")).collect::<Vec<_>>().join(" ");
    Ok(json!({"secret": grouped, "uri": uri, "qr_svg": qr}))
}

/// Confirms the new authenticator with its first code, switches 2FA on and returns fresh backup codes.
fn mfa_enable(dir: &Path, token: &str, code: &str) -> Result<Value> {
    let mut store = load_store(dir);
    let email = session_email(&store, token)?;
    let u = user_mut(&mut store, &email)?;
    let p = u["totp_pending"].clone();
    let secret = p["secret"].as_str().filter(|_| p["expires"].as_str().is_some_and(|e| e > Utc::now().to_rfc3339().as_str()))
        .ok_or_else(|| anyhow!("setup expired; start again"))?.to_string();
    let st = totp_check(&secret, code, None).ok_or_else(|| anyhow!("that code didn't match; type the 6 digits your app shows now"))?;
    let (plain, hashed) = new_backup_codes()?;
    u["totp"] = json!({"secret": secret, "created": Utc::now().to_rfc3339(), "last_step": st, "backup": hashed});
    u.as_object_mut().unwrap().remove("totp_pending");
    save_store(dir, &store)?;
    Ok(json!({"ok": true, "backup_codes": plain}))
}

fn mfa_backup(dir: &Path, token: &str, code: &str) -> Result<Value> {
    let mut store = load_store(dir);
    let email = session_email(&store, token)?;
    let u = user_mut(&mut store, &email)?;
    if !u["totp"]["secret"].is_string() { bail!("two-step verification is off"); }
    if !second_factor(u, code) { bail!("enter a code from your authenticator app first"); }
    let (plain, hashed) = new_backup_codes()?;
    u["totp"]["backup"] = json!(hashed);
    save_store(dir, &store)?;
    Ok(json!({"ok": true, "backup_codes": plain}))
}

fn mfa_disable(dir: &Path, token: &str, code: &str) -> Result<Value> {
    let mut store = load_store(dir);
    let email = session_email(&store, token)?;
    let u = user_mut(&mut store, &email)?;
    if !u["totp"]["secret"].is_string() { return Ok(json!({"ok": true})); }
    if !second_factor(u, code) { bail!("enter a code from your authenticator app (or a backup code) to turn it off"); }
    let o = u.as_object_mut().unwrap(); o.remove("totp"); o.remove("totp_pending");
    save_store(dir, &store)?;
    Ok(json!({"ok": true}))
}

#[cfg(test)]
mod tests {
    #[test]
    fn signup_login_logout() {
        let d = std::env::temp_dir().join(format!("cp-auth-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(".env"), "").unwrap();
        let r = super::signup(&d, "Bhaskar", "Me@Example.com", "correct horse").unwrap();
        let tok = r["token"].as_str().unwrap().to_string();
        assert!(super::status(&d, Some(&tok))["signed_in"].as_bool().unwrap());
        assert!(super::login(&d, "me@example.com", "wrong pass").is_err());
        assert!(super::login(&d, "me@example.com", "correct horse").is_ok());
        assert!(super::signup(&d, "X", "other@example.com", "another one").is_err(), "second person needs to be allowed");
        let raw = std::fs::read_to_string(d.join("auth.json")).unwrap();
        assert!(!raw.contains("correct horse"));
        super::logout(&d, &tok).unwrap();
        assert!(!super::status(&d, Some(&tok))["signed_in"].as_bool().unwrap());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn passkey_round_trip() {
        use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
        use p256::ecdsa::{signature::Signer, Signature, SigningKey};
        use p256::pkcs8::EncodePublicKey;
        use sha2::{Digest, Sha256};
        let d = std::env::temp_dir().join(format!("cp-pk-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(".env"), "").unwrap();
        let tok = super::signup(&d, "B", "me@example.com", "correct horse").unwrap()["token"].as_str().unwrap().to_string();
        let sk = SigningKey::from_slice(&[7u8; 32]).unwrap();
        let der = sk.verifying_key().to_public_key_der().unwrap();
        let mut auth = Sha256::digest(b"localhost").to_vec(); auth.extend_from_slice(&[0x05, 0, 0, 0, 1]);
        let cd = |ch: &str, t: &str| URL_SAFE_NO_PAD.encode(format!(r#"{{"type":"{t}","challenge":"{ch}","origin":"http://localhost:8125"}}"#));
        let ch = super::passkey_challenge(&d, Some(&tok)).unwrap()["challenge"].as_str().unwrap().to_string();
        let reg = serde_json::json!({"id": "cred1", "public_key": URL_SAFE_NO_PAD.encode(der.as_bytes()), "algorithm": -7,
            "authenticator_data": URL_SAFE_NO_PAD.encode(&auth), "client_data": cd(&ch, "webauthn.create")});
        super::passkey_register(&d, &tok, &reg).unwrap();
        let ch = super::passkey_challenge(&d, None).unwrap()["challenge"].as_str().unwrap().to_string();
        let client = URL_SAFE_NO_PAD.decode(cd(&ch, "webauthn.get")).unwrap();
        let sig: Signature = sk.sign(&super::signed(&auth, &client));
        let login = serde_json::json!({"id": "cred1", "authenticator_data": URL_SAFE_NO_PAD.encode(&auth), "client_data": URL_SAFE_NO_PAD.encode(&client),
            "signature": URL_SAFE_NO_PAD.encode(sig.to_der().as_bytes())});
        assert!(super::passkey_login(&d, &login).unwrap()["ok"].as_bool().unwrap());
        assert!(super::passkey_login(&d, &login).is_err(), "a challenge works once");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn totp_rfc6238_vector() {
        // RFC 6238 SHA-1 test key "12345678901234567890", T = 59 s → 94287082 (last 6 digits 287082).
        assert_eq!(super::totp_at(b"12345678901234567890", 59 / 30), 287082);
        assert_eq!(super::b32_decode(&super::b32_encode(b"hello world!")).unwrap(), b"hello world!");
    }

    #[test]
    fn two_step_round_trip() {
        let d = std::env::temp_dir().join(format!("cp-mfa-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join(".env"), "").unwrap();
        let tok = super::signup(&d, "B", "me@example.com", "correct horse").unwrap()["token"].as_str().unwrap().to_string();
        let set = super::mfa_setup(&d, &tok, "").unwrap();
        let secret: String = set["secret"].as_str().unwrap().replace(' ', "");
        let now = |s: &str| format!("{:06}", super::totp_at(&super::b32_decode(s).unwrap(), super::now_step()));
        let codes = super::mfa_enable(&d, &tok, &now(&secret)).unwrap()["backup_codes"].as_array().unwrap().clone();
        assert_eq!(codes.len(), 10);
        let r = super::login(&d, "me@example.com", "correct horse").unwrap();
        assert_eq!(r["need_2fa"], true);
        assert!(super::mfa_verify(&d, r["ticket"].as_str().unwrap(), "000000").is_err());
        let ok = super::mfa_verify(&d, r["ticket"].as_str().unwrap(), codes[0].as_str().unwrap()).unwrap();
        assert!(ok["token"].is_string());
        let r2 = super::login(&d, "me@example.com", "correct horse").unwrap();
        assert!(super::mfa_verify(&d, r2["ticket"].as_str().unwrap(), codes[0].as_str().unwrap()).is_err(), "backup code is single-use");
        super::mfa_disable(&d, &tok, codes[1].as_str().unwrap()).unwrap();
        assert!(super::login(&d, "me@example.com", "correct horse").unwrap()["token"].is_string());
        std::fs::remove_dir_all(&d).ok();
    }
}
