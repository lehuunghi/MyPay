use crate::error::{AppError, Result};
use crate::http;
use crate::jobs::{JobKind, NewJob};
use crate::payment_config::PaymentConfig;
use crate::settings::same_secret;
use crate::types::{GateType, Payment};
use chrono::Utc;
use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::time::Instant;

/// `conditions` of a webhook or bot in config.yml.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "Patterns")]
pub struct Conditions {
    pub content_regex: String,
    pub account_regex: String,
    #[serde(skip)]
    compiled: [Arc<Regex>; 2],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Patterns {
    content_regex: String,
    account_regex: String,
}

impl TryFrom<Patterns> for Conditions {
    type Error = AppError;
    fn try_from(patterns: Patterns) -> Result<Self> {
        if patterns.content_regex.is_empty() || patterns.account_regex.is_empty() {
            return Err(AppError::bad_request("The regex must not be empty"));
        }
        Self::new(patterns.content_regex, patterns.account_regex)
    }
}

// JavaScript also treats CR, line separator and paragraph separator as line breaks.
fn multiline(pattern: &str) -> String {
    let mut out = String::from("(?im)");
    let mut chars = pattern.chars();
    let mut class = false;
    while let Some(ch) = chars.next() {
        match ch {
            // These only know ASCII in JavaScript, so "đ" is not a letter to them.
            '\\' => match chars.next() {
                Some('d') => out.push_str(if class { "0-9" } else { "[0-9]" }),
                Some('w') => out.push_str(if class { "A-Za-z0-9_" } else { "[A-Za-z0-9_]" }),
                Some('D') if !class => out.push_str("[^0-9]"),
                Some('W') if !class => out.push_str("[^A-Za-z0-9_]"),
                Some('b') if !class => {
                    out.push_str("(?:(?<![A-Za-z0-9_])(?=[A-Za-z0-9_])|(?<=[A-Za-z0-9_])(?![A-Za-z0-9_]))")
                }
                next => {
                    out.push(ch);
                    out.extend(next);
                }
            },
            '[' | ']' => {
                class = ch == '[';
                out.push(ch);
            }
            '.' if !class => out.push_str("[^\r\n\u{2028}\u{2029}]"),
            '^' if !class => out.push_str("(?:^|(?<=[\r\u{2028}\u{2029}]))"),
            '$' if !class => out.push_str("(?:$|(?=[\r\u{2028}\u{2029}]))"),
            _ => out.push(ch),
        }
    }
    out
}

impl Conditions {
    pub(crate) fn new(content_regex: String, account_regex: String) -> Result<Self> {
        let compile = |pattern: &str| match Regex::new(&multiline(pattern)) {
            Ok(regex) => Ok(Arc::new(regex)),
            Err(_) => Err(AppError::bad_request(format!("Invalid regex: {pattern}"))),
        };
        Ok(Self {
            compiled: [compile(&content_regex)?, compile(&account_regex)?],
            content_regex,
            account_regex,
        })
    }

    /// From the dashboard: blank matches everything, a missing one stays as it was in `old`, and a
    /// broken regex is refused.
    pub fn from_input(content: Option<String>, account: Option<String>, old: Option<&Self>) -> Result<Self> {
        let pattern = |text: Option<String>, old: Option<&String>| {
            let text = text.as_ref().or(old).map(|text| text.trim());
            text.filter(|s| !s.is_empty()).unwrap_or(".*").to_owned()
        };
        Self::new(
            pattern(content, old.map(|old| &old.content_regex)),
            pattern(account, old.map(|old| &old.account_regex)),
        )
    }

    /// Same as JavaScript `new RegExp(pattern, 'gmi')` on content and account.
    pub fn matches(&self, payment: &Payment) -> bool {
        self.finds(0, &payment.content) && self.matches_account(&payment.account_receiver)
    }

    pub fn matches_account(&self, account: &str) -> bool {
        self.finds(1, account)
    }

