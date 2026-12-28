use super::login::{ChallengeKind, Owner, LOGIN_REQUIRED};
use super::{refused, Bank, GateContext};
use crate::http;
use crate::types::{bank_date, js_string, parse_vnd, vn_now, GateType, Payment};
use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chrono::{DateTime, Utc};
use fancy_regex::Regex;
use scraper::{Html, Selector};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;
use url::form_urlencoded::Serializer;
use url::Url;

const OIDC_PATH: &str = "/auth/realms/backbase/protocol/openid-connect";
const CLIENT_ID: &str = "bb-web-client";
const REDIRECT_PATH: &str = "/select-context";
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.0.0 Safari/537.36";
const MAX_LOGIN_STEPS: usize = 20;
const EXPIRED: &str = "The OCB session has expired, press \"Connect\" to log in again";

static FORM: LazyLock<Selector> = LazyLock::new(|| Selector::parse("form").unwrap());
static INPUT: LazyLock<Selector> = LazyLock::new(|| Selector::parse("input").unwrap());
static OTP_FIELD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("(?i)otp|verification.?code|auth.?code").unwrap());
static NO_AGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i);\s*max-age=0").unwrap());

/// OCB OMNI: Keycloak login (PKCE), then an OTP or approval in the OCB app.
pub struct Ocb {
    origin: String,
    issuer: String,
    access_token: Option<String>,
    refresh_token: String,
    expires_at: DateTime<Utc>,
    arrangement_id: Option<String>,
    cookies: Vec<(String, String)>,
}

/// One answer of the login server.
struct Page {
    url: Url,
    status: u16,
    location: Option<String>,
    body: String,
}

impl Page {
    /// Some while OCB reports on an approval in the app.
    fn poll(&self) -> Option<Value> {
        serde_json::from_str::<Value>(&self.body)
            .ok()
            .filter(|data| !js_string(&data["status"]).is_empty())
    }
}

struct LoginForm {
    url: Url,
    fields: Vec<(String, String)>,
}

impl LoginForm {
    /// The first form of a Keycloak page.
    fn parse(html: &str, page: &Url) -> Result<Option<Self>> {
        let html = Html::parse_document(html);
        let Some(form) = html.select(&FORM).next() else {
            return Ok(None);
        };
        let mut found = Self {
            url: match form.attr("action").filter(|action| !action.is_empty()) {
                Some(action) => page.join(action)?,
                None => page.clone(),
            },
            fields: vec![],
        };
        for input in form.select(&INPUT) {
            let kind = input.attr("type").unwrap_or_default().to_lowercase();
            let name = input.attr("name").unwrap_or_default();
            if !name.is_empty() && !matches!(kind.as_str(), "button" | "submit" | "checkbox" | "radio") {
                found.set(name, input.attr("value").unwrap_or_default());
            }
        }
        Ok(Some(found))
    }

    fn field(&self, matches: impl Fn(&str) -> bool) -> Option<String> {
        let mut names = self.fields.iter().map(|(name, _)| name);
        names.find(|name| matches(name)).cloned()
    }

    fn set(&mut self, name: &str, value: &str) {
        match self.fields.iter_mut().find(|(known, _)| known == name) {
            Some((_, old)) => *old = value.into(),
            None => self.fields.push((name.into(), value.into())),
        }
    }

    fn encoded(&self) -> String {
        encode(&self.fields)
    }
}

fn encode<K: AsRef<str>, V: AsRef<str>>(pairs: &[(K, V)]) -> String {
    Serializer::new(String::new()).extend_pairs(pairs).finish()
}

fn random_token(bytes: usize) -> Result<String> {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer)?;
    Ok(URL_SAFE_NO_PAD.encode(buffer))
}

/// The account sits at an undocumented depth of the product summary.
fn find_arrangement(summary: &Value, account: &str) -> Option<String> {
    let mut pending = vec![summary];
    while let Some(value) = pending.pop() {
        match value {
            Value::Object(fields) => {
                let id = js_string(&value["id"]);
                let is_account = ["BBAN", "bban", "accountNumber"]
                    .iter()
                    .any(|name| js_string(&value[name]) == account);
                if !id.is_empty() && is_account {
                    return Some(id);
                }
                pending.extend(fields.values());
            }
            Value::Array(items) => pending.extend(items),
            _ => {}
        }
    }
    None
}

impl Ocb {
    pub fn new() -> Self {
        Self {
            origin: "https://ocbomni.ocb.com.vn".into(),
            issuer: "https://identity-omni.ocb.com.vn".into(),
            access_token: None,
            refresh_token: String::new(),
            expires_at: DateTime::UNIX_EPOCH,
            arrangement_id: None,
            cookies: vec![],
        }
    }

