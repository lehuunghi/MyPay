use super::{
    config::DEFAULT_VCB_USER_AGENT, refused, session_ended, vcb_captcha, vcb_crypto, Bank, GateContext,
};
use crate::http::{self, Client};
use crate::types::{integer, parse_vn, parse_vnd, readable, vn_now, GateType, Payment};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use chrono::Duration;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::time::Duration as StdDuration;
use tokio::sync::OnceCell;
use tokio::task::spawn_blocking;
use uuid::Uuid;

const LOGIN: &str = "/authen-service/v1/login";
const HISTORY: &str = "/bank-service/v1/transaction-history";
const REFERER: &str = "https://vcbdigibank.vietcombank.com.vn/";

pub struct Vcb {
    base_url: String,
    server_key: String,
    client_key: OnceCell<rsa::PrivateKey>,
    session: Option<Session>,
    outage: bool,
    read_captcha: fn(&[u8]) -> Result<String>,
}

struct Session {
    id: String,
    identifiers: serde_json::Map<String, Value>,
}

fn crc16(input: &str) -> u16 {
    let mut crc = 0u16;
    for byte in input.bytes() {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xa001
            } else {
                crc >> 1
            };
        }
    }
    crc
}

fn user_agent(cx: &GateContext) -> &str {
    cx.config
        .user_agent
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_VCB_USER_AGENT)
}

fn version<'a>(ua: &'a str, marker: &str) -> Option<&'a str> {
    let rest = ua.split_once(marker)?.1;
    let number = rest.split(|c: char| !c.is_ascii_digit() && c != '.').next()?;
    (!number.is_empty()).then_some(number)
}

fn browser(ua: &str) -> (&str, &str, &str) {
    let (name, version) = if let Some(v) = version(ua, "Edg/") {
        ("Microsoft Edge", v)
    } else if let Some(v) = version(ua, "Firefox/").or_else(|| version(ua, "FxiOS/")) {
        ("Firefox", v)
    } else if let Some(v) = version(ua, "Version/").filter(|_| ua.contains("Safari")) {
        ("Safari", v)
    } else {
        (
            "Chrome",
            version(ua, "Chrome/")
                .or_else(|| version(ua, "CriOS/"))
                .unwrap_or_default(),
        )
    };
    let lower = ua.to_ascii_lowercase();
    let device = if lower.contains("macintosh") || lower.contains("mac os x") {
        "MACOS_WEB"
    } else if lower.contains("linux") && !lower.contains("android") {
        "LINUX_WEB"
    } else {
        "WINDOWS_WEB"
    };
    (device, name, version)
}

impl Vcb {
    pub fn new() -> Self {
        Self {
            base_url: "https://digiapp.vietcombank.com.vn".into(),
            server_key: vcb_crypto::SERVER_KEY.into(),
            client_key: OnceCell::new(),
            session: None,
            outage: false,
            read_captcha: vcb_captcha::solve,
        }
    }

