use super::login::{ChallengeKind, Owner, LOGIN_REQUIRED};
use super::{load_device, save_device, vcb_crypto, Bank, GateContext};
use crate::http;
use crate::settings::random_hex;
use crate::types::{js_string, parse_vn_strict, parse_vnd, readable, vn_now, GateType, Payment};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::{DateTime, Utc};
use rsa::PrivateKey;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const WEB_ORIGIN: &str = "https://smartbanking.bidv.com.vn";
// Public key shipped in the SmartBanking web client.
const SERVER_KEY: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAy6bC9ub46VDwZL5rwtbW2vBlHsqGzn6kr8OX7dKn+jHZxJxHSOGwTlqi+/QsSZ8wbUDkyK66atYB4Y06j1HSRimLG2zKK6BwqtMwM1VBwepy6nB+JsbobmvDInU/8cArdQRVNwWMHWwV0ZB0a3wpFCvVSwF61zFh5aG1Gbfvkbwdh4bpRa860MTyK19+rRXboROQmQYXfLWbrsI7vc3QFRfgHIdh3baVd0mjmgMhE9yXwzroOxd418aWUQ9eSY1xmEmX9QynG9dYBMl/zzuSmM6CfJwKdsswKF0vmhRSLOBv+j/jABADcnrcIhcBS3EnTtSXDQPn/O/osqvRu5qxvQIDAQAB";
const MAX_PAGES: usize = 10;
const HEADERS: [(&str, &str); 4] = [
    ("Accept-Language", "vi"),
    ("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/156.0.0.0 Safari/537.36"),
    ("Origin", WEB_ORIGIN),
    ("Referer", "https://smartbanking.bidv.com.vn/"),
];

struct Endpoint {
    path: &'static str,
    mid: u32,
    function: &'static str,
}
const LOGIN: Endpoint = Endpoint {
    path: "authensrv/auth/login",
    mid: 1,
    function: "1",
};
const APPROVAL: Endpoint = Endpoint {
    path: "authensrv/auth/result-cross-login",
    mid: 30,
    function: "1",
};
const HISTORY: Endpoint = Endpoint {
    path: "transferinsrv/accounts/history",
    mid: 12,
    function: "6",
};

/// The approved browser identity: keeping it makes later logins captcha-only.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Device {
    browser_id: String,
    client_id: String,
}

impl Device {
    /// Empty when nothing usable is saved: BIDV then asks for approval in the app.
    fn load(cx: &GateContext, user: &str) -> Self {
        load_device(cx, "bidv")
            .filter(|device: &Self| device.browser_id.ends_with(user))
            .unwrap_or_default()
    }
}

pub struct Bidv {
    base: String,
    /// SPKI DER in base64
    server_key: String,
    access_key: String,
    logged_in: bool,
    device: Device,
    /// New for every login.
    key: Option<PrivateKey>,
}

fn user(cx: &GateContext) -> &str {
    cx.config.login_id.as_deref().unwrap_or_default().trim()
}

fn check_success(result: &Value, prefix: &str) -> Result<()> {
    let code = js_string(&result["code"]);
    if code == "00" {
        return Ok(());
    }
    match js_string(&result["des"]) {
        reason if reason.is_empty() => bail!("{prefix}: code {code}"),
        reason => bail!("{prefix}: {reason}"),
    }
}

fn parse_date(item: &Value) -> Option<DateTime<Utc>> {
    let text = format!("{} {}", js_string(&item["txnDate"]), js_string(&item["txnTime"]));
    parse_vn_strict(&text, "%d/%m/%Y %H:%M:%S")
}

fn map_transaction(item: &Value, account: &str) -> Option<Payment> {
    let amount = parse_vnd(&js_string(&item["amount"])).filter(|amount| *amount > 0)?;
    let id = js_string(&item["refNo"]);
    if item["txnType"] != "+" || item["ccy"] != "VND" || id.is_empty() {
        return None;
    }
    Some(Payment {
        transaction_id: format!("bidv-{id}"),
        amount,
        content: js_string(&item["txnRemark"]),
        date: readable(parse_date(item))?,
        gate: GateType::Bidv,
        account_receiver: account.into(),
    })
}

/// BIDV sometimes repeats "Bearer" in the token it returns.
fn clean_token(token: &str) -> &str {
    let bearer = |text: &str| {
        text.get(..6)
            .is_some_and(|start| start.eq_ignore_ascii_case("bearer"))
    };
    if bearer(token) {
        let rest = token[6..].trim_start();
        if rest.len() < token.len() - 6 && bearer(rest) {
            return rest;
        }
    }
    token
}

impl Bidv {
    pub fn new() -> Self {
        Self {
            base: "https://omnigateway.bidv.com.vn/".into(),
            server_key: SERVER_KEY.into(),
            access_key: String::new(),
            logged_in: false,
            device: Device::default(),
            key: None,
        }
    }

