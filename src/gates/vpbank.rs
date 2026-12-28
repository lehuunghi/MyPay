use super::{refused, Bank, GateContext};
use crate::http;
use crate::types::{js_string, parse_vn_strict, parse_vnd, readable, GateType, Payment};
use anyhow::{bail, Result};
use async_trait::async_trait;
use fancy_regex::Regex;
use percent_encoding::{utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;

const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.0.0 Safari/537.36";
/// What encodeURIComponent leaves alone, except ', which Node's URL encodes.
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'(')
    .remove(b')');
// An explicit "+" is required so money going out is never read as a payment.
static AMOUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\+\s*([0-9,]+)(?:\.0+)?\s*VND$").unwrap());

/// Reads VPBank NEO's balance-change sharing feed. login_id is the KeyShare
/// and password the PinShare, so the bank password is never needed and the
/// share can only read notifications.
pub struct VpBank {
    base: String,
    jwt: Option<String>,
}

impl VpBank {
    pub fn new() -> Self {
        Self {
            base: "https://neo.vpbank.com.vn".into(),
            jwt: None,
        }
    }

    async fn call(&self, cx: &GateContext, function: &str, params: &[(&str, &str)]) -> Result<Value> {
        let query: Vec<_> = params
            .iter()
            // OData string literal: a quote inside the value is doubled.
            .map(|(key, value)| {
                format!(
                    "{key}=%27{}%27",
                    utf8_percent_encode(&value.replace('\'', "''"), COMPONENT)
                )
            })
            .collect();
        let url = format!(
            "{}/cb/odata/ns/authenticationservice/{function}?{}",
            self.base,
            query.join("&")
        );
        let mut request = http::client(cx.proxy.as_ref())?
            .get(url)
            .header("Accept", "application/json")
            .header("User-Agent", USER_AGENT);
        if let Some(jwt) = &self.jwt {
            request = request.header("AuthKey", jwt);
        }
        // The URL holds the PIN.
        let response = request.send().await.map_err(|error| error.without_uri())?;
        let data: Value = http::check_status(response)?
            .json()
            .await
            .map_err(|error| error.without_uri())?;
        Ok(data["d"].clone())
    }

    async fn sign_in(&mut self, cx: &GateContext) -> Result<()> {
        self.jwt = None;
        let (key, pin) = credentials(cx);
        let params = [("KeyShare", key), ("PinShare", pin)];
        let share = self
            .call(cx, "ValidationNonSecureNotificationShare", &params)
            .await?;
        match share["Jwt"].as_str().filter(|jwt| !jwt.is_empty()) {
            Some(jwt) if share["Status"] == "1" => self.jwt = Some(jwt.into()),
            _ => {
                return Err(refused(
                    "VPBank refused the share code: check the KeyShare, the PIN and the sharing expiry"
                        .into(),
                ))
            }
        }
        Ok(())
    }

    async fn read_feed(&self, cx: &GateContext) -> Result<Vec<Payment>> {
        let (key, pin) = credentials(cx);
        let params = [
            ("KeyShare", key),
            ("PinShare", pin),
            ("AccountNumber", &cx.config.account),
        ];
        let feed = self.call(cx, "GetNonSecureNotificationShare", &params).await?;
        if !feed.is_object() {
            bail!("VPBank did not return any balance notification");
        }
        parse_feed(feed["Message"].as_str().unwrap_or_default(), &cx.config.account)
    }
}

fn credentials(cx: &GateContext) -> (&str, &str) {
    (
        cx.config.login_id.as_deref().unwrap_or_default(),
        cx.config.password.as_deref().unwrap_or_default(),
    )
}

/// The message is JSON: { group: ["VPB:26/01/2026 23:11|account|+1,000VND|balance|note"] }
fn parse_feed(message: &str, own_account: &str) -> Result<Vec<Payment>> {
    if message.is_empty() {
        return Ok(vec![]);
    }
    let groups: serde_json::Map<String, Value> = serde_json::from_str(message)?;
    Ok(groups
        .values()
        .flat_map(|group| group.as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .filter_map(|item| parse_item(item, own_account))
        .collect())
}

fn parse_item(item: &str, own_account: &str) -> Option<Payment> {
    let mut parts = item.splitn(5, '|');
    let time = parts.next()?.replacen("VPB:", "", 1);
    let account = parts.next()?.trim();
    let amount = AMOUNT.captures(parts.next()?.trim()).ok()??;
    let content = parts.nth(1).unwrap_or_default().trim();
    let is_number = !account.is_empty() && account.bytes().all(|byte| byte.is_ascii_digit());
    if is_number && account != own_account {
        return None;
    }
    let date = parse_vn_strict(time.trim(), "%d/%m/%Y %H:%M:%S")
        .or_else(|| parse_vn_strict(&format!("{}:00", time.trim()), "%d/%m/%Y %H:%M:%S"));
    Some(Payment {
        transaction_id: format!("vpbank-{}", hex::encode(Sha256::digest(item))),
        amount: parse_vnd(&js_string(&amount[1].into()))?,
        content: content.into(),
        date: readable(date)?,
        gate: GateType::Vpbank,
        account_receiver: own_account.into(),
    })
}

#[async_trait]
impl Bank for VpBank {
    async fn prepare(&mut self, cx: &GateContext) -> Result<()> {
        match self.jwt {
            Some(_) => Ok(()),
            None => self.sign_in(cx).await,
        }
    }

    async fn history(&mut self, cx: &GateContext) -> Result<Vec<Payment>> {
        let had_session = self.jwt.is_some();
        if !had_session {
            self.sign_in(cx).await?;
        }
        let first = self.read_feed(cx).await;
        if first.is_ok() {
            return first;
        }
        self.jwt = None;
        if !had_session {
            return first;
        }
        // The share token expires without a distinct code: renew it once.
        self.sign_in(cx).await?;
        self.read_feed(cx).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gates::golden;

    #[tokio::test]
    async fn behaves_like_node() {
        golden::replay("vpbank", None, |base, _| Box::new(VpBank { base, jwt: None })).await;
    }

    #[test]
    fn needs_a_plus_sign_and_whole_amounts() {
        let item = |amount: &str| parse_item(&format!("VPB:26/01/2026 23:11|1|{amount}|1VND|note"), "1");
        assert_eq!(item("+1,500,000VND").unwrap().amount, 1_500_000);
        for bad in [
            "1,000VND",
            "-1,000VND",
            "+,VND",
            "+VND",
            "+1,000",
            "++1,000VND",
            "+1,000.5VND",
            "+99999999999999999999VND",
        ] {
            assert!(item(bad).is_none(), "{bad}");
        }
        for bad in [
            "",
            "|",
            "VPB:26/01/2026 23:11",
            "VPB:26/01/2026 23:11|1",
            "||||||",
        ] {
            assert!(parse_item(bad, "1").is_none(), "{bad}");
        }
        assert!(parse_feed("", "1").unwrap().is_empty());
        assert!(parse_feed("not json", "1").is_err());
        assert!(parse_feed(r#"{"a":[1,null],"b":"x"}"#, "1").unwrap().is_empty());
    }

    #[tokio::test]
    async fn odd_answers_are_errors() {
        let router = axum::Router::new().fallback(|| async { axum::Json(serde_json::json!([])) });
        let base = crate::browser::tests::serve(router).await;
        let (cx, _dir) = crate::browser::tests::context(GateType::Vpbank);
        assert!(VpBank { base, jwt: None }.history(&cx).await.is_err());
    }
}
