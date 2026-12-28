use super::{refused, session_ended, Bank, GateContext, LoginRefused};
use crate::http::{self, header::HeaderMap, header::HeaderValue, StatusCode};
use crate::types::{self, GateType, Payment};
use anyhow::{anyhow, bail, Result};
use async_trait::async_trait;
use chrono::{DateTime, FixedOffset};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::time::Instant;

const API_BASE_URL: &str = "https://ebank.tpb.vn";
const LOGIN_PATH: &str = "/gateway/api/auth/login/v4/non-trust";
const TRANSACTIONS_PATH: &str = "/gateway/api/smart-search-presentation-service/v2/account-transactions/find";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36";
const SEC_CH_UA: &str = "\"Not:A-Brand\";v=\"99\", \"Google Chrome\";v=\"145\", \"Chromium\";v=\"145\"";

pub struct TpBank {
    base_url: String,
    access_token: Option<String>,
    token_expires_at: Option<Instant>,
    device_id: String,
    outage: bool,
}

impl TpBank {
    pub fn new() -> Self {
        Self {
            base_url: API_BASE_URL.to_string(),
            access_token: None,
            token_expires_at: None,
            device_id: String::new(),
            outage: false,
        }
    }

    #[cfg(test)]
    fn with_base_url(base_url: String) -> Self {
        Self {
            base_url,
            ..Self::new()
        }
    }

    fn clear_token(&mut self) {
        self.access_token = None;
        self.token_expires_at = None;
    }

    fn has_active_token(&mut self) -> bool {
        if self.token_expires_at.is_some_and(|exp| Instant::now() >= exp) {
            self.clear_token();
        }
        self.access_token.is_some()
    }

    fn default_headers(&self, accept_language: &str, device_id: &str) -> Result<HeaderMap> {
        let mut headers = HeaderMap::new();
        for (name, value) in [
            ("APP_VERSION", "2026.01.30"),
            ("Accept", "application/json, text/plain, */*"),
            ("Accept-Language", accept_language),
            ("Connection", "keep-alive"),
            ("Content-Type", "application/json"),
            ("DEVICE_NAME", "Chrome"),
            ("Origin", API_BASE_URL),
            ("PLATFORM_NAME", "WEB"),
            ("PLATFORM_VERSION", "145"),
            ("SOURCE_APP", "HYDRO"),
            ("USER_NAME", "HYD"),
            ("Sec-Fetch-Dest", "empty"),
            ("Sec-Fetch-Mode", "cors"),
            ("Sec-Fetch-Site", "same-origin"),
            ("User-Agent", USER_AGENT),
            ("sec-ch-ua", SEC_CH_UA),
            ("sec-ch-ua-mobile", "?0"),
            ("sec-ch-ua-platform", "\"Windows\""),
            ("DEVICE_ID", device_id),
        ] {
            headers.insert(name, HeaderValue::from_str(value)?);
        }
        Ok(headers)
    }

    async fn login(&mut self, cx: &GateContext) -> Result<()> {
        self.device_id = cx.config.device_id().to_string();
        let result = self.do_login(cx).await;
        match result {
            Ok((token, expires_at)) => {
                self.access_token = Some(token);
                self.token_expires_at = expires_at;
                tracing::info!("TPBankService login success");
                Ok(())
            }
            Err(error) => {
                self.clear_token();
                tracing::error!("TPBankService login failed: {error}");
                let message = format!("TPBank login failed: {error}");
                Err(match error.downcast::<LoginRefused>() {
                    Ok(refused) => LoginRefused { message, ..refused }.into(),
                    Err(_) => anyhow!(message),
                })
            }
        }
    }

