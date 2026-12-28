use super::login::{ChallengeKind, Owner, LOGIN_REQUIRED};
use super::{load_device, refused, save_device, Bank, GateContext};
use crate::http;
use crate::settings::random_hex;
use crate::types::{js_string, parse_vn_strict, parse_vnd, readable, vn_now, GateType, Payment};
use anyhow::{bail, Result};
use async_trait::async_trait;
use serde_json::{json, Value};
use sha2::{Digest, Sha256, Sha512};

// Timo rejects /login with code 6777 when this is older than its web client.
const APP_VERSION: &str = "337";
const SIGNATURE: &str = ":WEB:WEB:337:WEB:desktop:chrome";
const SPEND_ACCOUNT: &str = "1025";
const HEADERS: [(&str, &str); 5] = [
    ("Accept", "application/json, text/plain, */*"),
    ("Content-Type", "application/json; charset=UTF-8"),
    ("Origin", "https://my.timo.vn"),
    ("Referer", "https://my.timo.vn/"),
    ("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36"),
];

struct Session {
    token: String,
    device_key: String,
}

pub struct Timo {
    base: String,
    /// Empty before the first login. Whoever knows it and the password needs no OTP.
    device_id: String,
    context_id: String,
    session: Option<Session>,
}

pub(super) fn sha256(text: &str) -> String {
    hex::encode(Sha256::digest(text))
}

/// The bank's own message, or its code when there is none.
fn reason(result: &Value) -> String {
    match js_string(&result["message"]) {
        message if message.is_empty() => format!("code {}", js_string(&result["code"])),
        message => message,
    }
}

impl Timo {
    pub fn new() -> Self {
        Self {
            base: "https://app2.timo.vn".into(),
            device_id: String::new(),
            context_id: String::new(),
            session: None,
        }
    }

    fn set_device(&mut self, device_id: String) {
        let context = sha256(&format!("WEB.{device_id}.{APP_VERSION}"));
        self.context_id = format!("{context}.{}", uuid::Uuid::new_v4());
        self.device_id = device_id;
    }

    /// The same for every login, so Timo keeps trusting this device after the first OTP.
    fn prepare_device(&mut self, cx: &GateContext) -> Result<()> {
        if self.device_id.is_empty() {
            let saved = load_device(cx, "timo").filter(|id: &String| !id.is_empty());
            let device_id = match saved {
                Some(device_id) => device_id,
                None => {
                    let device_id = random_hex(16);
                    save_device(cx, "timo", &device_id)?;
                    device_id
                }
            };
            self.set_device(device_id);
        }
        Ok(())
    }

    async fn post(
        &self,
        cx: &GateContext,
        path: &str,
        body: Value,
        headers: &[(&str, &str)],
    ) -> Result<Value> {
        let mut request = http::client(cx.proxy.as_ref())?
            .post(format!("{}{path}", self.base))
            .header("x-gofs-context-id", &self.context_id)
            .body(body.to_string());
        for (name, value) in HEADERS.iter().chain(headers) {
            request = request.header(*name, *value);
        }
        let response = request.send().await?;
        let status = response.status().as_u16();
        if status == 403 {
            bail!("Timo blocks the IP address of this server");
        }
        // Timo is down, whatever the answer says.
        let response = if status >= 500 || status == 429 {
            http::check_status(response)?
        } else {
            response
        };
        match serde_json::from_slice(&response.bytes().await?) {
            Ok(data @ Value::Object(_)) => Ok(data),
            _ => bail!("Unexpected response from Timo (HTTP {status})"),
        }
    }