    async fn call(&mut self, cx: &GateContext, endpoint: &Endpoint, fields: Value) -> Result<Value> {
        let key = self.key.as_ref().context(LOGIN_REQUIRED)?;
        let mut payload = fields;
        for (name, value) in [
            ("mid", json!(endpoint.mid)),
            ("DT", json!("WINDOWS_WEB")),
            ("PM", json!("Chrome")),
            ("OV", json!("156.0.8078.129")),
            ("appVersion", json!("3.15.12.75")),
            ("E", json!(self.device.browser_id)),
            ("clientId", json!(self.device.client_id)),
            ("lang", json!("vi")),
            ("user", json!(user(cx))),
            ("function", json!(endpoint.function)),
        ] {
            payload[name] = value;
        }
        let mut body = vcb_crypto::encrypt_request(&self.server_key, key, payload)?;
        body["mid"] = endpoint.mid.into();

        let mut random = [0u8; 8];
        getrandom::fill(&mut random)?;
        let request_id = format!(
            "{}{:010}",
            Utc::now().timestamp_millis(),
            u64::from_le_bytes(random) % 10_000_000_000
        );
        let mut request = http::client(cx.proxy.as_ref())?
            .post(format!("{}{}", self.base, endpoint.path))
            .header("Accept", "application/json")
            .header("Authorization", &self.access_key)
            .header("X-channel", "IB")
            .header("X-Request-ID", request_id);
        for (name, value) in HEADERS {
            request = request.header(name, value);
        }
        let response = request.json(&body).send().await?;
        // Every reply renews the token.
        if let Some(token) = response
            .headers()
            .get("authorization")
            .and_then(|token| token.to_str().ok())
            .filter(|token| !token.is_empty())
        {
            self.access_key = clean_token(token).into();
        }
        // BIDV sends encrypted error bodies with non-2xx statuses.
        let status = response.status().as_u16();
        match serde_json::from_slice::<Value>(&response.bytes().await?) {
            Ok(data) if data["d"].is_string() && data["k"].is_string() => vcb_crypto::decrypt(key, &data)
                .map_err(|_| anyhow::anyhow!("Could not decrypt the BIDV response")),
            Ok(data @ Value::Object(_)) => Ok(data),
            _ => bail!("Unexpected response from BIDV (HTTP {status})"),
        }
    }
}

#[async_trait]
impl Bank for Bidv {
    fn has_session(&self) -> bool {
        self.logged_in
    }

    async fn login(&mut self, cx: &GateContext, owner: &Owner) -> Result<()> {
        let user = user(cx);
        if !(9..=12).contains(&user.len()) || !user.bytes().all(|byte| byte.is_ascii_digit()) {
            bail!("The BIDV username must be a phone number");
        }
        self.key = Some(tokio::task::spawn_blocking(vcb_crypto::generate_key).await??);
        self.access_key.clear();
        self.logged_in = false;
        self.device = Device::load(cx, user);

        let captcha_token = uuid::Uuid::new_v4().to_string();
        let mut request = http::client(cx.proxy.as_ref())?
            .get(format!("{}authensrv/captcha/{captcha_token}", self.base))
            // With "Accept: application/json" BIDV answers an error instead.
            .header("Accept", "image/*");
        for (name, value) in HEADERS {
            request = request.header(name, value);
        }
        let response = http::check_status(request.send().await?)?;
        let is_image = response
            .headers()
            .get("content-type")
            .is_some_and(|kind| kind.as_bytes().starts_with(b"image/"));
        if !is_image {
            bail!("BIDV did not return a captcha image, try again later");
        }
        let image = STANDARD.encode(response.bytes().await?);
        let captcha = owner
            .ask(
                ChallengeKind::Captcha,
                "Enter the code in the image to log in to BIDV SmartBanking",
                Some(format!("data:image/jpeg;base64,{image}")),
            )
            .await?;

        let refused = "BIDV refused the login";
        let fields = json!({
            "user": user,
            "pin": cx.config.password,
            "captchaToken": captcha_token,
            "captchaValue": captcha,
        });
        let mut result = self.call(cx, &LOGIN, fields).await?;
        check_success(&result, refused).map_err(|error| super::refused(error.to_string()))?;

        match js_string(&result["loginType"]).as_str() {
            "1" => {}
            "8" | "15" => {
                let token = result["token"].take();
                if self.device.browser_id.is_empty() {
                    self.device.browser_id = random_hex(5) + user;
                }
                let approval = owner.approval(
                    "Open the BIDV SmartBanking app and approve the login, then do not open the app again",
                );
                loop {
                    let mut fields = json!({ "user": user });
                    if !token.is_null() {
                        fields["token"] = token.clone();
                    }
                    result = self.call(cx, &APPROVAL, fields).await?;
                    if js_string(&result["code"]) != "88" {
                        break;
                    }
                    approval.wait().await?;
                }
                check_success(&result, refused).map_err(|error| super::refused(error.to_string()))?;
            }
            other => bail!("BIDV asked for an unsupported login method: {other}"),
        }

        if self.access_key.is_empty() {
            bail!("BIDV did not return a login session");
        }
        let client_id = js_string(&result["clientId"]);
        if !client_id.is_empty() {
            self.device.client_id = client_id;
        }
        save_device(cx, "bidv", &self.device)?;
        self.logged_in = true;
        Ok(())
    }

