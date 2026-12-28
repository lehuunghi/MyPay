//! Replays the requests and answers recorded from the Node.js version
//! (tests/golden): every bank must send the same and find the same payments.
use super::config::GateConfig;
use super::login::Owner;
use super::{Bank, GateContext};
use crate::captcha::CaptchaSolver;
use crate::settings::Settings;
use crate::types::vn_now;
use async_trait::async_trait;
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use chrono::{Duration, SecondsFormat, Utc};
use serde_json::Value;
use std::sync::{Arc, Mutex};

/// Decrypts a request body and encrypts an answer for the client that sent it.
#[derive(Clone)]
pub struct Codec {
    pub open: Arc<dyn Fn(&str) -> String + Send + Sync>,
    /// Gets the answer and the last decrypted request.
    pub seal: Option<Arc<dyn Fn(&str, &str) -> String + Send + Sync>>,
}

struct FixedCaptcha;
#[async_trait]
impl CaptchaSolver for FixedCaptcha {
    async fn solve(&self, _: &str) -> anyhow::Result<String> {
        Ok("12345".into())
    }
}

struct Replay {
    base: String,
    exchanges: Vec<Value>,
    codec: Option<Codec>,
    next: usize,
    /// OCB puts random values in its first URL and expects `state` back.
    state: String,
    problems: Vec<String>,
}

const DATE_FORMATS: [(&str, &str); 5] = [
    ("YYYY-MM-DD", "%Y-%m-%d"),
    ("DD/MM/YYYY", "%d/%m/%Y"),
    ("DD-MM-YYYY", "%d-%m-%Y"),
    ("YYYYMMDD", "%Y%m%d"),
    ("DDMMYYYY", "%d%m%Y"),
];
const DAYS: [(&str, i64); 5] = [
    ("today", 0),
    ("from", -14),
    ("tomorrow", 1),
    ("yesterday", -1),
    ("old", -30),
];

/// `<today DD/MM/YYYY>`, `<ms-3600000>` and `<s-3600>` become real times.
fn expand(text: &str, base_ms: i64) -> String {
    let mut text = text.to_string();
    for (day, offset) in DAYS {
        for (format, chrono_format) in DATE_FORMATS {
            let date = (vn_now() + Duration::days(offset))
                .format(chrono_format)
                .to_string();
            text = text.replace(&format!("<{day} {format}>"), &date);
        }
    }
    for (prefix, unit) in [("<ms-", 1), ("<s-", 1000)] {
        while let Some(start) = text.find(prefix) {
            let end = start + text[start..].find('>').unwrap();
            let ago: i64 = text[start + prefix.len()..end].parse().unwrap();
            text.replace_range(start..=end, &(base_ms / unit - ago).to_string());
        }
    }
    text
}

/// Compares, treating `<...>` in the expected text as "any run of [\w|+/=.-]".
fn same(expected: &str, actual: &str) -> bool {
    let mut pattern = String::from("^");
    let mut rest = expected;
    while let Some(start) = rest.find('<') {
        let Some(length) = rest[start..].find('>') else {
            break;
        };
        let name = &rest[start + 1..start + length];
        pattern += &fancy_regex::escape(&rest[..start]);
        let known = [
            "uuid",
            "ms",
            "random",
            "ms+random",
            "captcha",
            "signature",
            "key",
            "state",
            "nonce",
        ];
        if known.contains(&name)
            || [
                "code_challenge",
                "code_verifier",
                "10 digits",
                "10 hex",
                "HHmmssSSS",
                "d",
                "k",
            ]
            .contains(&name)
        {
            pattern += r"[\w|+/=.\-]+";
        } else {
            pattern += &fancy_regex::escape(&rest[start..=start + length]);
        }
        rest = &rest[start + length + 1..];
    }
    pattern += &fancy_regex::escape(rest);
    pattern += "$";
    fancy_regex::Regex::new(&pattern)
        .unwrap()
        .is_match(actual)
        .unwrap()
}

impl Replay {
    fn hosts_to_base(&self, text: &str) -> String {
        let encode = |url: &str| url.replace(':', "%3A").replace('/', "%2F");
        let mut text = text.to_string();
        for host in ["https://ocbomni.ocb.com.vn", "https://identity-omni.ocb.com.vn"] {
            text = text
                .replace(host, &self.base)
                .replace(&encode(host), &encode(&self.base));
        }
        text
    }