    async fn sign_in(&mut self, cx: &GateContext, owner: Option<&Owner>) -> Result<()> {
        self.prepare_device(cx)?;
        let device = format!("{}{SIGNATURE}", self.device_id);
        let device = ("x-timo-devicereg", device.as_str());
        let password = cx.config.password.as_deref().unwrap_or_default();
        let body = json!({
            "username": cx.config.login_id,
            "password": hex::encode(Sha512::digest(password)),
            "lang": "vn",
        });
        let mut result = self.post(cx, "/login", body, &[device]).await?;

        // 6001: new device, 6006: two-factor.
        let code = result["code"].as_i64();
        if matches!(code, Some(6001 | 6006)) && result["data"].is_object() {
            let Some(owner) = owner else {
                bail!("Timo needs an OTP: press \"Connect\" to log in again");
            };
            let otp = owner
                .ask(
                    ChallengeKind::Otp,
                    "Enter the OTP Timo just sent by SMS or email",
                    None,
                )
                .await?;
            let mut body = json!({
                "lang": "vn",
                "refNo": result["data"]["refNo"],
                "otp": otp,
                "securityChallenge": otp,
                "securityCode": otp,
            });
            let mut path = "/login/commit";
            if code == Some(6006) {
                path = "/login/afs/commit";
                body["smsOTP"] = otp.into();
            }
            let token = js_string(&result["data"]["token"]);
            result = self.post(cx, path, body, &[device, ("token", &token)]).await?;
        }

        let device_id = js_string(&result["data"]["timoDeviceId"]);
        let token = js_string(&result["data"]["token"]);
        if result["code"] != 200 || device_id.is_empty() || token.is_empty() {
            let reason = match result["code"].as_i64() {
                Some(401) => {
                    return Err(refused(
                        "Timo refused the login: wrong phone number or password".into(),
                    ))
                }
                Some(6777) => "the Timo web version has changed, Mypay needs an update".into(),
                _ => reason(&result),
            };
            bail!("Timo refused the login: {reason}");
        }
        self.session = Some(Session {
            token,
            device_key: format!("{device_id}{SIGNATURE}"),
        });
        Ok(())
    }

    async fn fetch_history(&self, cx: &GateContext) -> Result<Value> {
        let Some(session) = &self.session else {
            bail!(LOGIN_REQUIRED);
        };
        let now = vn_now();
        let oldest = now - chrono::Duration::days(cx.config.get_transaction_day_limit.into());
        let body = json!({
            "format": "group",
            "index": 0,
            "offset": -1,
            "accountNo": cx.config.account,
            "accountType": SPEND_ACCOUNT,
            "fromDate": oldest.format("%d/%m/%Y").to_string(),
            "toDate": now.format("%d/%m/%Y").to_string(),
        });
        let headers = [
            ("token", session.token.as_str()),
            ("x-timo-devicekey", session.device_key.as_str()),
        ];
        self.post(cx, "/user/account/transaction/list", body, &headers)
            .await
    }
}

fn map_transaction(item: &Value, account: &str) -> Option<Payment> {
    // "02/11/2024 16:27:00 +0700"; the zone is always Vietnam's.
    let time = Some(js_string(&item["transactionTime"]))
        .filter(|time| !time.is_empty())
        .unwrap_or_else(|| js_string(&item["txnTime"]));
    let time: String = time.chars().take(19).collect();
    let date = readable(parse_vn_strict(&time, "%d/%m/%Y %H:%M:%S"))?;
    let content = js_string(&item["txnDesc"]);
    let amount = js_string(&item["txnAmount"]);
    let id = match js_string(&item["refNo"]) {
        id if id.is_empty() => sha256(&format!("{time}|{amount}|{content}")),
        id => id,
    };
    Some(Payment {
        transaction_id: format!("timo-{id}"),
        amount: parse_vnd(&amount)?,
        content,
        date,
        gate: GateType::Timo,
        account_receiver: account.into(),
    })
}

#[async_trait]
impl Bank for Timo {
    fn has_session(&self) -> bool {
        self.session.is_some()
    }

    async fn login(&mut self, cx: &GateContext, owner: &Owner) -> Result<()> {
        self.sign_in(cx, Some(owner)).await
    }