    async fn do_login(&self, cx: &GateContext) -> Result<(String, Option<Instant>)> {
        let mut headers = self.default_headers("vi", &self.device_id)?;
        headers.insert("Authorization", HeaderValue::from_static("Bearer"));
        headers.insert(
            "Referer",
            HeaderValue::from_static("https://ebank.tpb.vn/retail/vX/"),
        );

        let body = json!({
            "username": cx.config.login_id(),
            "password": cx.config.password(),
            "step_2FA": "VERIFY",
            "deviceId": self.device_id,
            "transactionId": "",
        });

        let response = http::client(cx.proxy.as_ref())?
            .post(format!("{}{LOGIN_PATH}", self.base_url))
            .headers(headers)
            .json(&body)
            .send()
            .await
            .map_err(|error| error.without_uri())?;

        if matches!(
            response.status(),
            StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED
        ) {
            return Err(LoginRefused {
                message: format!("Request failed with status code {}", response.status().as_u16()),
                for_good: true,
            }
            .into());
        }
        let payload: Value = http::check_status(response)?
            .json()
            .await
            .map_err(|error| error.without_uri())?;
        let token = payload
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|token| !token.is_empty())
            .ok_or_else(|| refused("TPBank login response does not contain access_token".into()))?
            .to_string();

        // Cleared 10 seconds before the bank does.
        let expires_at = payload
            .get("expires_in")
            .and_then(parse_number)
            .filter(|secs| secs.is_finite() && *secs > 10.0)
            .and_then(|secs| Duration::try_from_secs_f64(secs - 10.0).ok())
            .and_then(|ttl| Instant::now().checked_add(ttl));

        Ok((token, expires_at))
    }

    /// None when TPBank answers 401.
    async fn fetch_history(&self, cx: &GateContext) -> Result<Option<Vec<Value>>> {
        let mut headers = self.default_headers("vi,en-US;q=0.9,en;q=0.8", &self.device_id)?;
        let token = self.access_token.as_deref().unwrap_or_default();
        headers.insert(
            "Authorization",
            HeaderValue::from_str(&format!("Bearer {token}"))?,
        );

        let today = types::vn_now();
        let from = today - chrono::Duration::days(cx.config.get_transaction_day_limit.into());
        let body = json!({
            "pageNumber": 1,
            "pageSize": cx.config.get_transaction_count_limit,
            "accountNo": cx.config.account,
            "currency": "VND",
            "maxAcentrysrno": "",
            "fromDate": from.format("%Y%m%d").to_string(),
            "toDate": today.format("%Y%m%d").to_string(),
            "keyword": "",
        });
        let response = http::client(cx.proxy.as_ref())?
            .post(format!("{}{TRANSACTIONS_PATH}", self.base_url))
            .headers(headers)
            .json(&body)
            .send()
            .await
            .map_err(|error| error.without_uri())?;
        if response.status() == StatusCode::UNAUTHORIZED {
            return Ok(None);
        }
        let payload: Value = http::check_status(response)?
            .json()
            .await
            .map_err(|error| error.without_uri())?;
        match &payload["transactionInfos"] {
            Value::Null => Ok(Some(vec![])),
            Value::Array(rows) => Ok(Some(rows.clone())),
            _ => bail!("invalid transactionInfos"),
        }
    }
}

#[async_trait]
impl Bank for TpBank {
    async fn prepare(&mut self, cx: &GateContext) -> Result<()> {
        if !self.has_active_token() {
            self.login(cx).await?;
        }
        Ok(())
    }

    async fn history(&mut self, cx: &GateContext) -> Result<Vec<Payment>> {
        self.prepare(cx).await?;
        let mut found = self.fetch_history(cx).await;
        if matches!(found, Ok(None)) {
            self.clear_token();
            self.login(cx).await?;
            found = self.fetch_history(cx).await;
        }
        let error = match found {
            Ok(Some(rows)) => {
                self.outage = false;
                return Ok(map_transactions(&rows, &cx.config.account, types::vn_now()));
            }
            Ok(None) => anyhow!("Request failed with status code 401"),
            Err(error) => error,
        };
        let ended = session_ended(Some(&error), &mut self.outage);
        tracing::error!("TPBank transaction history failed: {error}");
        if error
            .downcast_ref::<wreq::Error>()
            .is_some_and(wreq::Error::is_connect)
        {
            // The network is down, not the session: logging in again would not help.
            tokio::time::sleep(Duration::from_secs(10)).await;
        } else if ended {
            self.clear_token();
        }
        bail!("Error while fetching transaction history")
    }
}