    fn answer(
        &mut self,
        method: &Method,
        uri: &Uri,
        headers: &HeaderMap,
        body: &str,
        base_ms: i64,
    ) -> Response {
        let step = self.next;
        self.next += 1;
        let Some(exchange) = self.exchanges.get(step).cloned() else {
            self.problems.push(format!("extra request {method} {uri}"));
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        };
        let expected = &exchange["request"];
        let mut check = |what: &str, expected: &str, actual: &str| {
            if !same(expected, actual) {
                self.problems.push(format!(
                    "request {step}, {what}:\n  node {expected}\n  rust {actual}"
                ));
            }
        };
        check("method", expected["method"].as_str().unwrap(), method.as_str());
        // Node normalizes the URL the same way, for example ' becomes %27.
        let url = url::Url::parse(&expand(expected["url"].as_str().unwrap(), base_ms)).unwrap();
        let path = url[url::Position::BeforePath..]
            .replace("%3C", "<")
            .replace("%3E", ">");
        let encode = |url: &str| url.replace(':', "%3A").replace('/', "%2F");
        let path = path.replace(&encode("https://ocbomni.ocb.com.vn"), &encode(&self.base));
        check("url", &path, &uri.to_string());

        let wanted = expected["headers"].as_object().unwrap();
        for (name, value) in wanted {
            if name == "connection" {
                continue;
            }
            let actual = headers
                .get(name)
                .map(|v| String::from_utf8_lossy(v.as_bytes()).into_owned());
            let value = expand(value.as_str().unwrap(), base_ms);
            // An empty Cookie header and none at all mean the same.
            if value.is_empty() && actual.is_none() {
                continue;
            }
            check(
                &format!("header {name}"),
                &value,
                actual.as_deref().unwrap_or("(missing)"),
            );
        }
        let ours = [
            "host",
            "content-length",
            "accept-encoding",
            "connection",
            "transfer-encoding",
        ];
        for name in headers.keys().map(|name| name.as_str()) {
            // sec-*: what Chrome adds by itself, and the old relay did for VCB.
            if !wanted.contains_key(name) && !ours.contains(&name) && !name.starts_with("sec-") {
                check(
                    &format!("header {name}"),
                    "(not sent)",
                    headers[name].to_str().unwrap_or("?"),
                );
            }
        }

        let mut plain = String::new();
        if let Some(text) = expected["plain"].as_str() {
            plain = (self.codec.as_ref().expect("this bank encrypts").open)(body);
            check("decrypted body", &expand(text, base_ms), &plain);
            if let Some(outer) = expected["outer"].as_object() {
                let actual: Value = serde_json::from_str(body).unwrap();
                let keys =
                    |object: &serde_json::Map<String, Value>| object.keys().cloned().collect::<Vec<_>>();
                check(
                    "outer body",
                    &format!("{:?}", keys(outer)),
                    &format!("{:?}", keys(actual.as_object().unwrap())),
                );
                if outer.contains_key("mid") {
                    check("outer mid", &outer["mid"].to_string(), &actual["mid"].to_string());
                }
            }
        } else {
            let text = expected["body"].as_str().unwrap_or_default();
            let text = text.replace(
                "https%3A%2F%2Focbomni.ocb.com.vn",
                &self.base.replace(':', "%3A").replace('/', "%2F"),
            );
            check("body", &expand(&text, base_ms), body);
        }

        let query = uri.query().unwrap_or_default();
        if let Some((_, state)) =
            url::form_urlencoded::parse(query.as_bytes()).find(|(key, _)| key == "state")
        {
            self.state = state.into_owned();
        }
        let response = &exchange["response"];
        let mut text = self.hosts_to_base(&expand(response["body"].as_str().unwrap(), base_ms));
        if let (false, Some(seal)) = (
            plain.is_empty(),
            self.codec.as_ref().and_then(|codec| codec.seal.clone()),
        ) {
            text = seal(&text, &plain);
        }
        let mut answer = (
            StatusCode::from_u16(response["status"].as_u64().unwrap() as u16).unwrap(),
            text,
        )
            .into_response();
        answer.headers_mut().remove("content-type");
        for (name, value) in response["headers"].as_object().unwrap() {
            let values = value.as_array().cloned().unwrap_or_else(|| vec![value.clone()]);
            for value in values {
                let mut value = value.as_str().unwrap().to_string();
                if name == "location" {
                    // The recording keeps the state of its own run.
                    value = self.hosts_to_base(&value);
                    if let Ok(mut url) = url::Url::parse(&value) {
                        let pairs: Vec<_> = url.query_pairs().into_owned().collect();
                        if pairs.iter().any(|(key, value)| key == "state" && value != "zzz") {
                            url.query_pairs_mut().clear().extend_pairs(
                                pairs
                                    .iter()
                                    .map(|(k, v)| (k, if k == "state" { &self.state } else { v })),
                            );
                        }
                        value = url.into();
                    }
                }
                answer.headers_mut().append(
                    name.parse::<axum::http::HeaderName>().unwrap(),
                    value.parse().unwrap(),
                );
            }
        }
        answer
    }
}