    fn finds(&self, pattern: usize, value: &str) -> bool {
        self.compiled[pattern].is_match(value).unwrap_or_else(|_| {
            tracing::error!("A regex of a webhook or bot is too slow for a payment, which it does not get");
            false
        })
    }
}

/// Anyone can try tokens at `POST /api/public/check`, so a new one must be too long to guess.
const MIN_TOKEN: usize = 16;

/// Whether a token given for `old` may go to `new`: the same server and port, from now on perhaps
/// through https.
fn same_server(old: &str, new: &str) -> bool {
    let (Ok(old), Ok(new)) = (url::Url::parse(old), url::Url::parse(new)) else {
        return false;
    };
    // The usual port of either scheme is None.
    let safer = old.scheme() == "http" && new.scheme() == "https" && old.port() == new.port();
    new.has_host() && old.host() == new.host() && (safer || old.origin() == new.origin())
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Webhook {
    pub name: String,
    pub url: String,
    pub token: String,
    /// None matches every payment.
    pub conditions: Option<Conditions>,
}

/// What the dashboard may see: never the token.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookInfo {
    pub name: String,
    pub url: String,
    pub token_configured: bool,
    pub signed: bool,
    pub content_regex: String,
    pub account_regex: String,
}

#[derive(Clone, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WebhookInput {
    pub name: Option<String>,
    pub url: Option<String>,
    pub token: Option<String>,
    pub content_regex: Option<String>,
    pub account_regex: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WebhookTest {
    pub ok: bool,
    /// null when there was no HTTP answer.
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub ms: u64,
}

impl Webhook {
    fn info(&self, signed: bool) -> WebhookInfo {
        WebhookInfo {
            name: self.name.clone(),
            url: self.url.clone(),
            token_configured: !self.token.is_empty(),
            signed,
            content_regex: self.conditions.as_ref().map_or(".*", |c| &c.content_regex).into(),
            account_regex: self.conditions.as_ref().map_or(".*", |c| &c.account_regex).into(),
        }
    }
}

pub struct Webhooks {
    pub(crate) sites: Option<Arc<crate::sites::Sites>>,
    config: PaymentConfig,
    items: RwLock<Vec<Webhook>>,
    editing: tokio::sync::Mutex<()>,
    client: http::Client,
    pub(crate) signing_keys: std::collections::HashMap<String, String>,
}

impl Webhooks {
    pub fn load(config: PaymentConfig) -> Result<Self> {
        Ok(Self {
            sites: None,
            items: RwLock::new(Self::read(&config)?),
            signing_keys: Default::default(),
            config,
            editing: tokio::sync::Mutex::new(()),
            // Following a redirect would hand the token and the payment to another server.
            client: http::builder(None)?
                .redirect(wreq::redirect::Policy::none())
                .build()
                .map_err(anyhow::Error::from)?,
        })
    }

    fn read(config: &PaymentConfig) -> Result<Vec<Webhook>> {
        let mut items = Vec::new();
        for entry in config.section("webhooks")? {
            let name = entry
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("?")
                .to_owned();
            let invalid = || {
                AppError::internal(format!(
                    "config.yml is invalid: webhooks.{name} needs name, url, token and conditions with valid regexes"
                ))
            };
            if entry.get("conditions").is_some_and(|c| !c.is_mapping()) {
                return Err(invalid());
            }
            let hook: Webhook = serde_norway::from_value(entry).map_err(|_| invalid())?;
            if hook.name.is_empty() || hook.url.is_empty() || hook.token.is_empty() {
                return Err(invalid());
            }
            if hook.token.chars().count() < MIN_TOKEN {
                tracing::warn!(
                    "The token of webhook {name} is short enough to be guessed, enter a longer one"
                );
            }
            if hook.name.starts_with("site:") {
                return Err(AppError::internal("Reserved webhook name"));
            }
            items.push(hook);
        }
        Ok(items)
    }

    pub fn list(&self) -> Vec<WebhookInfo> {
        self.items
            .read()
            .unwrap()
            .iter()
            .map(|h| h.info(self.signing_keys.contains_key(&h.name)))
            .collect()
    }

    fn get(&self, name: &str) -> Result<Webhook> {
        self.items
            .read()
            .unwrap()
            .iter()
            .find(|h| h.name == name)
            .cloned()
            .ok_or_else(|| AppError::not_found("Webhook not found"))
    }

    /// The webhook owning this token.
    pub fn find_by_token(&self, token: &str) -> Option<Webhook> {
        self.items
            .read()
            .unwrap()
            .iter()
            .find(|hook| same_secret(&hook.token, token))
            .cloned()
    }