    async fn history(&mut self, cx: &GateContext) -> Result<Vec<Payment>> {
        if !self.logged_in {
            bail!(LOGIN_REQUIRED);
        }
        let now = vn_now();
        let oldest = now - chrono::Duration::days(cx.config.get_transaction_day_limit.into());
        let mut rows: Vec<Value> = Vec::new();
        let mut cursor =
            json!({ "moreRecord": "N", "nextRunbal": "", "postingDate": "", "postingOrder": "" });

        for _ in 0..MAX_PAGES {
            let mut fields = json!({
                "accNo": cx.config.account,
                "accType": "D",
                "toDate": now.format("%Y%m%d").to_string(),
                "fromDate": "",
            });
            for (name, value) in cursor.as_object().into_iter().flatten() {
                if !value.is_null() {
                    fields[name] = value.clone();
                }
            }
            let mut result = self.call(cx, &HISTORY, fields).await?;
            if js_string(&result["code"]) == "98" {
                self.logged_in = false;
                bail!("The BIDV session has expired, press \"Connect\" to log in again");
            }
            check_success(&result, "Could not read the BIDV history")?;
            let Value::Array(page) = result["txnList"].take() else {
                break;
            };
            let Some(last) = page.last().cloned() else { break };
            rows.extend(page);
            if result["moreRecord"] != "Y"
                || rows.len() >= cx.config.get_transaction_count_limit as usize
                || parse_date(&last).is_some_and(|date| date < oldest)
            {
                break;
            }
            cursor = json!({
                "moreRecord": "Y",
                "nextRunbal": last["balance"],
                "postingDate": last["postingDate"],
                "postingOrder": last["postingOrder"],
            });
        }
        Ok(rows
            .iter()
            .filter_map(|item| map_transaction(item, &cx.config.account))
            .filter(|payment| payment.date > oldest)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::golden::{self, Codec};
    use rsa::pkcs8::EncodePublicKey;
    use std::sync::Arc;

    #[tokio::test]
    async fn behaves_like_node() {
        let bank_key = vcb_crypto::generate_key().unwrap();
        let server_key = STANDARD.encode(bank_key.to_public_key().to_public_key_der().unwrap().as_bytes());
        let open = move |body: &str| {
            let body: Value = serde_json::from_str(body).unwrap();
            vcb_crypto::decrypt(&bank_key, &body).unwrap().to_string()
        };
        let seal = |answer: &str, request: &str| {
            let request: Value = serde_json::from_str(request).unwrap();
            let answer: Value = serde_json::from_str(answer).unwrap();
            vcb_crypto::encrypt(request["clientPubKey"].as_str().unwrap(), &answer)
                .unwrap()
                .to_string()
        };
        let codec = Codec {
            open: Arc::new(open),
            seal: Some(Arc::new(seal)),
        };
        golden::replay("bidv", Some(codec), |base, _| {
            Box::new(Bidv {
                base: base + "/",
                server_key: server_key.clone(),
                ..Bidv::new()
            })
        })
        .await;
    }

    #[test]
    fn every_gateway_has_its_own_device_file() {
        let (mut cx, dir) = crate::browser::tests::context(crate::types::GateType::Bidv);
        cx.settings = Arc::new(crate::settings::Settings {
            browser_data_dir: dir.path().join("browser"),
            ..(*cx.settings).clone()
        });
        let names = ["shop", "web/a", "shop/a", "../a", r"shop\a", "c:a", "shop%2Fa"];
        for name in names {
            cx.config.name = name.into();
            let device = Device {
                browser_id: format!("{name}0900000000"),
                ..Device::default()
            };
            save_device(&cx, "bidv", &device).unwrap();
        }
        for name in names {
            cx.config.name = name.into();
            assert_eq!(
                Device::load(&cx, "0900000000").browser_id,
                format!("{name}0900000000")
            );
        }
        let folder = &cx.settings.browser_data_dir;
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), names.len());
        assert!(folder.join("bidv-shop.json").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(folder.metadata().unwrap().permissions().mode() & 0o777, 0o700);
        }
    }

    #[test]
    fn drops_a_repeated_bearer() {
        for (token, clean) in [
            ("Bearer abc", "Bearer abc"),
            ("Bearer Bearer abc", "Bearer abc"),
            ("bearer  Bearer abc", "Bearer abc"),
            ("BearerBearer", "BearerBearer"),
            ("đ", "đ"),
            ("", ""),
        ] {
            assert_eq!(clean_token(token), clean);
        }
    }

    #[test]
    fn server_key_is_valid() {
        let key = vcb_crypto::generate_key().unwrap();
        assert!(vcb_crypto::encrypt_request(SERVER_KEY, &key, json!({})).is_ok());
    }
}