    /// Cookies and credentials only ever go to OCB's identity host.
    async fn identity_request(&mut self, cx: &GateContext, url: Url, body: Option<String>) -> Result<Page> {
        if url.origin().ascii_serialization() != self.issuer {
            bail!("OCB redirected the login to an unknown address, stopped");
        }
        let client = http::builder(cx.proxy.as_ref())?
            .redirect(wreq::redirect::Policy::none())
            .build()?;
        let cookies: Vec<_> = self
            .cookies
            .iter()
            .map(|(name, value)| format!("{name}={value}"))
            .collect();
        let mut request = match body {
            Some(body) => client
                .post(url.as_str())
                .header("Content-Type", "application/x-www-form-urlencoded")
                .body(body),
            None => client.get(url.as_str()),
        }
        .header("User-Agent", USER_AGENT)
        .header("Accept", "text/html, application/json");
        if !cookies.is_empty() {
            request = request.header("Cookie", cookies.join("; "));
        }
        // Login URLs hold one-time codes.
        let response = request.send().await.map_err(|error| error.without_uri())?;
        let status = response.status().as_u16();
        if status >= 500 || status == 429 {
            bail!("Request failed with status code {status}");
        }
        for cookie in response.headers().get_all("set-cookie") {
            let cookie = String::from_utf8_lossy(cookie.as_bytes());
            let pair = cookie.split(';').next().unwrap_or_default();
            let Some((name, value)) = pair.split_once('=') else {
                continue;
            };
            let (name, value) = (name.trim(), value.trim());
            let position = self.cookies.iter().position(|(known, _)| known == name);
            if value.is_empty() || NO_AGE.is_match(cookie.as_ref()).unwrap_or(false) {
                self.cookies.retain(|(known, _)| known != name);
            } else if let Some(position) = position {
                self.cookies[position].1 = value.into();
            } else {
                self.cookies.push((name.into(), value.into()));
            }
        }
        let location = response
            .headers()
            .get("location")
            .and_then(|location| location.to_str().ok())
            .map(String::from);
        Ok(Page {
            url,
            status,
            location,
            body: response.text().await.map_err(|error| error.without_uri())?,
        })
    }

    async fn request_tokens(&mut self, cx: &GateContext, payload: &[(&str, &str)]) -> Result<()> {
        let mut payload = payload.to_vec();
        payload.push(("client_id", CLIENT_ID));
        let url = Url::parse(&format!("{}{OIDC_PATH}/token", self.issuer))?;
        let page = self.identity_request(cx, url, Some(encode(&payload))).await?;
        let tokens: Value = serde_json::from_str(&page.body).unwrap_or_default();
        let access = js_string(&tokens["access_token"]);
        if access.is_empty() {
            self.access_token = None;
            bail!(EXPIRED);
        }
        self.access_token = Some(access);
        let refresh = js_string(&tokens["refresh_token"]);
        if !refresh.is_empty() {
            self.refresh_token = refresh;
        }
        let lifetime = parse_vnd(&js_string(&tokens["expires_in"]))
            .filter(|seconds| (1..=86_400 * 365).contains(seconds));
        self.expires_at = Utc::now() + chrono::Duration::seconds(lifetime.unwrap_or(300));
        Ok(())
    }

    async fn api_get(&mut self, cx: &GateContext, path: &str) -> Result<Value> {
        let response = self.api_request(cx, path, false).await?;
        // Only the owner can log in again, so a refused token is renewed once before that.
        let response = match response.status().as_u16() {
            401 => self.api_request(cx, path, true).await?,
            _ => response,
        };
        match response.status().as_u16() {
            200 => Ok(serde_json::from_slice(&response.bytes().await?).unwrap_or_default()),
            401 => {
                self.access_token = None;
                bail!(EXPIRED)
            }
            status if status >= 500 => bail!("Request failed with status code {status}"),
            status => bail!("OCB returned HTTP {status}"),
        }
    }

    async fn api_request(&mut self, cx: &GateContext, path: &str, renew: bool) -> Result<wreq::Response> {
        // Refresh ahead of expiry, so a scan never starts with a dying token.
        if renew || Utc::now() > self.expires_at - chrono::Duration::seconds(30) {
            let refresh = self.refresh_token.clone();
            self.request_tokens(
                cx,
                &[("grant_type", "refresh_token"), ("refresh_token", &refresh)],
            )
            .await?;
        }
        let token = self.access_token.as_deref().context(EXPIRED)?;
        Ok(http::client(cx.proxy.as_ref())?
            .get(format!("{}/api/{path}", self.origin))
            .header("Accept", "application/json")
            .header("User-Agent", USER_AGENT)
            .header("Authorization", format!("Bearer {token}"))
            .send()
            .await?)
    }