    /// Creates a webhook, or edits `editing`, where a missing field keeps its value. A blank token
    /// does too, unless the address moves to another server, which must not learn it.
    pub async fn save(&self, input: WebhookInput, editing: Option<&str>) -> Result<WebhookInfo> {
        let _guard = self.editing.lock().await;
        let editing = editing.filter(|s| !s.is_empty());
        let name = editing.or(input.name.as_deref()).unwrap_or_default().trim();
        if !(3..=50).contains(&name.len())
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(AppError::bad_request(
                "Webhook name must be 3-50 letters, digits, hyphens or underscores",
            ));
        }
        let existing = self.get(name).ok();
        if editing.is_some() && existing.is_none() {
            return Err(AppError::not_found("Webhook not found"));
        }
        if editing.is_none() && (existing.is_some() || self.config.has("webhooks", name)?) {
            return Err(AppError::bad_request("Webhook name already exists"));
        }
        let old_url = existing.as_ref().map(|hook| hook.url.as_str());
        let url = input.url.as_deref().or(old_url).unwrap_or_default().trim();
        if !url.split_once("://").is_some_and(|(scheme, rest)| {
            (scheme.eq_ignore_ascii_case("https") || scheme.eq_ignore_ascii_case("http"))
                && !rest.is_empty()
                // Programs do not agree on where "\" ends the name of the server.
                && !rest.contains(|c: char| c.is_whitespace() || c == '\\')
        }) {
            return Err(AppError::bad_request(
                "The URL must start with http:// or https://",
            ));
        }
        let old = existing.as_ref().and_then(|hook| hook.conditions.as_ref());
        let conditions = Conditions::from_input(input.content_regex, input.account_regex, old)?;
        let token = input.token.as_deref().unwrap_or_default().trim();
        let token = match &existing {
            _ if token.chars().count() >= MIN_TOKEN => token.to_owned(),
            _ if !token.is_empty() => {
                return Err(AppError::bad_request("The token needs at least 16 characters"))
            }
            None => return Err(AppError::bad_request("A token is required")),
            Some(hook) if !same_server(&hook.url, url) => {
                return Err(AppError::bad_request(
                    "The webhook moves to another server: enter a new token, so that the old one is not sent there",
                ))
            }
            Some(hook) => hook.token.clone(),
        };
        if self.signing_keys.values().any(|key| same_secret(key, &token)) {
            return Err(AppError::bad_request("Use a separate webhook signing key"));
        }
        let hook = Webhook {
            name: name.into(),
            url: url.into(),
            token,
            conditions: Some(conditions),
        };
        let Ok(serde_norway::Value::Mapping(entry)) = serde_norway::to_value(&hook) else {
            return Err(AppError::internal("Could not store the webhook"));
        };
        self.config.set("webhooks", name, Some(entry)).await?;
        *self.items.write().unwrap() = Self::read(&self.config)?;
        Ok(self.get(name)?.info(self.signing_keys.contains_key(name)))
    }

    pub async fn remove(&self, name: &str) -> Result<()> {
        let _guard = self.editing.lock().await;
        self.get(name)?;
        self.config.set("webhooks", name, None).await?;
        *self.items.write().unwrap() = Self::read(&self.config)?;
        Ok(())
    }

    /// Sends one sample payment right away, without the queue.
    pub async fn test(&self, name: &str) -> Result<WebhookTest> {
        let now = Utc::now();
        let payment = Payment {
            transaction_id: format!("TEST-{}", now.timestamp_millis()),
            content: "MYPAY TEST WEBHOOK".into(),
            amount: 10000,
            date: now,
            gate: GateType::Vcbbank,
            account_receiver: "0000000000".into(),
        };
        self.post(name, &payment, 10).await
    }

    pub fn jobs_for(&self, payment: &Payment) -> Vec<NewJob> {
        self.items
            .read()
            .unwrap()
            .iter()
            .filter(|h| h.conditions.as_ref().is_none_or(|c| c.matches(payment)))
            .map(|h| NewJob {
                kind: JobKind::Webhook,
                target: h.name.clone(),
                payment: payment.clone(),
            })
            .collect()
    }

    /// One delivery attempt; anything but a 2xx answer is an error.
    pub async fn deliver(&self, name: &str, payment: &Payment) -> Result<()> {
        match self.post(name, payment, 60).await?.error {
            Some(error) => Err(AppError::internal(error)),
            None => Ok(()),
        }
    }

