//! `mypay embed`: the engine behind the npm package. One JSON object per line:
//! options come first on stdin, then calls; answers and events go to stdout.
//! It ends when stdin closes, so it never outlives the app that started it.
use crate::captcha::CaptchaSolver;
use crate::checkout::Checkout;
use crate::db::Db;
use crate::error::{AppError, Result};
use crate::gates::config::GateConfig;
use crate::gates::manager::{check_unique_names, Events, GateManager};
use crate::payments::Payments;
use crate::proxy::{Proxies, ProxyConfig};
use crate::settings::Settings;
use crate::types::{integer, Payment};
use async_trait::async_trait;
use chrono::TimeDelta;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::oneshot;

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Options {
    gateways: Vec<Map<String, Value>>,
    proxies: Vec<ProxyConfig>,
    auto_scan: bool,
    simulator: bool,
    has_captcha_solver: bool,
    /// What the last `save` event held.
    saved: Option<String>,
}

fn send(message: &Value) {
    let mut stdout = std::io::stdout().lock();
    // A closed pipe means the app is gone; stdin then ends this process.
    let _ = writeln!(stdout, "{message}").and_then(|()| stdout.flush());
}

#[derive(Default)]
struct CaptchaFromApp {
    available: bool,
    next_id: AtomicU64,
    waiting: Mutex<HashMap<u64, oneshot::Sender<std::result::Result<String, String>>>>,
}

#[async_trait]
impl CaptchaSolver for CaptchaFromApp {
    fn available(&self) -> bool {
        self.available
    }
    async fn solve(&self, base64_image: &str) -> anyhow::Result<String> {
        anyhow::ensure!(self.available, "This bank needs a solveCaptcha function");
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, sender);
        send(&json!({ "event": "captcha", "captcha": id, "image": base64_image }));
        let answer = tokio::time::timeout(Duration::from_secs(120), receiver).await;
        self.waiting.lock().unwrap().remove(&id);
        match answer {
            Ok(Ok(Ok(text))) => Ok(text),
            Ok(Ok(Err(message))) => anyhow::bail!("solveCaptcha failed: {message}"),
            _ => anyhow::bail!("solveCaptcha did not answer"),
        }
    }
}

struct Reporter {
    payments: Payments,
    /// How far back a bank may show transfers again.
    window: TimeDelta,
    /// Keeps `save` events in the order of the changes they hold.
    order: Mutex<()>,
}

impl Events for Reporter {
    fn transfers_seen(&self, found: &[Payment]) -> bool {
        let _order = self.order.lock().unwrap();
        let result = self.payments.add(found, |_| vec![]);
        match &result {
            Ok(created) if created.is_empty() => {}
            Ok(created) => {
                for payment in created {
                    send(&json!({ "event": "payment", "payment": payment }));
                }
                match self.saved() {
                    Ok(saved) => send(&json!({ "event": "save", "saved": saved })),
                    Err(error) => tracing::error!("Could not save transactions: {error}"),
                }
            }
            Err(error) => tracing::error!("Could not store transactions: {error}"),
        }
        result.is_ok()
    }

    fn stored(&self, payment: &Payment) -> Option<Payment> {
        self.payments.lookup(payment)
    }
}

impl Reporter {
    /// Everything a scan after a restart may find, so that nothing is reported twice.
    fn saved(&self) -> anyhow::Result<String> {
        let now = chrono::Utc::now();
        let mut payments = self
            .payments
            .between(now - self.window..now + TimeDelta::days(1))?;
        if payments.len() < 500 {
            // Older ones too: a bank may use one of their references again.
            payments = self.payments.list();
        }
        Ok(serde_json::to_string(&payments)?)
    }
}

struct Engine {
    gates: Arc<GateManager>,
    checkout: Arc<Checkout>,
}