    fn map_transaction(&self, item: &Value, account: &str) -> Option<Payment> {
        let either = |first: &str, second: &str| match js_string(&item[first]) {
            text if text.is_empty() => js_string(&item[second]),
            text => text,
        };
        let money = &item["transactionAmountCurrency"];
        let amount = parse_vnd(&js_string(&money["amount"])).filter(|amount| *amount > 0)?;
        let reference = either("id", "reference");
        let arrangement = js_string(&item["arrangementId"]);
        if item["creditDebitIndicator"] != "CRDT"
            || money["currencyCode"] != "VND"
            || reference.is_empty()
            || (!arrangement.is_empty() && Some(&arrangement) != self.arrangement_id.as_ref())
        {
            return None;
        }
        Some(Payment {
            transaction_id: format!("ocb-{reference}"),
            amount,
            content: js_string(&item["description"]),
            date: bank_date(
                [&item["creationTime"], &item["bookingDate"], &Value::Null],
                vn_now(),
            )?,
            gate: GateType::Ocb,
            account_receiver: account.into(),
        })
    }
}

#[async_trait]
impl Bank for Ocb {
    fn has_session(&self) -> bool {
        self.access_token.is_some()
    }

    async fn login(&mut self, cx: &GateContext, owner: &Owner) -> Result<()> {
        self.cookies.clear();
        let verifier = random_token(32)?;
        let state = random_token(24)?;
        let redirect = format!("{}{REDIRECT_PATH}", self.origin);
        let query = encode(&[
            ("response_type", "code"),
            ("client_id", CLIENT_ID),
            ("redirect_uri", &redirect),
            ("scope", "openid"),
            ("state", &state),
            ("nonce", &random_token(24)?),
            (
                "code_challenge",
                &URL_SAFE_NO_PAD.encode(Sha256::digest(&verifier)),
            ),
            ("code_challenge_method", "S256"),
            ("ui_locales", "vi"),
        ]);
        let url = Url::parse(&format!("{}{OIDC_PATH}/auth?{query}", self.issuer))?;
        let mut page = self.identity_request(cx, url, None).await?;
        let mut password_sent = false;
        let mut otp_attempts = 0;

        for _ in 0..MAX_LOGIN_STEPS {
            if let Some(location) = &page.location {
                let next = page.url.join(location)?;
                if next.origin().ascii_serialization() == self.origin && next.path() == REDIRECT_PATH {
                    let param = |name: &str| {
                        let mut pairs = next.query_pairs();
                        pairs
                            .find(|(key, _)| key == name)
                            .map(|(_, value)| value.into_owned())
                    };
                    let code = param("code").filter(|code| !code.is_empty());
                    let (Some(code), true) = (code, param("state").as_ref() == Some(&state)) else {
                        bail!("OCB returned an invalid login result");
                    };
                    return self
                        .request_tokens(
                            cx,
                            &[
                                ("grant_type", "authorization_code"),
                                ("code", &code),
                                ("redirect_uri", &redirect),
                                ("code_verifier", &verifier),
                            ],
                        )
                        .await;
                }
                page = self.identity_request(cx, next, None).await?;
                continue;
            }

            if let Some(status) = page.poll() {
                let action = js_string(&status["actionUrl"]);
                if status["status"] != "CONFIRMED" || action.is_empty() {
                    bail!("The OCB login request was rejected or has expired");
                }
                let target = page.url.join(&action)?;
                let body = "oob-authn-action=confirmation-continue".to_string();
                page = self.identity_request(cx, target, Some(body)).await?;
                continue;
            }

            let Some(mut form) = LoginForm::parse(&page.body, &page.url)? else {
                bail!("Unexpected OCB login page (HTTP {})", page.status);
            };
            let username = form.field(|name| name.to_lowercase().contains("username"));
            let password = form.field(|name| name.to_lowercase().contains("password"));
            let otp = form.field(|name| OTP_FIELD.is_match(name).unwrap_or(false));

            if username.is_some() || password.is_some() {
                if password_sent {
                    return Err(refused(
                        "OCB refused the login: wrong username or password".into(),
                    ));
                }
                password_sent = password.is_some();
                if let Some(name) = username {
                    form.set(&name, cx.config.login_id.as_deref().unwrap_or_default());
                }
                if let Some(name) = password {
                    form.set(&name, cx.config.password.as_deref().unwrap_or_default());
                }
                form.set("threatMetrixBrowserType", "DESKTOP_BROWSER");
                let body = form.encoded();
                page = self.identity_request(cx, form.url, Some(body)).await?;
            } else if let Some(name) = otp {
                otp_attempts += 1;
                if otp_attempts > 3 {
                    bail!("Wrong OCB OTP 3 times");
                }
                let code = owner
                    .ask(ChallengeKind::Otp, "Enter the OTP to log in to OCB OMNI", None)
                    .await?;
                form.set(&name, &code);
                let body = form.encoded();
                page = self.identity_request(cx, form.url, Some(body)).await?;
            } else {
                // The stock Backbase page and OCB's own page poll with different bodies.
                let body = if page.body.contains("bb-check-device-continue-form") {
                    "oob-authn-action=confirmation-poll"
                } else {
                    "responseType=system-poll"
                };
                let approval = owner.approval("Open the OCB OMNI app and approve the login");
                loop {
                    page = self
                        .identity_request(cx, form.url.clone(), Some(body.into()))
                        .await?;
                    let Some(status) = page.poll().filter(|poll| poll["status"] == "PENDING") else {
                        break;
                    };
                    let action = js_string(&status["actionUrl"]);
                    if !action.is_empty() {
                        form.url = page.url.join(&action)?;
                    }
                    approval.wait().await?;
                }
                owner.clear();
            }
        }
        bail!("The OCB login took too many steps, try again")
    }