    async fn history(&mut self, cx: &GateContext) -> Result<Vec<Payment>> {
        let mut result = self.fetch_history(cx).await?;
        if result["code"] == 401 {
            // The device is trusted, so one sign-in usually needs no OTP.
            let session = self.session.take();
            if let Err(error) = self.sign_in(cx, None).await {
                // Timo is down, which is no reason to call the owner: the next scan tries again.
                if http::is_outage(&error) {
                    self.session = session;
                }
                return Err(error);
            }
            result = self.fetch_history(cx).await?;
        }
        let groups = match result["data"]["items"].as_array() {
            Some(groups) if result["code"] == 200 => groups,
            _ => {
                if result["code"] == 401 {
                    self.session = None;
                }
                bail!("Could not read the Timo history: {}", reason(&result));
            }
        };
        Ok(groups
            .iter()
            .flat_map(|group| group["item"].as_array().into_iter().flatten())
            .filter(|item| parse_vnd(&js_string(&item["txnAmount"])).is_some_and(|amount| amount > 0))
            .take(cx.config.get_transaction_count_limit as usize)
            .filter_map(|item| map_transaction(item, &cx.config.account))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::golden;

    #[tokio::test]
    async fn behaves_like_node() {
        golden::replay("timo", None, |base, config| {
            let mut bank = Timo { base, ..Timo::new() };
            // Node computed the id from these two.
            let login_id = config.login_id.as_deref().unwrap();
            bank.set_device(sha256(&format!("mypay:{}:{login_id}", config.name))[..32].into());
            Box::new(bank)
        })
        .await;
    }

    #[tokio::test]
    async fn an_outage_during_the_login_keeps_the_session() {
        use axum::{http::StatusCode, routing::post, Json, Router};
        let (cx, _dir) = crate::browser::tests::context(GateType::Timo);
        let down = Router::new()
            .route(
                "/user/account/transaction/list",
                post(|| async { Json(json!({"code": 401})) }),
            )
            .route(
                "/login",
                post(|| async { (StatusCode::SERVICE_UNAVAILABLE, "<h1>Maintenance</h1>") }),
            );
        let mut bank = Timo {
            base: crate::browser::tests::serve(down).await,
            session: Some(Session {
                token: "token".into(),
                device_key: "key".into(),
            }),
            ..Timo::new()
        };
        assert!(bank.history(&cx).await.is_err());
        assert!(bank.has_session());
    }

    #[test]
    fn every_gateway_keeps_a_random_device() {
        let device = |cx: &GateContext| {
            let mut bank = Timo::new();
            bank.prepare_device(cx).unwrap();
            bank.device_id
        };
        let (mut cx, dir) = crate::browser::tests::context(GateType::Timo);
        let first = device(&cx);
        assert!(first.len() == 32 && first.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(device(&cx), first);

        // As after a crash while it was written.
        let file = dir.path().join(format!("timo-{}.json", cx.config.name));
        std::fs::write(file, "").unwrap();
        let second = device(&cx);
        assert_ne!(second, first);
        assert_eq!(device(&cx), second);

        cx.config.name = "../other".into();
        assert_ne!(device(&cx), second);
        assert!(dir.path().join("timo-..%2Fother.json").exists());
    }

    #[tokio::test]
    async fn an_answer_without_a_token_is_no_login() {
        use axum::{routing::post, Json, Router};
        let (cx, _dir) = crate::browser::tests::context(GateType::Timo);
        let answer = || async { Json(json!({"code": 200, "data": {"timoDeviceId": "key"}})) };
        let mut bank = Timo {
            base: crate::browser::tests::serve(Router::new().route("/login", post(answer))).await,
            ..Timo::new()
        };
        assert!(bank.login(&cx, &Owner::default()).await.is_err());
        assert!(!bank.has_session());
    }

    #[test]
    fn hashes_the_amount_like_javascript() {
        let row = |amount: Value| json!({ "txnAmount": amount, "txnDesc": "x", "txnTime": "24/10/2026 10:20:30 +0700" });
        let whole = map_transaction(&row(json!(50000)), "1").unwrap();
        let float = map_transaction(&row(json!(50000.0)), "1").unwrap();
        assert_eq!(whole, float);
        assert_eq!(
            whole.transaction_id,
            format!("timo-{}", sha256("24/10/2026 10:20:30|50000|x"))
        );
    }
}
