use super::login::{ChallengeKind, Owner, LOGIN_REQUIRED};
use super::{refused, Bank, GateContext};
use crate::http;
use crate::settings::random_hex;
use crate::types::{js_string, parse_iso, parse_vn_strict, parse_vnd, readable, vn_now, GateType, Payment};
use anyhow::{bail, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::STANDARD, Engine};
use md5::Md5;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use rsa::pkcs8::DecodePublicKey;
use rsa::{rand_core::UnwrapErr, Oaep, PublicKey};
use serde_json::{json, Map, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256};

// Public key shipped in the iPay web client.
const PUBLIC_KEY: &str = "MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDLenQHmHpaqYX4IrRVM8H1uB21xWuY+clsvn79pMUYR2KwIEfeHcnZFFshjDs3D2ae4KprjkOFZPYzEWzakg2nOIUVWO+Q6RlAU1+1fxgTvEXi4z7yi+n0Zs0puOycrm8i67jsQfHi+HgdMxCaKzHvbECr+JWnLxnEl6615hEeMQIDAQAB";
/// 1024-bit OAEP with SHA-1
const RSA_CHUNK: usize = 128 - 42;
const ACCOUNT_MISSING: &str = "This account number was not found in VietinBank iPay";
const UNRESERVED: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');
const HEADERS: [(&str, &str); 4] = [
    ("Accept", "application/json"),
    ("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.0.0 Safari/537.36"),
    ("Origin", "https://ipay.vietinbank.vn"),
    ("Referer", "https://ipay.vietinbank.vn/"),
];

pub struct VietinBank {
    base: String,
    /// SPKI DER in base64
    public_key: String,
    session_id: Option<String>,
}

fn sign_payload(payload: &Map<String, Value>) -> String {
    let encode = |text: &str| utf8_percent_encode(text, UNRESERVED).to_string();
    let mut fields: Vec<_> = payload.iter().collect();
    // iPay sorts with localeCompare, which ignores case first.
    fields.sort_by_key(|(key, _)| key.to_lowercase());
    let query: Vec<_> = fields
        .into_iter()
        .map(|(key, value)| format!("{}={}", encode(key), encode(value.as_str().unwrap_or_default())))
        .collect();
    hex::encode(Md5::digest(query.join("&")))
}

fn encrypt_payload(payload: &Map<String, Value>, public_key: &str) -> Result<String> {
    let key = PublicKey::from_public_key_der(&STANDARD.decode(public_key)?)?;
    let bytes = serde_json::to_vec(payload)?;
    // iPay splits into equal chunks, not into full chunks plus a remainder.
    let size = bytes.len().div_ceil(bytes.len().div_ceil(RSA_CHUNK));
    let mut encrypted = Vec::new();
    for part in bytes.chunks(size) {
        encrypted.extend(key.encrypt(&mut UnwrapErr(getrandom::SysRng), Oaep::<Sha1>::new(), part)?);
    }
    Ok(STANDARD.encode(encrypted))
}

fn new_captcha_id() -> Result<String> {
    let mut bytes = [0u8; 9];
    getrandom::fill(&mut bytes)?;
    let alphabet = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    Ok(bytes
        .iter()
        .map(|byte| alphabet[*byte as usize % alphabet.len()] as char)
        .collect())
}

impl VietinBank {
    pub fn new() -> Self {
        Self {
            base: "https://api-ipay.vietinbank.vn".into(),
            public_key: PUBLIC_KEY.into(),
            session_id: None,
        }
    }