    async fn post(&self, client: &Client, cx: &GateContext, path: &str, mut body: Value) -> Result<Value> {
        let ua = user_agent(cx);
        let (device, name, version_number) = browser(ua);
        body["DT"] = json!(device);
        body["PM"] = json!(name);
        body["OV"] = json!(version_number);
        body["appVersion"] = json!("");
        let key = self
            .client_key
            .get_or_try_init(|| async { spawn_blocking(vcb_crypto::generate_key).await? })
            .await?;
        let encrypted = vcb_crypto::encrypt_request(&self.server_key, key, body)?;
        // VCB hashes the literal "undefined" until the login succeeds.
        let user = if self.session.is_some() {
            cx.config.login_id()
        } else {
            "undefined"
        };
        let request_id = format!(
            "{}{}{:x}",
            vn_now().timestamp_millis(),
            getrandom::u32()? % 100,
            crc16(user)
        );
        let mut request = client
            .post(format!("{}{path}", self.base_url))
            .header("X-Request-ID", request_id)
            .header("X-Channel", "Web")
            .header("X-Lim-ID", hex::encode(Sha256::digest(format!("{user}6q93-@u9"))))
            .header("User-Agent", ua)
            .header("Accept-Language", "vi")
            .header("Accept", "application/json, text/plain, */*")
            .header("Content-Type", "application/json")
            .header("Origin", "https://vcbdigibank.vietcombank.com.vn")
            .header("Referer", REFERER)
            .header("Sec-Fetch-Site", "same-site")
            .header("Sec-Fetch-Mode", "cors")
            .header("Sec-Fetch-Dest", "empty");
        if matches!(name, "Chrome" | "Microsoft Edge") && !version_number.is_empty() {
            let brand = if name == "Chrome" { "Google Chrome" } else { name };
            let major = version_number.split('.').next().unwrap_or_default();
            let chromium = version(ua, "Chrome/")
                .and_then(|s| s.split('.').next())
                .unwrap_or(major);
            let platform = match device {
                "MACOS_WEB" => "macOS",
                "LINUX_WEB" => "Linux",
                _ if ua.contains("Android") => "Android",
                _ => "Windows",
            };
            request = request
                .header(
                    "sec-ch-ua",
                    format!(r#""Chromium";v="{chromium}", "Not.A/Brand";v="99", "{brand}";v="{major}""#),
                )
                .header(
                    "sec-ch-ua-mobile",
                    if ua.contains("Mobile") { "?1" } else { "?0" },
                )
                .header("sec-ch-ua-platform", format!("\"{platform}\""));
        }
        let response = request.json(&encrypted).send().await?;
        let response = http::check_status(response)?.bytes().await?;
        let envelope = serde_json::from_slice(&response).with_context(|| {
            format!("VCB response error for {path}: VCB returned an invalid encrypted response")
        })?;
        vcb_crypto::decrypt(key, &envelope).map_err(|e| anyhow::anyhow!("VCB response error for {path}: {e}"))
    }

    async fn login_session(&mut self, client: &Client, cx: &GateContext) -> Result<()> {
        self.session = None;
        let mut retries = 2;
        loop {
            let token = Uuid::new_v4().to_string();
            let response = client
                .get(format!(
                    "{}/utility-service/v2/captcha/MASS/{token}",
                    self.base_url
                ))
                .header("User-Agent", user_agent(cx))
                .header("Referer", REFERER)
                .header("Accept", "application/json, text/plain, */*")
                .send()
                .await
                .map_err(wreq::Error::without_uri)?;
            if response.status() != http::StatusCode::OK {
                bail!("Captcha error ERROR|upstream {}", response.status().as_u16());
            }
            let bytes = response.bytes().await.map_err(wreq::Error::without_uri)?;
            let read = self.read_captcha;
            let captcha = spawn_blocking(move || read(&bytes)).await??;
            let data = self
                .post(
                    client,
                    cx,
                    LOGIN,
                    json!({
                        "captchaToken":token, "captchaValue":captcha, "password":cx.config.password(),
                        "user":cx.config.login_id(), "browserId":cx.config.device_id(), "mid":6,
                        "lang":"vi", "E":null, "sessionId":null
                    }),
                )
                .await?;
            if data["code"] == "0111" && retries > 0 {
                retries -= 1;
                tokio::time::sleep(StdDuration::from_secs(1)).await;
                continue;
            }
            if data["code"] == "00" && data["userInfo"].is_object() {
                if let Some(id) = data["sessionId"].as_str().filter(|s| !s.is_empty()) {
                    let identifiers = ["cif", "mobileId", "clientId"]
                        .into_iter()
                        .filter_map(|key| Some((key.to_owned(), data["userInfo"].get(key)?.clone())))
                        .collect();
                    self.session = Some(Session {
                        id: id.into(),
                        identifiers,
                    });
                    return Ok(());
                }
            }
            let hint = if data["code"] == "20231" {
                ". VCB has not verified this device_id; get a new one on the VCB website as described in docs/banks.md"
            } else {
                ""
            };
            return Err(refused(format!(
                "VCB login failed ({}): {}{hint}",
                text(&data["code"], "UNKNOWN"),
                text(&data["des"], "Unknown login error")
            )));
        }
    }

    async fn transactions(&mut self, client: &Client, cx: &GateContext) -> Result<Vec<Payment>> {
        let config = &cx.config;
        let today = vn_now();
        let from = today - Duration::days(config.get_transaction_day_limit.into());
        let from = from.format("%d/%m/%Y").to_string();
        let to = today.format("%d/%m/%Y").to_string();
        let mut seen = HashSet::new();
        let mut payments = Vec::new();
        let mut retried = false;
        let mut page = 0;
        while page < 20 {
            let session = self.session.as_ref().context("VCB session missing")?;
            let mut body = json!({
                "accountNo": config.account, "accountType": "D", "fromDate": from, "toDate": to,
                "pageIndex": page, "lengthInPage": config.get_transaction_count_limit, "mid": 14,
                "lang": "vi", "user": config.login_id()
            });
            for (key, value) in &session.identifiers {
                body[key] = value.clone();
            }
            body["browserId"] = json!(config.device_id());
            body["E"] = Value::Null;
            body["sessionId"] = json!(session.id);
            let data = self.post(client, cx, HISTORY, body).await?;
            if page == 0 && !retried && matches!(data["code"].as_str(), Some("108" | "917")) {
                retried = true;
                self.login_session(client, cx).await?;
                continue;
            }
            if data["code"] != "00" {
                bail!(
                    "VCB transaction history failed ({}): {}",
                    text(&data["code"], "UNKNOWN"),
                    text(&data["des"], "Unknown error")
                );
            }
            let rows = data["transactions"]
                .as_array()
                .context("VCB transaction history response has no transactions")?;
            for row in rows {
                if let Some(payment) = payment(row, &config.account) {
                    // Pages can overlap; VCB uses a reference again on another day.
                    if seen.insert((payment.transaction_id.clone(), payment.date)) {
                        payments.push(payment);
                    }
                }
            }
            if rows.is_empty() || integer(&data["nextIndex"]) != Some(1) {
                break;
            }
            page += 1;
        }
        Ok(payments)
    }
}

fn text<'a>(value: &'a Value, fallback: &'a str) -> &'a str {
    value.as_str().filter(|s| !s.is_empty()).unwrap_or(fallback)
}

fn payment(row: &Value, account: &str) -> Option<Payment> {
    if row["CD"] != "+" {
        return None;
    }
    let reference = row["Reference"].as_str().filter(|s| !s.is_empty())?;
    let date = row["PostingDate"].as_str()?;
    let time = row["PostingTime"].as_str()?;
    Some(Payment {
        transaction_id: format!("vcbbank-{reference}"),
        content: row["Description"].as_str().unwrap_or_default().into(),
        amount: parse_vnd(row["Amount"].as_str()?)?,
        date: readable(parse_vn(&format!("{date} {time}"), "%Y-%m-%d %H%M%S"))?,
        gate: GateType::Vcbbank,
        account_receiver: account.into(),
    })
}

#[async_trait]
impl Bank for Vcb {
    async fn prepare(&mut self, cx: &GateContext) -> Result<()> {
        if self.session.is_none() {
            self.login_session(&http::client(cx.proxy.as_ref())?, cx).await?;
        }
        Ok(())
    }