    async fn post(&self, name: &str, payment: &Payment, seconds: u64) -> Result<WebhookTest> {
        let (url, token, signing_key) = if let Some(id) = name.strip_prefix("site:") {
            let s = self
                .sites
                .as_ref()
                .ok_or_else(|| AppError::not_found("Site not found"))?
                .get(id)?;
            if !s.enabled || s.webhook.is_empty() {
                return Err(AppError::conflict("Site webhook disabled"));
            }
            (s.webhook, s.token, Some(s.signing_key))
        } else {
            let hook = self.get(name)?;
            (hook.url, hook.token, self.signing_keys.get(name).cloned())
        };
        let start = Instant::now();
        let body = serde_json::to_vec(&serde_json::json!({ "token": token, "payment": payment }))
            .map_err(anyhow::Error::from)?;
        let mut request = self
            .client
            .post(url)
            .header(http::header::CONTENT_TYPE, "application/json");
        if let Some(key) = signing_key {
            use hmac::{Hmac, KeyInit, Mac};
            let timestamp = Utc::now().timestamp().to_string();
            let mut mac = Hmac::<sha2::Sha256>::new_from_slice(key.as_bytes()).expect("HMAC accepts any key");
            mac.update(timestamp.as_bytes());
            mac.update(b".");
            mac.update(&body);
            let signature = hex::encode(mac.finalize().into_bytes());
            request = request
                .header("x-mypay-timestamp", timestamp)
                .header("x-mypay-signature", format!("v1={signature}"));
        }
        let response = request
            .header(http::header::ACCEPT, "application/json, text/plain, */*")
            .header(http::header::USER_AGENT, "axios/1.23.0")
            .timeout(Duration::from_secs(seconds))
            .body(body)
            .send()
            .await;
        let (status, error) = match response {
            Ok(response) => {
                let code = response.status();
                let error = if code.is_success() {
                    None
                } else if code.is_redirection() {
                    Some("The webhook address redirects to another address. Enter the final address".into())
                } else {
                    Some(format!("Request failed with status code {}", code.as_u16()))
                };
                (Some(code.as_u16()), error)
            }
            Err(error) if error.is_timeout() => {
                (None, Some(format!("timeout of {}ms exceeded", seconds * 1000)))
            }
            Err(_) => (None, Some("Could not reach the webhook".into())),
        };
        Ok(WebhookTest {
            ok: error.is_none(),
            status,
            error,
            ms: start.elapsed().as_millis() as u64,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::post, Router};
    use serde_json::{json, Value};

    const TOKEN: &str = "a-token-of-a-shop";

    fn setup() -> (tempfile::TempDir, Webhooks) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(&path,"webhooks:\n  shop: {url: 'https://shop.example/hook', token: old-token, conditions: {content_regex: '.*', account_regex: '.*'}}").unwrap();
        (dir, Webhooks::load(PaymentConfig::new(path)).unwrap())
    }

    fn input(name: &str, url: &str, token: &str) -> WebhookInput {
        WebhookInput {
            name: Some(name.into()),
            url: Some(url.into()),
            token: Some(token.into()),
            ..WebhookInput::default()
        }
    }

    #[tokio::test]
    async fn editing_keeps_token_private_and_persists_removals() {
        let (_dir, hooks) = setup();
        let url = "https://shop.example/new";
        let info = hooks.save(input("shop", url, " "), Some("shop")).await.unwrap();
        assert_eq!(info.url, url);
        assert!(info.token_configured);
        assert!(!serde_json::to_string(&hooks.list())
            .unwrap()
            .contains("old-token"));
        for token in ["old-toke", "", "old-token "] {
            assert!(hooks.find_by_token(token).is_none());
        }
        let reloaded = Webhooks::load(hooks.config.clone()).unwrap();
        let hook = reloaded.find_by_token("old-token").unwrap();
        assert_eq!(hook.url, url);
        // Another server must not get the stored token.
        let moved = |token: &str| hooks.save(input("shop", "https://evil.example/new", token), Some("shop"));
        let error = moved("").await.unwrap_err();
        assert!(error.message.contains("enter a new token"), "{}", error.message);
        assert!(hooks.find_by_token("old-token").unwrap().url == url);
        assert_eq!(hook.name, "shop");
        let conditions = hook.conditions.unwrap();
        assert_eq!(conditions.content_regex, ".*");
        assert_eq!(conditions.account_regex, ".*");
        // A field that is not sent stays as it is, a blank one is emptied.
        let edit = |content: Option<&str>, account: Option<&str>| WebhookInput {
            content_regex: content.map(str::to_owned),
            account_regex: account.map(str::to_owned),
            ..WebhookInput::default()
        };
        for (content, account, stored) in [
            (Some("^DH"), Some("123"), ("^DH", "123")),
            (None, Some("456"), ("^DH", "456")),
            (Some(" "), None, (".*", "456")),
            (None, None, (".*", "456")),
        ] {
            let info = hooks.save(edit(content, account), Some("shop")).await.unwrap();
            assert_eq!((&info.content_regex[..], &info.account_regex[..]), stored);
            assert_eq!(info.url, url);
        }
        hooks.remove("shop").await.unwrap();
        assert!(hooks.list().is_empty());
        assert!(hooks.config.section("webhooks").unwrap().is_empty());
        assert!(hooks.remove("shop").await.unwrap_err().is_not_found());
        assert!(hooks.test("shop").await.unwrap_err().is_not_found());
        assert!(hooks
            .save(input("shop", url, "x"), Some("shop"))
            .await
            .unwrap_err()
            .is_not_found());
    }

    #[test]
    fn only_the_same_server_keeps_the_token() {
        for (old, new, same) in [
            ("https://a.test/x", "https://a.test/y", true),
            ("http://a.test/x", "https://a.test/x", true),
            ("http://a.test:4000/x", "https://a.test:4000/x", true),
            ("http://a.test:4000/x", "https://a.test/x", false),
            ("http://a.test/x", "https://a.test:8443/x", false),
            ("http://a.test:4000/x", "http://a.test:4000/y", true),
            ("https://a.test/x", "http://a.test/x", false),
            ("https://a.test/x", "https://a.test:8443/x", false),
            ("http://127.0.0.1:4000/x", "http://127.0.0.1:5000/x", false),
            ("https://a.test/x", "https://b.test/x", false),
            ("https://a.test/x", "not an address", false),
            ("not an address", "not an address", false),
        ] {
            assert_eq!(same_server(old, new), same, "{old} -> {new}");
        }
    }

    #[tokio::test]
    async fn rejects_invalid_inputs_without_changing_config() {
        let (_dir, hooks) = setup();
        let url = "https://x.example";
        for (input, reason) in [
            (input("ab", url, TOKEN), "Webhook name"),
            (input("new_hook", "ftp://x", TOKEN), "URL"),
            (
                input("new_hook", "https://shop.example\\@evil.example", TOKEN),
                "URL",
            ),
            (input("new_hook", url, ""), "token"),
            (input("new_hook", url, "fifteen-letters"), "at least 16"),
            (
                WebhookInput {
                    content_regex: Some("(".into()),
                    ..input("new_hook", url, TOKEN)
                },
                "Invalid regex",
            ),
            (input("shop", url, TOKEN), "already exists"),
        ] {
            let e = hooks.save(input, None).await.unwrap_err();
            assert_eq!(e.status, 400);
            assert!(e.message.contains(reason));
        }
        assert_eq!(hooks.list().len(), 1);
    }

    #[test]
    fn invalid_config_names_the_entry_without_quoting_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yml");
        for entry in [
            "token: private",
            "url: x, token: ''",
            "url: x, token: private, conditions: {account_regex: x}",
            "url: x, token: private, conditions: {content_regex: '(', account_regex: x}",
            "url: x, token: private, typo: y",
            "url: x, token: 42",
        ] {
            std::fs::write(&path, format!("webhooks:\n  broken: {{{entry}}}")).unwrap();
            let error = Webhooks::load(PaymentConfig::new(&path)).err().unwrap();
            assert!(error.message.contains("broken") && !error.message.contains("private"));
        }
    }