    async fn history(&mut self, cx: &GateContext) -> Result<Vec<Payment>> {
        if !self.has_session() {
            bail!(LOGIN_REQUIRED);
        }
        if self.arrangement_id.is_none() {
            let summary = self
                .api_get(cx, "arrangement-manager/client-api/v2/productsummary")
                .await?;
            let id = find_arrangement(&summary, &cx.config.account)
                .context("This account number was not found in OCB OMNI")?;
            self.arrangement_id = Some(id);
        }
        let now = vn_now();
        let day = |offset: i64| {
            let date = now + chrono::Duration::days(offset);
            date.format("%Y-%m-%d").to_string()
        };
        let query = encode(&[
            (
                "bookingDateGreaterThan",
                day(-i64::from(cx.config.get_transaction_day_limit)),
            ),
            ("bookingDateLessThan", day(1)),
            ("arrangementId", self.arrangement_id.clone().unwrap_or_default()),
            ("from", "0".into()),
            ("size", cx.config.get_transaction_count_limit.to_string()),
            ("orderBy", "bookingDate".into()),
            ("direction", "DESC".into()),
        ]);
        let data = self
            .api_get(
                cx,
                &format!("transaction-manager/client-api/v3/transactions?{query}"),
            )
            .await?;
        let rows = data.as_array().or_else(|| data["items"].as_array());
        let rows = rows.context("OCB returned an invalid history")?;
        Ok(rows
            .iter()
            .filter_map(|item| self.map_transaction(item, &cx.config.account))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::golden;
    use serde_json::json;

    #[tokio::test]
    async fn behaves_like_node() {
        golden::replay("ocb", None, |base, _| {
            Box::new(Ocb {
                origin: base.clone(),
                issuer: base,
                ..Ocb::new()
            })
        })
        .await;
    }

    #[tokio::test]
    async fn a_refused_token_is_renewed_before_the_owner_is_called() {
        use axum::{
            http::{HeaderMap, StatusCode},
            routing::{get, post},
            Json, Router,
        };
        use std::sync::atomic::{AtomicBool, Ordering};
        static DOWN: AtomicBool = AtomicBool::new(true);
        let (cx, _dir) = crate::browser::tests::context(GateType::Ocb);
        let history = |headers: HeaderMap| async move {
            let status = match headers["authorization"] == "Bearer new" {
                true => StatusCode::OK,
                false => StatusCode::UNAUTHORIZED,
            };
            (status, Json(json!([])))
        };
        let token = || async {
            let status = match DOWN.load(Ordering::SeqCst) {
                true => StatusCode::BAD_GATEWAY,
                false => StatusCode::OK,
            };
            (status, Json(json!({ "access_token": "new" })))
        };
        let bank = Router::new()
            .route(
                "/api/transaction-manager/client-api/v3/transactions",
                get(history),
            )
            .route(&format!("{OIDC_PATH}/token"), post(token));
        let base = crate::browser::tests::serve(bank).await;
        let mut bank = Ocb {
            origin: base.clone(),
            issuer: base,
            access_token: Some("revoked".into()),
            expires_at: Utc::now() + chrono::Duration::hours(1),
            arrangement_id: Some("1".into()),
            ..Ocb::new()
        };
        assert!(bank.history(&cx).await.is_err());
        assert!(bank.has_session(), "an outage does not end the session");
        DOWN.store(false, Ordering::SeqCst);
        assert!(bank.history(&cx).await.unwrap().is_empty());
    }

    #[test]
    fn finds_the_account_anywhere() {
        let summary = json!({ "a": [{ "id": "x", "BBAN": "1" }], "b": { "c": { "id": 7, "bban": "22" } } });
        assert_eq!(find_arrangement(&summary, "22").as_deref(), Some("7"));
        assert_eq!(find_arrangement(&summary, "3"), None);
        assert_eq!(find_arrangement(&json!({ "id": "x" }), ""), Some("x".into()));
    }
}