    async fn post(&mut self, cx: &GateContext, path: &str, values: Value) -> Result<Value> {
        let Value::Object(mut payload) = values else {
            bail!("Invalid VietinBank request");
        };
        payload.insert("lang".into(), "vi".into());
        payload.insert("channel".into(), "IB".into());
        let request_id = format!(
            "{}|{}",
            random_hex(6).to_uppercase(),
            chrono::Utc::now().timestamp_millis()
        );
        payload.insert("requestId".into(), request_id.into());
        if let Some(session) = &self.session_id {
            payload.insert("sessionId".into(), session.as_str().into());
        }
        payload.insert("signature".into(), sign_payload(&payload).into());

        let mut request = http::client(cx.proxy.as_ref())?.post(format!("{}{path}", self.base));
        for (name, value) in HEADERS {
            request = request.header(name, value);
        }
        let encrypted = encrypt_payload(&payload, &self.public_key)?;
        let response = request.json(&json!({ "encrypted": encrypted })).send().await?;
        // iPay reports business errors in the body of 4xx replies.
        let status = response.status().as_u16();
        if status >= 500 || status == 429 {
            bail!("Request failed with status code {status}");
        }
        match serde_json::from_slice(&response.bytes().await?) {
            Ok(data @ Value::Object(_)) => Ok(data),
            _ => {
                if status == 401 || status == 403 {
                    self.session_id = None;
                }
                bail!("Unexpected response from VietinBank (HTTP {status})")
            }
        }
    }

    /// iPay's web client loads the accounts before any history request.
    async fn check_account(&mut self, cx: &GateContext) -> Result<()> {
        let result = self
            .post(cx, "/ipay/wa/getEntitiesAndAccounts", json!({}))
            .await?;
        let accounts = result["accounts"].as_array();
        if !accounts.is_some_and(|accounts| {
            accounts
                .iter()
                .any(|account| js_string(&account["number"]) == cx.config.account)
        }) {
            self.session_id = None;
            bail!(ACCOUNT_MISSING);
        }
        Ok(())
    }

    fn map_transaction(&self, item: &Value, account: &str) -> Option<Payment> {
        let amount = parse_vnd(&js_string(&item["amount"])).filter(|amount| *amount > 0)?;
        let id = js_string(&item["trxId"]);
        if !js_string(&item["dorC"]).eq_ignore_ascii_case("C") || item["currency"] != "VND" || id.is_empty() {
            return None;
        }
        let time = js_string(&item["processDate"]);
        let time = time.trim();
        let date = parse_vn_strict(time, "%d-%m-%Y %H:%M:%S")
            .or_else(|| parse_vn_strict(time, "%d/%m/%Y %H:%M:%S"))
            .or_else(|| parse_iso(time));
        Some(Payment {
            transaction_id: format!("vietinbank-{id}"),
            amount,
            content: js_string(&item["remark"]),
            date: readable(date)?,
            gate: GateType::Vietinbank,
            account_receiver: account.into(),
        })
    }
}

#[async_trait]
impl Bank for VietinBank {
    fn has_session(&self) -> bool {
        self.session_id.is_some()
    }

    async fn login(&mut self, cx: &GateContext, owner: &Owner) -> Result<()> {
        let login_id = cx.config.login_id.as_deref().unwrap_or_default();
        for _ in 0..3 {
            let captcha_id = new_captcha_id()?;
            let mut request =
                http::client(cx.proxy.as_ref())?.get(format!("{}/api/get-captcha/{captcha_id}", self.base));
            for (name, value) in HEADERS {
                request = request.header(name, value);
            }
            let svg = http::check_status(request.send().await?)?.bytes().await?;
            let captcha = owner
                .ask(
                    ChallengeKind::Captcha,
                    "Enter the 6 digits in the image to log in to VietinBank iPay",
                    Some(format!("data:image/svg+xml;base64,{}", STANDARD.encode(svg))),
                )
                .await?;
            let result = self
                .post(
                    cx,
                    "/ipay/wa/signIn",
                    json!({
                        "userName": login_id,
                        "accessCode": cx.config.password,
                        "captchaCode": captcha,
                        "captchaId": captcha_id,
                        "browserInfo": "Chrome-147",
                        "clientInfo": "127.0.0.1;Windows",
                        "deviceIdentity": hex::encode(Sha256::digest(format!("mypay:{login_id}"))),
                        "screenResolution": "1440x900",
                    }),
                )
                .await?;
            let session = js_string(&result["sessionId"]);
            if result["error"] == false && !session.is_empty() {
                self.session_id = Some(session);
                return self.check_account(cx).await;
            }
            let code = js_string(&result["errorCode"]);
            if !code.contains("CAPTCHA") {
                let reason = match code.as_str() {
                    "LOGON_CREDENTIALS_REJECTED" => {
                        return Err(refused(
                            "VietinBank refused the login: wrong username or password".into(),
                        ))
                    }
                    "LOGON_ATTEMPTS_EXCEEDED" => "too many login attempts, check in the iPay app".into(),
                    _ => Some(js_string(&result["errorMessage"]))
                        .filter(|message| !message.is_empty())
                        .unwrap_or(code),
                };
                bail!("VietinBank refused the login: {reason}");
            }
        }
        bail!("Wrong VietinBank captcha 3 times, connect again")
    }