impl Engine {
    fn start(options: Options, captcha: Arc<CaptchaFromApp>) -> anyhow::Result<Self> {
        let mut settings = Settings::for_embedding("config.yml".into());
        settings.gateway_auto_cron = options.auto_scan;
        settings.gateway_prelogin = false;
        settings.simulator = options.simulator;
        // As in the Node version, the browser banks follow the app's environment.
        let env = |key: &str| std::env::var(key).unwrap_or_default();
        settings.techcombank_headless = env("TECHCOMBANK_HEADLESS") == "true";
        settings.acb_manual_login = env("ACB_MANUAL_LOGIN") == "true";
        if let Ok(ms @ 1000..=u32::MAX) = env("TECHCOMBANK_LOGIN_TIMEOUT_MS").parse() {
            settings.techcombank_login_timeout = Duration::from_millis(ms.into());
        }
        let settings = Arc::new(settings);

        let configs = options
            .gateways
            .into_iter()
            .map(|mut gateway| {
                // JavaScript apps pass undefined or null for "not set".
                gateway.retain(|_, value| !value.is_null());
                gateway.entry("repeat_interval_in_sec").or_insert(json!(30));
                let entry = serde_norway::to_value(gateway)
                    .map_err(|_| AppError::bad_request("Invalid gateway configuration"))?;
                GateConfig::parse(entry)
            })
            .collect::<Result<Vec<_>>>()?;
        check_unique_names(&configs)?;

        let payments = Payments::open(Arc::new(Db::in_memory()?))?;
        if let Some(saved) = options.saved {
            // Before the gateways start, so a first scan cannot report known transfers again.
            let mut saved: Vec<Payment> = serde_json::from_str(&saved)?;
            // The oldest first: the first one of a repeated reference has the plain id.
            saved.reverse();
            payments.add(&saved, |_| vec![])?;
        }
        let days = configs
            .iter()
            .map(|config| i64::from(config.get_transaction_day_limit));
        let events = Arc::new(Reporter {
            payments,
            window: TimeDelta::days(days.max().unwrap_or_default() + 3),
            order: Mutex::default(),
        });
        let gates = GateManager::new(
            settings.clone(),
            captcha,
            Proxies::new(options.proxies),
            events.clone(),
        );
        let checkout = Checkout::new(settings, gates.clone(), events);
        gates.start(configs);
        Ok(Self { gates, checkout })
    }

    async fn call(&self, method: &str, params: &Value) -> Result<Value> {
        let text = |key: &str| params[key].as_str().unwrap_or_default();
        let amount = integer(&params["amount"]);
        Ok(match method {
            "getTargets" => json!(self.checkout.targets()),
            "createPaymentRequest" => json!(self.checkout.create(amount, text("gatewayName"))?),
            "getPaymentRequest" => json!(self.checkout.get(text("id"))?),
            "verifyPaymentRequest" => json!(self.checkout.verify(text("id")).await?),
            "getStatus" => json!(self.gates.status(text("gatewayName"))),
            "startLogin" => json!(self.gates.start_login(text("gatewayName"))?),
            "getLoginState" => json!(self.gates.login_state(text("gatewayName"))?),
            "answerLogin" => {
                json!(self
                    .gates
                    .answer_login(text("gatewayName"), text("id"), text("value"))?)
            }
            "simulatePayment" => json!(self.gates.simulate_payment(amount, text("content"))?),
            _ => return Err(AppError::not_found(format!("Unknown method {method}"))),
        })
    }
}

pub async fn run() -> anyhow::Result<()> {
    // Ctrl+C reaches this process too, but the app decides when to stop: it closes stdin.
    tokio::spawn(async { while tokio::signal::ctrl_c().await.is_ok() {} });
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let Some(first) = lines.next_line().await? else {
        return Ok(());
    };
    let started = serde_json::from_str::<Options>(&first)
        .map_err(anyhow::Error::from)
        .and_then(|options| {
            let captcha = Arc::new(CaptchaFromApp {
                available: options.has_captcha_solver,
                ..Default::default()
            });
            Ok((Arc::new(Engine::start(options, captcha.clone())?), captcha))
        });
    let (engine, captcha) = match started {
        Ok(started) => started,
        Err(error) => {
            send(&json!({ "event": "fatal", "message": error.to_string() }));
            return Ok(());
        }
    };
    send(&json!({ "event": "ready" }));

    while let Some(line) = lines.next_line().await? {
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            // JavaScript writes lone surrogates, which are not valid JSON text. The id comes first.
            let id = line
                .strip_prefix("{\"id\":")
                .and_then(|rest| rest.split(',').next());
            if let Some(id) = id.and_then(|id| id.parse::<u64>().ok()) {
                send(&json!({ "id": id, "error": "Invalid parameters", "status": 400 }));
            }
            continue;
        };
        if let Some(id) = message["captcha"].as_u64() {
            if let Some(waiting) = captcha.waiting.lock().unwrap().remove(&id) {
                let _ = waiting.send(match message["text"].as_str() {
                    Some(text) => Ok(text.to_string()),
                    None => Err(message["error"].as_str().unwrap_or("unknown error").to_string()),
                });
            }
            continue;
        }
        let engine = engine.clone();
        tokio::spawn(async move {
            let id = &message["id"];
            let method = message["method"].as_str().unwrap_or_default();
            match engine.call(method, &message["params"]).await {
                Ok(result) => send(&json!({ "id": id, "result": result })),
                Err(error) => send(&json!({
                    "id": id,
                    "error": error.message,
                    "status": error.status.as_u16(),
                })),
            }
        });
    }
    engine.gates.close();
    Ok(())
}