    #[test]
    fn multiline_case_insensitive_lookaround_and_invalid_patterns() {
        let p = Payment {
            transaction_id: "a".into(),
            content: "x\nPAY-ab\ny".into(),
            amount: 1,
            date: Utc::now(),
            gate: GateType::Mbbank,
            account_receiver: "ABC".into(),
        };
        for (pattern, expected) in [("^pay-(?=ab)AB$", true), ("x.pay", false), ("(?<=pay-)ab", true)] {
            let conditions = Conditions::new(pattern.into(), "^abc$".into()).unwrap();
            assert_eq!(conditions.matches(&p), expected);
            assert_eq!(conditions.matches(&p), expected);
        }
        assert!(Conditions::new("(".into(), ".*".into()).is_err());
        assert!(Conditions::new(".*".into(), "(".into()).is_err());
        assert!(!Conditions::new(".*".into(), "^b".into()).unwrap().matches(&p));
        for sep in ['\r', '\n', '\u{2028}', '\u{2029}'] {
            let p = Payment {
                content: format!("x{sep}a.b{sep}y"),
                ..p.clone()
            };
            let matches = |pattern: &str| Conditions::new(pattern.into(), ".*".into()).unwrap().matches(&p);
            assert!(matches(r"^a\.[b.]$") && !matches("x.a"));
        }
    }