    async fn history(&mut self, cx: &GateContext) -> Result<Vec<Payment>> {
        let client = http::client(cx.proxy.as_ref())?;
        if self.session.is_none() {
            self.login_session(&client, cx).await?;
        }
        let result = self.transactions(&client, cx).await;
        let ended = session_ended(result.as_ref().err(), &mut self.outage);
        if let Err(error) = &result {
            if error
                .downcast_ref::<wreq::Error>()
                .is_some_and(wreq::Error::is_connect)
            {
                tokio::time::sleep(StdDuration::from_secs(10)).await;
            } else if ended {
                self.session = None;
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::{config::GateConfig, golden};
    use crate::{captcha::CaptchaSolver, settings::Settings};
    use axum::{
        extract::{Path, State},
        http::{HeaderMap, StatusCode, Uri},
        routing::{get, post},
        Json, Router,
    };
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    struct NoCaptcha;
    #[async_trait]
    impl CaptchaSolver for NoCaptcha {
        async fn solve(&self, _: &str) -> Result<String> {
            panic!("unexpected external solver")
        }
    }

    struct Server {
        private: rsa::PrivateKey,
        replies: Vec<Value>,
        calls: Mutex<Vec<(HeaderMap, Value)>>,
        tokens: Mutex<Vec<String>>,
    }

    async fn captcha(
        State(server): State<Arc<Server>>,
        Path(token): Path<String>,
        headers: HeaderMap,
    ) -> (StatusCode, &'static [u8]) {
        assert_eq!(headers["referer"], REFERER);
        assert_eq!(headers["user-agent"], DEFAULT_VCB_USER_AGENT);
        assert_eq!(Uuid::parse_str(&token).unwrap().get_version_num(), 4);
        let mut tokens = server.tokens.lock().unwrap();
        assert!(!tokens.contains(&token));
        tokens.push(token);
        if server.replies.is_empty() {
            return (StatusCode::INTERNAL_SERVER_ERROR, b"private upstream error");
        }
        (
            StatusCode::OK,
            include_bytes!("../../tests/data/captcha_91136.jpg"),
        )
    }

    async fn reply(
        State(server): State<Arc<Server>>,
        uri: Uri,
        headers: HeaderMap,
        Json(wire): Json<Value>,
    ) -> Json<Value> {
        let body = vcb_crypto::decrypt(&server.private, &wire).unwrap();
        if uri.path() == LOGIN {
            assert_eq!(body["mid"], 6);
            assert_eq!(
                body["captchaToken"],
                *server.tokens.lock().unwrap().last().unwrap()
            );
            assert_eq!(body["captchaValue"], "91136");
        } else {
            assert_eq!(body["mid"], 14);
        }
        let mut calls = server.calls.lock().unwrap();
        let index = calls.len();
        calls.push((headers, body));
        let client = calls[index].1["clientPubKey"].as_str().unwrap();
        Json(vcb_crypto::tests::response(client, &server.replies[index]))
    }

    async fn setup(replies: Vec<Value>) -> (Vcb, GateContext, Arc<Server>) {
        let server = Arc::new(Server {
            private: vcb_crypto::generate_key().unwrap(),
            replies,
            calls: Mutex::default(),
            tokens: Mutex::default(),
        });
        let app = Router::new()
            .route("/utility-service/v2/captcha/MASS/{token}", get(captcha))
            .route(LOGIN, post(reply))
            .route(HISTORY, post(reply))
            .with_state(server.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bank = Vcb {
            base_url: format!("http://{}", listener.local_addr().unwrap()),
            server_key: vcb_crypto::tests::public(&server.private),
            ..Vcb::new()
        };
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let cx = GateContext {
            config: GateConfig::for_test(GateType::Vcbbank),
            settings: Arc::new(Settings::for_embedding("config.yml".into())),
            captcha: Arc::new(NoCaptcha),
            proxy: None,
        };
        (bank, cx, server)
    }

    #[tokio::test]
    async fn behaves_like_node() {
        let bank_key = vcb_crypto::generate_key().unwrap();
        let server_key = vcb_crypto::tests::public(&bank_key);
        let codec = golden::Codec {
            open: Arc::new(move |body| {
                let body = serde_json::from_str(body).unwrap();
                vcb_crypto::decrypt(&bank_key, &body).unwrap().to_string()
            }),
            seal: Some(Arc::new(|answer, request| {
                let request: Value = serde_json::from_str(request).unwrap();
                let answer = serde_json::from_str(answer).unwrap();
                vcb_crypto::tests::response(request["clientPubKey"].as_str().unwrap(), &answer).to_string()
            })),
        };
        golden::replay("vcb", Some(codec), |base_url, _| {
            Box::new(Vcb {
                base_url,
                server_key: server_key.clone(),
                read_captcha: |_| Ok("12345".into()),
                ..Vcb::new()
            })
        })
        .await;
    }

    fn login() -> Value {
        json!({"code":"00", "sessionId":"session-id", "userInfo":{"cif":"cif","mobileId":"m","clientId":"c"}})
    }

    fn tx(reference: &str) -> Value {
        json!({"Reference":reference, "CD":"+", "Amount":"1,000", "Description":format!("PAY{reference}"), "PostingDate":"2026-12-12", "PostingTime":"101112"})
    }

    #[tokio::test]
    async fn login_headers_session_and_pages() {
        let mut debit = tx("B");
        debit["CD"] = json!("-");
        let (mut bank, cx, server) = setup(vec![
            login(),
            json!({"code":"00", "nextIndex":"1", "transactions":[tx("A"), debit]}),
            json!({"code":"00", "nextIndex":"0", "transactions":[tx("A"), tx("C")]}),
        ])
        .await;
        bank.prepare(&cx).await.unwrap();
        bank.prepare(&cx).await.unwrap();
        let payments = bank.history(&cx).await.unwrap();
        assert_eq!(payments.len(), 2);
        assert_eq!(
            payments[0],
            Payment {
                transaction_id: "vcbbank-A".into(),
                content: "PAYA".into(),
                amount: 1000,
                date: "2026-12-12T03:11:12Z".parse().unwrap(),
                gate: GateType::Vcbbank,
                account_receiver: cx.config.account.clone()
            }
        );
        assert_eq!(payments[1].transaction_id, "vcbbank-C");
        assert_eq!(crc16("123456789"), 0xbb3d);
        let calls = server.calls.lock().unwrap();
        assert_eq!(calls.len(), 3);
        for (i, (headers, body)) in calls.iter().enumerate() {
            let user = if i == 0 { "undefined" } else { "user" };
            assert_eq!(
                headers["x-lim-id"],
                hex::encode(Sha256::digest(format!("{user}6q93-@u9")))
            );
            assert!(headers["x-request-id"]
                .to_str()
                .unwrap()
                .ends_with(&format!("{:x}", crc16(user))));
            assert_eq!(headers["x-channel"], "Web");
            assert_eq!(headers["user-agent"], DEFAULT_VCB_USER_AGENT);
            assert_eq!(headers["accept-language"], "vi");
            assert_eq!(headers["accept"], "application/json, text/plain, */*");
            assert_eq!(headers["content-type"], "application/json");
            assert_eq!(headers["origin"], "https://vcbdigibank.vietcombank.com.vn");
            assert_eq!(headers["referer"], REFERER);
            assert!(!headers.contains_key("cookie"));
            assert_eq!(headers["sec-fetch-site"], "same-site");
            assert_eq!(headers["sec-fetch-mode"], "cors");
            assert_eq!(headers["sec-fetch-dest"], "empty");
            assert!(headers["sec-ch-ua"]
                .to_str()
                .unwrap()
                .contains(r#""Google Chrome";v="147""#));
            assert_eq!(headers["sec-ch-ua-mobile"], "?0");
            assert_eq!(headers["sec-ch-ua-platform"], "\"Windows\"");
            assert_eq!(body["DT"], "WINDOWS_WEB");
            assert_eq!(body["PM"], "Chrome");
            assert_eq!(body["OV"], "147.0.7727.56");
            assert_eq!(body["browserId"], "device");
            assert_eq!(body["user"], "user");
            assert_eq!(body["clientPubKey"], calls[0].1["clientPubKey"]);
            if i == 0 {
                assert_eq!(body["password"], "pass");
                assert!(body["sessionId"].is_null());
            } else {
                assert_eq!(body["pageIndex"], i - 1);
                assert_eq!(body["accountNo"], "123456789");
                assert_eq!(body["lengthInPage"], 100);
                assert_eq!(body["sessionId"], "session-id");
                assert_eq!(body["cif"], "cif");
                assert_eq!(body["mobileId"], "m");
                assert_eq!(body["clientId"], "c");
            }
        }
    }

    #[tokio::test]
    async fn wrong_captcha_is_bounded_and_can_recover() {
        let wrong = json!({"code":"0111", "des":"captcha sai"});
        let (mut bank, cx, server) = setup(vec![wrong.clone(); 3]).await;
        assert!(bank
            .prepare(&cx)
            .await
            .unwrap_err()
            .to_string()
            .contains("(0111)"));
        assert_eq!(server.calls.lock().unwrap().len(), 3);
        let (mut bank, cx, server) = setup(vec![wrong, login()]).await;
        bank.prepare(&cx).await.unwrap();
        assert_eq!(server.calls.lock().unwrap().len(), 2);
        assert_eq!(bank.session.unwrap().id, "session-id");
    }

    #[tokio::test]
    async fn captcha_failure_and_unverified_device_stop_immediately() {
        let (mut bank, cx, server) = setup(vec![]).await;
        assert_eq!(
            bank.prepare(&cx).await.unwrap_err().to_string(),
            "Captcha error ERROR|upstream 500"
        );
        assert!(server.calls.lock().unwrap().is_empty());
        let (mut bank, cx, server) =
            setup(vec![json!({"code":"20231", "des":"trình duyệt chưa xác thực"})]).await;
        let error = bank.history(&cx).await.unwrap_err().to_string();
        assert!(error.starts_with("VCB login failed (20231): trình duyệt chưa xác thực"));
        assert!(error.ends_with("as described in docs/banks.md"));
        assert_eq!(server.calls.lock().unwrap().len(), 1);
        assert!(bank.session.is_none());
    }

    #[tokio::test]
    async fn expired_first_page_retries_only_once() {
        let mut old = login();
        old["sessionId"] = json!("old");
        old["userInfo"] = json!({"cif":"id", "clientId":null});
        let expired = json!({"code":"108"});
        let (mut bank, cx, server) = setup(vec![
            old,
            expired.clone(),
            login(),
            json!({"code":"00","transactions":[tx("A")]}),
        ])
        .await;
        assert_eq!(bank.history(&cx).await.unwrap().len(), 1);
        {
            let calls = server.calls.lock().unwrap();
            assert!(calls[1].1.get("mobileId").is_none());
            assert_eq!(calls[1].1.get("clientId"), Some(&Value::Null));
            assert_eq!(calls[3].1["sessionId"], "session-id");
        }
        let (mut bank, cx, server) = setup(vec![login(), json!({"code":"917"}), login(), expired]).await;
        assert_eq!(
            bank.history(&cx).await.unwrap_err().to_string(),
            "VCB transaction history failed (108): Unknown error"
        );
        assert_eq!(server.calls.lock().unwrap().len(), 4);
        assert!(bank.session.is_none());
    }

    #[tokio::test]
    async fn later_expiry_and_missing_fields_are_errors() {
        for pages in [
            vec![json!({"code":"00"})],
            vec![login(), json!({"code":"00"})],
            vec![
                login(),
                json!({"code":"00","transactions":[tx("A")],"nextIndex":1}),
                json!({"code":"917"}),
            ],
        ] {
            let count = pages.len();
            let (mut bank, cx, server) = setup(pages).await;
            assert!(bank.history(&cx).await.is_err());
            assert!(bank.session.is_none());
            assert_eq!(server.calls.lock().unwrap().len(), count);
            assert_eq!(server.tokens.lock().unwrap().len(), 1);
        }
    }

    #[tokio::test]
    async fn caps_pages_and_stops_on_empty() {
        let mut replies = vec![login()];
        replies.extend((0..20).map(|_| json!({"code":"00", "nextIndex":1, "transactions":[tx("A")]})));
        replies.push(json!({"code":"00", "nextIndex":1, "transactions":[]}));
        let (mut bank, cx, server) = setup(replies).await;
        assert_eq!(bank.history(&cx).await.unwrap().len(), 1);
        assert_eq!(server.calls.lock().unwrap().len(), 21);
        assert!(bank.history(&cx).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn connection_failure_keeps_session() {
        let (mut bank, cx, _) = setup(vec![login()]).await;
        bank.prepare(&cx).await.unwrap();
        let closed = TcpListener::bind("127.0.0.1:0").await.unwrap();
        bank.base_url = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        tokio::time::pause();
        assert!(bank.history(&cx).await.is_err());
        assert!(bank.session.is_some());
    }

    #[tokio::test]
    async fn a_second_outage_ends_the_session() {
        let (mut bank, cx, _) = setup(vec![login()]).await;
        bank.prepare(&cx).await.unwrap();
        let down = Router::new().fallback(|| async { StatusCode::BAD_GATEWAY });
        bank.base_url = crate::browser::tests::serve(down).await;
        for kept in [true, false] {
            assert!(bank.history(&cx).await.is_err());
            assert_eq!(bank.session.is_some(), kept);
        }
    }

    #[tokio::test]
    async fn custom_browser_metadata_and_hints() {
        let empty = json!({"code":"00", "transactions":[]});
        let (mut bank, mut cx, server) = setup(vec![login(), empty.clone(), empty.clone(), empty]).await;
        bank.prepare(&cx).await.unwrap();
        cx.config.user_agent = Some(" Linux Chrome/140.1 Edg/141.2 ".into());
        bank.history(&cx).await.unwrap();
        cx.config.user_agent = Some("Macintosh Firefox/129.2".into());
        bank.history(&cx).await.unwrap();
        cx.config.user_agent = Some("Linux; Android 15 Chrome/140.1 Mobile Safari/537.36".into());
        bank.history(&cx).await.unwrap();
        let calls = server.calls.lock().unwrap();
        let (edge, body) = &calls[1];
        assert_eq!(edge["user-agent"], "Linux Chrome/140.1 Edg/141.2");
        assert_eq!(edge["sec-ch-ua-platform"], "\"Linux\"");
        assert_eq!(edge["sec-ch-ua-mobile"], "?0");
        assert_eq!(calls[3].0["sec-ch-ua-platform"], "\"Android\"");
        assert_eq!(calls[3].0["sec-ch-ua-mobile"], "?1");
        assert!(edge["sec-ch-ua"]
            .to_str()
            .unwrap()
            .contains(r#""Microsoft Edge";v="141""#));
        assert_eq!(body["PM"], "Microsoft Edge");
        assert_eq!(body["OV"], "141.2");
        assert_eq!(body["DT"], "LINUX_WEB");
        assert_eq!(calls[2].1["DT"], "MACOS_WEB");
        assert_eq!(calls[2].1["PM"], "Firefox");
        for name in ["sec-ch-ua", "sec-ch-ua-platform", "sec-ch-ua-mobile"] {
            assert!(!calls[2].0.contains_key(name));
        }
        assert_eq!(
            browser("Mac OS X Version/18.1 Safari"),
            ("MACOS_WEB", "Safari", "18.1")
        );
    }

    #[test]
    fn malformed_rows_and_odd_amounts() {
        let mut row = tx("001");
        row["Amount"] = json!(" 1,234,000.00 ");
        row["PostingTime"] = json!("050359");
        let p = payment(&row, "acct").unwrap();
        assert_eq!(p.amount, 1_234_000);
        assert_eq!(p.transaction_id, "vcbbank-001");
        assert_eq!(p.date.to_rfc3339(), "2026-12-11T22:03:59+00:00");
        row["Description"] = Value::Null;
        assert_eq!(payment(&row, "acct").unwrap().content, "");
        for (field, bad) in [
            ("Amount", "NaN"),
            ("Amount", "1e300"),
            ("PostingDate", "2026-02-29"),
            ("PostingTime", "250001"),
            ("Reference", ""),
        ] {
            let mut bad_row = row.clone();
            bad_row[field] = json!(bad);
            assert!(payment(&bad_row, "acct").is_none());
        }
        assert!(payment(&json!({"CD":"+"}), "acct").is_none());
    }
}
