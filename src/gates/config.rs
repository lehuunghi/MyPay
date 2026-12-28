use crate::error::{AppError, Result};
use crate::types::GateType;
use serde::{Deserialize, Deserializer, Serialize};
use serde_norway::Value;

pub const DEFAULT_VCB_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.7727.56 Safari/537.36";

/// One entry of `gateways` in config.yml.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateConfig {
    pub name: String,
    #[serde(rename = "type")]
    pub gate_type: GateType,
    #[serde(default = "yes", deserialize_with = "flag")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    #[serde(default)]
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bank_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_agent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<String>,
    #[serde(deserialize_with = "number")]
    pub repeat_interval_in_sec: f64,
    #[serde(default = "days", deserialize_with = "count")]
    pub get_transaction_day_limit: u32,
    #[serde(default = "rows", deserialize_with = "count")]
    pub get_transaction_count_limit: u32,
}

const TEXT_FIELDS: [&str; 9] = [
    "login_id",
    "password",
    "account",
    "account_name",
    "bank_id",
    "token",
    "device_id",
    "user_agent",
    "proxy",
];

// Hand-written so a log line can never show credentials.
impl std::fmt::Debug for GateConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "GateConfig({} {:?})", self.name, self.gate_type)
    }
}

impl GateConfig {
    /// Checks one config entry (a mapping that includes `name`).
    pub fn parse(entry: Value) -> Result<Self> {
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_string();
        let fail =
            |reason: String| AppError::internal(format!("Invalid gateway configuration {name}: {reason}"));
        // serde would quote the value, and an unquoted PIN is a number.
        for key in TEXT_FIELDS {
            if entry
                .get(key)
                .is_some_and(|value| !value.is_string() && !value.is_null())
            {
                return Err(fail(format!("\"{key}\" must be a string, put it in quotes")));
            }
        }
        let config: Self = serde_norway::from_value(entry).map_err(|error| fail(error.to_string()))?;
        config.check().map_err(fail)?;
        Ok(config)
    }

    fn check(&self) -> std::result::Result<(), String> {
        use GateType::*;
        let t = self.gate_type;
        if t == Test {
            return Err("type TEST is only available through SIMULATOR=true".into());
        }
        let filled = |key: &str, value: &Option<String>, required: bool| match value {
            None if required => Err(format!("missing \"{key}\"")),
            Some(text) if text.is_empty() => Err(format!("\"{key}\" must not be empty")),
            _ => Ok(()),
        };
        let needs_login = t != Techcombank;
        filled("name", &Some(self.name.clone()), true)?;
        filled("account", &Some(self.account.clone()), true)?;
        filled("login_id", &self.login_id, needs_login)?;
        filled("password", &self.password, needs_login)?;
        filled("device_id", &self.device_id, matches!(t, Vcbbank | Tpbank))?;
        filled("token", &self.token, false)?;
        filled("proxy", &self.proxy, false)?;
        for (key, value, max) in [
            ("user_agent", &self.user_agent, 500),
            ("account_name", &self.account_name, 50),
            ("bank_id", &self.bank_id, 20),
        ] {
            if value.as_ref().is_some_and(|text| text.chars().count() > max) {
                return Err(format!("\"{key}\" is longer than {max} characters"));
            }
        }
        if !(1.0..=120.0).contains(&self.repeat_interval_in_sec) {
            return Err("\"repeat_interval_in_sec\" must be from 1 to 120".into());
        }
        for (key, value) in [
            ("get_transaction_day_limit", self.get_transaction_day_limit),
            ("get_transaction_count_limit", self.get_transaction_count_limit),
        ] {
            if !(1..=100).contains(&value) {
                return Err(format!("\"{key}\" must be from 1 to 100"));
            }
        }
        Ok(())
    }

    pub fn login_id(&self) -> &str {
        self.login_id.as_deref().unwrap_or_default()
    }
    pub fn password(&self) -> &str {
        self.password.as_deref().unwrap_or_default()
    }
    pub fn device_id(&self) -> &str {
        self.device_id.as_deref().unwrap_or_default()
    }

    #[cfg(test)]
    pub fn for_test(gate_type: GateType) -> Self {
        Self {
            name: "gate_1".into(),
            gate_type,
            enabled: true,
            login_id: Some("user".into()),
            password: Some("pass".into()),
            account: "123456789".into(),
            account_name: None,
            bank_id: None,
            token: None,
            device_id: Some("device".into()),
            user_agent: None,
            proxy: None,
            repeat_interval_in_sec: 10.0,
            get_transaction_day_limit: 14,
            get_transaction_count_limit: 100,
        }
    }
}

fn yes() -> bool {
    true
}
fn days() -> u32 {
    14
}
fn rows() -> u32 {
    100
}

// config.yml is written by hand, so "30" is accepted where 30 is meant.
fn number<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    match Value::deserialize(d)? {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
    .ok_or_else(|| serde::de::Error::custom("expected a number"))
}
fn count<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<u32, D::Error> {
    let value = number(d)?;
    if value.fract() != 0.0 || !(0.0..=1e6).contains(&value) {
        return Err(serde::de::Error::custom("expected a whole number"));
    }
    Ok(value as u32)
}
fn flag<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<bool, D::Error> {
    match Value::deserialize(d)? {
        Value::Bool(value) => Ok(value),
        Value::String(text) if text == "true" => Ok(true),
        Value::String(text) if text == "false" => Ok(false),
        _ => Err(serde::de::Error::custom("expected true or false")),
    }
}
pub fn text_or_number<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::String(text) => Ok(text),
        Value::Number(number) => Ok(number.to_string()),
        _ => Err(serde::de::Error::custom("expected a string or a number")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(yaml: &str) -> Result<GateConfig> {
        GateConfig::parse(serde_norway::from_str(yaml).unwrap())
    }
    const VCB: &str = "{name: vcb_1, type: VCBBANK, login_id: a, password: b, device_id: c, account: '1', repeat_interval_in_sec: 10}";

    #[test]
    fn fills_defaults() {
        let config = parse(VCB).unwrap();
        assert!(config.enabled);
        assert_eq!(config.get_transaction_day_limit, 14);
        assert_eq!(config.get_transaction_count_limit, 100);
    }

    #[test]
    fn rejects_what_the_schema_rejected() {
        for (from, to) in [
            ("device_id: c, ", ""),
            ("login_id: a, ", ""),
            ("password: b", "password: ''"),
            ("VCBBANK", "TEST"),
            ("VCBBANK", "NOPE"),
            ("repeat_interval_in_sec: 10", "repeat_interval_in_sec: 121"),
            (
                "repeat_interval_in_sec: 10",
                "repeat_interval_in_sec: 10, typo: 1",
            ),
            ("account: '1'", "account: 1"),
            ("account: '1'", "account: '1', get_transaction_day_limit: 101"),
        ] {
            assert!(parse(&VCB.replace(from, to)).is_err(), "{to}");
        }
        assert!(parse("{name: t, type: TECHCOMBANK, account: x, repeat_interval_in_sec: '10'}").is_ok());
    }

    #[test]
    fn debug_hides_credentials() {
        assert!(!format!("{:?}", parse(VCB).unwrap()).contains("password"));
    }

    #[test]
    fn errors_never_show_an_unquoted_secret() {
        let error = parse(&VCB.replace("password: b", "password: 12345678"))
            .unwrap_err()
            .message;
        assert!(
            error.contains("\"password\"") && !error.contains("12345678"),
            "{error}"
        );
    }
}