    /// `conditions.json` holds what JavaScript's `new RegExp(pattern, 'gmi')` answered.
    #[test]
    fn matches_like_javascript() {
        let recorded: Value = serde_json::from_str(include_str!("../tests/golden/conditions.json")).unwrap();
        let mut wrong = vec![];
        for case in recorded["patterns"].as_array().unwrap() {
            let pattern = case["pattern"].as_str().unwrap();
            let Ok(conditions) = Conditions::new(pattern.into(), ".*".into()) else {
                // JavaScript refuses these as well.
                assert!(["(", "[z"].contains(&pattern), "{pattern}");
                continue;
            };
            for (content, hit) in recorded["contents"]
                .as_array()
                .unwrap()
                .iter()
                .zip(case["hits"].as_array().unwrap())
            {
                let payment = Payment {
                    transaction_id: "a".into(),
                    content: content.as_str().unwrap().into(),
                    amount: 1,
                    date: Utc::now(),
                    gate: GateType::Mbbank,
                    account_receiver: "1".into(),
                };
                if conditions.matches(&payment) != *hit {
                    wrong.push(format!("{pattern} on {content}: JavaScript says {hit}"));
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[tokio::test]
    async fn sample_posts_json_and_distinguishes_status_from_connection_failure() {
        let (_dir, mut hooks) = setup();
        hooks
            .signing_keys
            .insert("shop".into(), "sample-signing-key".into());
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let app = Router::new()
            .route(
                "/ok",
                post(
                    move |headers: axum::http::HeaderMap, body: axum::body::Bytes| async move {
                        use hmac::{Hmac, KeyInit, Mac};
                        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(b"sample-signing-key").unwrap();
                        mac.update(headers["x-mypay-timestamp"].as_bytes());
                        mac.update(b".");
                        mac.update(&body);
                        assert_eq!(
                            headers["x-mypay-signature"],
                            format!("v1={}", hex::encode(mac.finalize().into_bytes()))
                        );
                        tx.send(serde_json::from_slice::<Value>(&body).unwrap()).unwrap();
                        axum::http::StatusCode::CREATED
                    },
                ),
            )
            .route(
                "/bad",
                post(|| async { (axum::http::StatusCode::INTERNAL_SERVER_ERROR, "private") }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        for route in ["ok", "bad"] {
            hooks
                .save(
                    input("shop", &format!("{base}/{route}"), "private-of-a-shop"),
                    Some("shop"),
                )
                .await
                .unwrap();
            let test = hooks.test("shop").await.unwrap();
            if route == "ok" {
                assert_eq!((test.ok, test.status, test.error), (true, Some(201), None));
                let body = rx.recv().await.unwrap();
                assert_eq!(body["token"], "private-of-a-shop");
                assert_eq!(body["payment"]["gate"], "VCBBANK");
                assert_eq!(body["payment"]["amount"], 10000);
                assert_eq!(body["payment"]["content"], "MYPAY TEST WEBHOOK");
                assert!(body["payment"]["transaction_id"]
                    .as_str()
                    .unwrap()
                    .starts_with("TEST-"));
            } else {
                assert_eq!(
                    serde_json::to_value(&test).unwrap(),
                    json!({"ok":false,"status":500,"error":"Request failed with status code 500","ms":test.ms})
                );
            }
        }
        server.abort();
        let _ = server.await;
        let test = hooks.test("shop").await.unwrap();
        assert!(!test.ok && test.status.is_none());
        assert!(!test.error.unwrap().contains("private"));
    }

    #[tokio::test]
    async fn a_redirect_does_not_take_the_token_along() {
        let called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = called.clone();
        let router = Router::new()
            .route(
                "/hook",
                post(|| async { axum::response::Redirect::temporary("/elsewhere") }),
            )
            .route(
                "/elsewhere",
                post(move || async move { flag.store(true, std::sync::atomic::Ordering::SeqCst) }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/hook", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let (_dir, hooks) = setup();
        hooks.save(input("moved", &url, TOKEN), None).await.unwrap();
        let result = hooks.test("moved").await.unwrap();
        assert_eq!((result.ok, result.status), (false, Some(307)));
        assert!(result.error.unwrap().contains("Enter the final address"));
        assert!(!called.load(std::sync::atomic::Ordering::SeqCst));
    }
}