fn parse_number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn map_transactions(rows: &[Value], account_receiver: &str, now: DateTime<FixedOffset>) -> Vec<Payment> {
    rows.iter()
        .filter_map(|item| {
            let row = item.as_object()?;
            if row.get("creditDebitIndicator").and_then(Value::as_str) != Some("CRDT") {
                return None;
            }
            let id = types::js_string(row.get("id")?);
            if id.is_empty() {
                return None;
            }
            let amount = row.get("amount").and_then(types::integer)?;
            let content = row
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let dates = [&item["transactionDate"], &item["valueDate"], &item["bookingDate"]];
            let date = types::bank_date(dates, now)?;
            Some(Payment {
                transaction_id: format!("tpbank-{id}"),
                amount,
                content,
                date,
                account_receiver: account_receiver.to_string(),
                gate: GateType::Tpbank,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn behaves_like_node() {
        crate::gates::golden::replay("tpbank", None, |base, _| Box::new(TpBank::with_base_url(base))).await;
    }

    use super::*;
    use crate::captcha::CaptchaSolver;
    use crate::gates::config::GateConfig;
    use crate::settings::Settings;
    use axum::extract::State;
    use axum::http::HeaderMap;
    use axum::routing::post;
    use axum::{Json, Router};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use tokio::net::TcpListener;

    struct NoCaptcha;
    #[async_trait]
    impl CaptchaSolver for NoCaptcha {
        async fn solve(&self, _: &str) -> Result<String> {
            bail!("no captcha")
        }
    }

    fn test_cx() -> GateContext {
        let mut config = GateConfig::for_test(GateType::Tpbank);
        config.login_id = Some("test-login".into());
        config.password = Some("test-password".into());
        config.device_id = Some("test-device".into());
        config.account = "123456789".into();
        config.get_transaction_day_limit = 14;
        config.get_transaction_count_limit = 100;
        GateContext {
            config,
            settings: Arc::new(Settings::for_embedding("config.yml".into())),
            captcha: Arc::new(NoCaptcha),
            proxy: None,
        }
    }

    type Resp = (axum::http::StatusCode, Value);
    type Recorded = (Option<String>, Option<String>, Option<String>, Value);

    struct MockState {
        login_calls: AtomicUsize,
        history_calls: AtomicUsize,
        login_resps: Mutex<Vec<Resp>>,
        history_resps: Mutex<Vec<Resp>>,
        login_reqs: Mutex<Vec<Recorded>>,
        history_reqs: Mutex<Vec<Recorded>>,
    }

    fn record_headers(headers: &HeaderMap, body: Value) -> Recorded {
        let get = |k: &str| headers.get(k).and_then(|v| v.to_str().ok()).map(str::to_string);
        (
            get("authorization"),
            get("device_id"),
            get("accept-language"),
            body,
        )
    }

    async fn spawn_server(login_resps: Vec<Resp>, history_resps: Vec<Resp>) -> (String, Arc<MockState>) {
        let state = Arc::new(MockState {
            login_calls: AtomicUsize::new(0),
            history_calls: AtomicUsize::new(0),
            login_resps: Mutex::new(login_resps),
            history_resps: Mutex::new(history_resps),
            login_reqs: Mutex::new(Vec::new()),
            history_reqs: Mutex::new(Vec::new()),
        });

        let app = Router::new()
            .route(
                LOGIN_PATH,
                post(
                    |State(state): State<Arc<MockState>>, headers: HeaderMap, Json(body): Json<Value>| async move {
                        let idx = state.login_calls.fetch_add(1, Ordering::SeqCst);
                        state.login_reqs.lock().unwrap().push(record_headers(&headers, body));
                        let list = state.login_resps.lock().unwrap();
                        let (status, payload) = list
                            .get(idx)
                            .or_else(|| list.last())
                            .cloned()
                            .unwrap_or((axum::http::StatusCode::INTERNAL_SERVER_ERROR, json!({})));
                        (status, Json(payload))
                    },
                ),
            )
            .route(
                TRANSACTIONS_PATH,
                post(
                    |State(state): State<Arc<MockState>>, headers: HeaderMap, Json(body): Json<Value>| async move {
                        let idx = state.history_calls.fetch_add(1, Ordering::SeqCst);
                        state.history_reqs.lock().unwrap().push(record_headers(&headers, body));
                        let list = state.history_resps.lock().unwrap();
                        let (status, payload) = list
                            .get(idx)
                            .or_else(|| list.last())
                            .cloned()
                            .unwrap_or((axum::http::StatusCode::INTERNAL_SERVER_ERROR, json!({})));
                        (status, Json(payload))
                    },
                ),
            )
            .with_state(state.clone());

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), state)
    }

    fn vn_time(iso: &str) -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339(iso)
            .unwrap()
            .with_timezone(&types::vn_zone())
    }

    #[test]
    fn keeps_transaction_time_when_tpbank_returns_timestamp() {
        let now = vn_time("2026-06-12T15:00:00.000Z");
        let payments = map_transactions(
            &[json!({
                "id": "tx-1",
                "amount": "20000",
                "description": "PAYB8CS59XQP",
                "creditDebitIndicator": "CRDT",
                "bookingDate": "2026-06-12T21:13:20+07:00"
            })],
            "123456789",
            now,
        );

        assert_eq!(payments.len(), 1);
        assert_eq!(payments[0].transaction_id, "tpbank-tx-1");
        assert_eq!(payments[0].amount, 20_000);
        assert_eq!(payments[0].content, "PAYB8CS59XQP");
        assert_eq!(payments[0].account_receiver, "123456789");
        assert_eq!(payments[0].gate, GateType::Tpbank);
        assert_eq!(
            payments[0]
                .date
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "2026-06-12T14:13:20.000Z"
        );
    }

    #[test]
    fn treats_date_only_transaction_from_today_as_newly_observed() {
        let now = vn_time("2026-06-12T14:15:00.000Z");
        let payments = map_transactions(
            &[json!({
                "id": "tx-2",
                "amount": 20000,
                "description": "PAYB8CS59XQP",
                "creditDebitIndicator": "CRDT",
                "bookingDate": "2026-06-12"
            })],
            "123456789",
            now,
        );

        assert_eq!(payments.len(), 1);
        assert_eq!(
            payments[0]
                .date
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "2026-06-12T14:15:00.000Z"
        );
    }

    #[test]
    fn timestamp_order_and_past_date_only_and_malformed_rows() {
        let now = vn_time("2026-06-12T18:00:00.000Z"); // 2026-06-13 01:00 VN
        let payments = map_transactions(
            &[
                // transactionDate wins over valueDate and bookingDate
                json!({
                    "id": "1",
                    "amount": "10000",
                    "creditDebitIndicator": "CRDT",
                    "transactionDate": "2026-06-12 09:05",
                    "valueDate": "2026-06-10",
                    "bookingDate": "2026-06-09"
                }),
                // valueDate wins over bookingDate when transactionDate is empty
                json!({
                    "id": "2",
                    "amount": "10000",
                    "creditDebitIndicator": "CRDT",
                    "transactionDate": "not-a-date",
                    "valueDate": "2026-06-12",
                    "bookingDate": "2026-06-09"
                }),
                // outgoing transfer ignored
                json!({
                    "id": "3",
                    "amount": "10000",
                    "creditDebitIndicator": "DBIT",
                    "bookingDate": "2026-06-13"
                }),
                // malformed rows skipped
                json!(null),
                json!({ "creditDebitIndicator": "CRDT", "amount": "10000" }),
                json!({ "id": "", "creditDebitIndicator": "CRDT", "amount": "10000" }),
                json!({ "id": "4", "creditDebitIndicator": "CRDT", "amount": "abc" }),
                json!({ "id": "5", "creditDebitIndicator": "CRDT", "amount": "100.5" }),
                // Without a readable date it would be a new transfer at every scan.
                json!({
                    "id": "6",
                    "amount": "5000",
                    "creditDebitIndicator": "CRDT",
                    "bookingDate": "not-a-date"
                }),
            ],
            "123456789",
            now,
        );

        assert_eq!(payments.len(), 2);
        assert_eq!(payments[0].transaction_id, "tpbank-1");
        assert_eq!(
            payments[0]
                .date
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "2026-06-12T02:05:00.000Z"
        );
        // 2026-06-12 is yesterday in VN time when UTC is 2026-06-12T18:00Z.
        assert_eq!(payments[1].transaction_id, "tpbank-2");
        assert_eq!(
            payments[1]
                .date
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
            "2026-06-11T17:00:00.000Z"
        );
        assert_eq!(payments[1].content, "");
    }

    #[tokio::test]
    async fn normal_history_and_request_shapes() {
        let (base_url, state) = spawn_server(
            vec![(
                axum::http::StatusCode::OK,
                json!({ "access_token": "tok-1", "expires_in": 300 }),
            )],
            vec![(
                axum::http::StatusCode::OK,
                json!({
                    "transactionInfos": [
                        {
                            "id": "tx-1",
                            "amount": "50000",
                            "description": "IN",
                            "creditDebitIndicator": "CRDT",
                            "transactionDate": "2026-06-12T21:13:20+07:00"
                        },
                        {
                            "id": "tx-out",
                            "amount": "10000",
                            "description": "OUT",
                            "creditDebitIndicator": "DBIT",
                            "transactionDate": "2026-06-12T21:13:20+07:00"
                        }
                    ]
                }),
            )],
        )
        .await;

        let cx = test_cx();
        let mut bank = TpBank::with_base_url(base_url);
        let payments = bank.history(&cx).await.unwrap();
        assert_eq!(payments.len(), 1);
        assert_eq!(payments[0].transaction_id, "tpbank-tx-1");
        assert_eq!(payments[0].amount, 50_000);
        // The second call reuses the token.
        bank.history(&cx).await.unwrap();

        let login_reqs = state.login_reqs.lock().unwrap();
        assert_eq!(login_reqs.len(), 1);
        assert_eq!(login_reqs[0].0.as_deref(), Some("Bearer"));
        assert_eq!(login_reqs[0].1.as_deref(), Some("test-device"));
        assert_eq!(login_reqs[0].2.as_deref(), Some("vi"));
        assert_eq!(
            login_reqs[0].3,
            json!({
                "username": "test-login",
                "password": "test-password",
                "step_2FA": "VERIFY",
                "deviceId": "test-device",
                "transactionId": "",
            })
        );

        let history_reqs = state.history_reqs.lock().unwrap();
        assert_eq!(history_reqs.len(), 2);
        assert_eq!(history_reqs[0].0.as_deref(), Some("Bearer tok-1"));
        assert_eq!(history_reqs[0].1.as_deref(), Some("test-device"));
        assert_eq!(history_reqs[0].2.as_deref(), Some("vi,en-US;q=0.9,en;q=0.8"));
        assert_eq!(history_reqs[0].3["pageNumber"], 1);
        assert_eq!(history_reqs[0].3["pageSize"], 100);
        assert_eq!(history_reqs[0].3["accountNo"], "123456789");
        assert_eq!(history_reqs[0].3["currency"], "VND");
    }

    #[tokio::test]
    async fn logs_in_again_and_retries_once_on_401() {
        let (base_url, state) = spawn_server(
            vec![(
                axum::http::StatusCode::OK,
                json!({ "access_token": "fresh-token", "expires_in": 300 }),
            )],
            vec![
                (
                    axum::http::StatusCode::UNAUTHORIZED,
                    json!({ "error": "expired" }),
                ),
                (axum::http::StatusCode::OK, json!({ "transactionInfos": [] })),
            ],
        )
        .await;

        let cx = test_cx();
        let mut bank = TpBank::with_base_url(base_url);
        bank.access_token = Some("expired-token".into());
        bank.device_id = "test-device".into();

        let payments = bank.history(&cx).await.unwrap();
        assert!(payments.is_empty());
        assert_eq!(state.login_calls.load(Ordering::SeqCst), 1);
        assert_eq!(state.history_calls.load(Ordering::SeqCst), 2);
        assert_eq!(
            state.history_reqs.lock().unwrap()[1].0.as_deref(),
            Some("Bearer fresh-token")
        );
    }

    #[tokio::test]
    async fn stops_after_one_retry_when_401_happens_twice() {
        let (base_url, state) = spawn_server(
            vec![(
                axum::http::StatusCode::OK,
                json!({ "access_token": "fresh-token", "expires_in": 300 }),
            )],
            vec![
                (axum::http::StatusCode::UNAUTHORIZED, json!({})),
                (axum::http::StatusCode::UNAUTHORIZED, json!({})),
            ],
        )
        .await;

        let cx = test_cx();
        let mut bank = TpBank::with_base_url(base_url);
        bank.access_token = Some("expired-token".into());
        bank.device_id = "test-device".into();

        let err = bank.history(&cx).await.unwrap_err();
        assert_eq!(err.to_string(), "Error while fetching transaction history");
        assert_eq!(state.login_calls.load(Ordering::SeqCst), 1);
        assert_eq!(state.history_calls.load(Ordering::SeqCst), 2);
        assert!(bank.access_token.is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn clears_token_ten_seconds_before_expiry() {
        let (base_url, state) = spawn_server(
            vec![
                (
                    axum::http::StatusCode::OK,
                    json!({ "access_token": "tok-1", "expires_in": 30 }),
                ),
                (
                    axum::http::StatusCode::OK,
                    json!({ "access_token": "tok-2", "expires_in": 30 }),
                ),
            ],
            vec![(axum::http::StatusCode::OK, json!({ "transactionInfos": [] }))],
        )
        .await;

        let cx = test_cx();
        let mut bank = TpBank::with_base_url(base_url);
        bank.prepare(&cx).await.unwrap();
        assert_eq!(state.login_calls.load(Ordering::SeqCst), 1);

        tokio::time::advance(Duration::from_secs(19)).await;
        bank.history(&cx).await.unwrap();
        assert_eq!(state.login_calls.load(Ordering::SeqCst), 1);

        tokio::time::advance(Duration::from_secs(2)).await;
        bank.history(&cx).await.unwrap();
        assert_eq!(state.login_calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn handles_empty_lists_and_error_payloads_without_leaking_secrets() {
        let (base_url, state) = spawn_server(
            vec![
                (
                    axum::http::StatusCode::OK,
                    json!({ "access_token": "super-secret-tok", "expires_in": 300 }),
                ),
                (axum::http::StatusCode::OK, json!({ "message": "no token" })),
            ],
            vec![
                (axum::http::StatusCode::OK, json!({})),
                (axum::http::StatusCode::OK, json!({ "transactionInfos": "bad" })),
                (
                    axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                    json!({ "error": "boom" }),
                ),
            ],
        )
        .await;

        let cx = test_cx();
        let mut bank = TpBank::with_base_url(base_url);
        // Empty/missing transactionInfos -> []
        assert!(bank.history(&cx).await.unwrap().is_empty());
        // Non-array transactionInfos -> error and clears token
        let err = bank.history(&cx).await.unwrap_err().to_string();
        assert_eq!(err, "Error while fetching transaction history");
        assert!(!err.contains("super-secret-tok"));
        assert!(bank.access_token.is_none());
        // Next login response missing access_token -> error
        let err = bank.history(&cx).await.unwrap_err().to_string();
        assert!(err.contains("TPBank login failed"));
        assert!(!err.contains("test-password"));
        assert_eq!(state.login_calls.load(Ordering::SeqCst), 2);
    }
}