    async fn history(&mut self, cx: &GateContext) -> Result<Vec<Payment>> {
        if !self.has_session() {
            bail!(LOGIN_REQUIRED);
        }
        let now = vn_now();
        let oldest = now - chrono::Duration::days(cx.config.get_transaction_day_limit.into());
        let result = self
            .post(
                cx,
                "/ipay/wa/getHistTransactions",
                json!({
                    "accountNumber": cx.config.account,
                    "startDate": oldest.format("%Y-%m-%d").to_string(),
                    "endDate": now.format("%Y-%m-%d").to_string(),
                    "maxResult": cx.config.get_transaction_count_limit.to_string(),
                    "pageNumber": "0",
                    "searchFromAmt": "",
                    "searchToAmt": "",
                    "searchKey": "",
                    "tranType": "",
                }),
            )
            .await?;
        match result["transactions"].as_array() {
            Some(rows) if result["error"] == false => Ok(rows
                .iter()
                .filter_map(|item| self.map_transaction(item, &cx.config.account))
                .collect()),
            _ => {
                self.session_id = None;
                let code = Some(js_string(&result["errorCode"])).filter(|code| !code.is_empty());
                bail!(
                    "The VietinBank session has expired ({}), press \"Connect\" to log in again",
                    code.as_deref().unwrap_or("unknown error code")
                )
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::golden::{self, Codec};
    use rsa::pkcs8::EncodePublicKey;
    use rsa::PrivateKey;
    use std::sync::Arc;

    #[tokio::test]
    async fn behaves_like_node() {
        let bank_key = PrivateKey::new(&mut UnwrapErr(getrandom::SysRng), 1024).unwrap();
        let public_key = STANDARD.encode(bank_key.to_public_key().to_public_key_der().unwrap().as_bytes());
        let open = move |body: &str| {
            let body: Value = serde_json::from_str(body).unwrap();
            let bytes = STANDARD.decode(body["encrypted"].as_str().unwrap()).unwrap();
            let plain: Vec<u8> = bytes
                .chunks(128)
                .flat_map(|part| bank_key.decrypt(Oaep::<Sha1>::new(), part).unwrap())
                .collect();
            let mut fields: Map<String, Value> = serde_json::from_slice(&plain).unwrap();
            let signature = fields.shift_remove("signature").unwrap();
            assert_eq!(signature, sign_payload(&fields));
            String::from_utf8(plain).unwrap()
        };
        let codec = Codec {
            open: Arc::new(open),
            seal: None,
        };
        golden::replay("vietinbank", Some(codec), |base, _| {
            Box::new(VietinBank {
                base,
                public_key: public_key.clone(),
                session_id: None,
            })
        })
        .await;
    }

    #[test]
    fn signs_like_node() {
        let payload = json!({
            "userName": "0900000000", "accessCode": "p@ss !*()'~ đ", "captchaCode": "123456",
            "captchaId": "ABC123XYZ", "browserInfo": "Chrome-147", "clientInfo": "127.0.0.1;Windows",
            "screenResolution": "1440x900", "lang": "vi", "channel": "IB",
            "requestId": "ABCDEF|1790000000000", "sessionId": "S", "searchFromAmt": "",
            "searchToAmt": "", "searchKey": "",
        });
        assert_eq!(
            sign_payload(payload.as_object().unwrap()),
            "21428305b6b6a6666c94f830c13d66c1"
        );
        assert!(PublicKey::from_public_key_der(&STANDARD.decode(PUBLIC_KEY).unwrap()).is_ok());
    }
}