/// Runs every scenario of `tests/golden/{file}.json` against a new bank that
/// `create` points at the given base URL.
pub async fn replay(file: &str, codec: Option<Codec>, create: impl Fn(String, &GateConfig) -> Box<dyn Bank>) {
    let path = format!("{}/tests/golden/{file}.json", env!("CARGO_MANIFEST_DIR"));
    let scenarios: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut problems = Vec::new();
    // Shared like in Node, so a device saved by one login is used by the next.
    let dir = tempfile::tempdir().unwrap();
    for scenario in scenarios {
        let name = scenario["name"].as_str().unwrap();
        let found = run(&scenario, dir.path(), codec.clone(), &create).await;
        problems.extend(found.into_iter().map(|problem| format!("[{name}] {problem}")));
    }
    assert!(problems.is_empty(), "{file}:\n{}", problems.join("\n"));
}

async fn run(
    scenario: &Value,
    dir: &std::path::Path,
    codec: Option<Codec>,
    create: &impl Fn(String, &GateConfig) -> Box<dyn Bank>,
) -> Vec<String> {
    let base_ms = Utc::now().timestamp() * 1000;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let replay = Arc::new(Mutex::new(Replay {
        base: base.clone(),
        exchanges: scenario["exchanges"].as_array().unwrap().clone(),
        codec,
        next: 0,
        state: String::new(),
        problems: vec![],
    }));
    let state = replay.clone();
    let server = tokio::spawn(async move {
        let handler = move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| async move {
            let body = String::from_utf8_lossy(&body);
            state
                .lock()
                .unwrap()
                .answer(&method, &uri, &headers, &body, base_ms)
        };
        axum::serve(listener, axum::Router::new().fallback(handler)).await
    });

    let config = GateConfig::parse(serde_norway::to_value(&scenario["config"]).unwrap()).unwrap();
    let mut settings = Settings::for_embedding(dir.join("config.yml"));
    settings.browser_data_dir = dir.join("browser");
    let cx = GateContext {
        config: config.clone(),
        settings: Arc::new(settings),
        captcha: Arc::new(FixedCaptcha),
        proxy: None,
    };
    let mut bank = create(base, &config);
    let owner = Owner::default();
    let ops = scenario["ops"].as_array().unwrap();
    let mut outcome = Ok(None);
    for op in ops {
        if let Some(answers) = op.as_array() {
            let answering = async {
                for answer in answers {
                    let challenge = loop {
                        match owner.challenge() {
                            Some(challenge) => break challenge,
                            None => tokio::time::sleep(std::time::Duration::from_millis(5)).await,
                        }
                    };
                    assert!(owner.answer(&challenge.id, answer.as_str().unwrap()));
                    while owner.challenge().is_some_and(|now| now.id == challenge.id) {
                        tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                    }
                }
                std::future::pending::<()>().await;
            };
            let result = tokio::select! {
                result = bank.login(&cx, &owner) => result,
                () = answering => unreachable!(),
            };
            if let Err(error) = result {
                outcome = Err(error);
                break;
            }
        } else {
            outcome = bank.history(&cx).await.map(Some);
        }
    }
    server.abort();

    let mut replay = replay.lock().unwrap();
    let mut problems = std::mem::take(&mut replay.problems);
    if replay.next != replay.exchanges.len() {
        problems.push(format!(
            "{} requests instead of {}",
            replay.next,
            replay.exchanges.len()
        ));
    }
    let mut compare = |what: &str, node: String, rust: String| {
        if node != rust {
            problems.push(format!("{what}:\n  node {node}\n  rust {rust}"));
        }
    };
    if let Some(connected) = scenario["connected"].as_bool() {
        compare("connected", connected.to_string(), bank.has_session().to_string());
    }
    let node_error = scenario["error"].as_str().unwrap_or_default();
    match outcome {
        Err(error) => {
            compare("error", node_error.to_string(), error.to_string());
            if let Some(refused) = scenario["refused"].as_bool() {
                let rust = error.is::<super::LoginRefused>();
                compare("refused", refused.to_string(), rust.to_string());
            }
        }
        Ok(payments) => {
            compare("error", node_error.to_string(), String::new());
            let node = scenario["payments"].as_array().cloned().unwrap_or_default();
            let rust = payments.unwrap_or_default();
            compare("payment count", node.len().to_string(), rust.len().to_string());
            for (node, rust) in node.iter().zip(&rust) {
                let mut node = node.clone();
                let date = expand(node["date"].as_str().unwrap(), base_ms);
                node["date"] = match date.parse::<i64>() {
                    Ok(ms) => chrono::DateTime::from_timestamp_millis(ms)
                        .unwrap()
                        .to_rfc3339_opts(SecondsFormat::Millis, true)
                        .into(),
                    Err(_) => date.into(),
                };
                let rust = serde_json::to_value(rust).unwrap();
                for (key, value) in node.as_object().unwrap() {
                    compare(
                        &format!("payment {key}"),
                        value.to_string(),
                        rust[key].to_string(),
                    );
                }
            }
        }
    }
    problems
}
