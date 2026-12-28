use super::Web;
use crate::error::{AppError, Result};
use crate::gates::config::{GateConfig, DEFAULT_VCB_USER_AGENT};
use crate::gates::device::DeviceState;
use crate::gates::login::LoginState;
use crate::gates::manager::{GateState, GateStatus};
use crate::gates::simulator;
use crate::settings::ScanSettings;
use crate::types::{js_string, vn_day_start, vn_now, GateType, Payment};
use chrono::{NaiveDate, TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use serde_norway::{Mapping, Value as Yaml};

/// A bank as the dashboard shows it: no password, no full login id.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bank {
    name: String,
    #[serde(rename = "type")]
    gate_type: GateType,
    enabled: bool,
    account: String,
    account_name: String,
    bank_id: String,
    masked_login_id: String,
    device_id_configured: bool,
    /// Shown in full: it is not a credential.
    user_agent: String,
    password_configured: bool,
    /// The owner logs in with the "Connect" button.
    needs_owner: bool,
    status: GateStatus,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct BankInput {
    name: Option<String>,
    #[serde(rename = "type")]
    gate_type: Option<String>,
    enabled: Option<bool>,
    login_id: Option<String>,
    password: Option<String>,
    account: Option<String>,
    account_name: Option<String>,
    bank_id: Option<String>,
    device_id: Option<String>,
    user_agent: Option<String>,
    /// Take both from this window of `DeviceFinder` instead.
    device_from_window: Option<String>,
}

impl Web {
    pub fn settings(&self) -> Value {
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "scan": self.app.gates.scan_settings(),
            "simulator": self.app.gates.is_simulator_on(),
        })
    }

    pub async fn save_scan_settings(&self, scan: ScanSettings) -> Result<Value> {
        scan.check().map_err(AppError::bad_request)?;
        let entry = serde_norway::to_value(scan)
            .ok()
            .and_then(|entry| entry.as_mapping().cloned())
            .ok_or_else(|| AppError::internal("Could not store the settings"))?;
        // Two at once could leave the file and the running scans different.
        let _guard = self.editing_banks.lock().await;
        self.app.config.set("settings", "scan", Some(entry)).await?;
        self.app.gates.set_scan_settings(scan);
        Ok(self.settings())
    }

    pub async fn save_simulator(&self, body: &Value) -> Result<Value> {
        let on = super::enabled(body)?;
        let _guard = self.editing_banks.lock().await;
        if on && self.app.config.gateway(simulator::NAME)?.is_some() {
            return Err(AppError::conflict(
                "One of your banks is named test_bank, so the simulator cannot be turned on",
            ));
        }
        let entry = Mapping::from_iter([("enabled".into(), on.into())]);
        self.app.config.set("settings", "simulator", Some(entry)).await?;
        self.app.gates.set_simulator(on)?;
        Ok(self.settings())
    }

    /// Opens the login page of a bank to find the id of a browser it trusts.
    pub fn find_device(&self, body: &Value) -> Result<DeviceState> {
        let gate_type = body["type"].as_str().and_then(admin_type);
        self.app.devices.start(gate_type.ok_or_else(unsupported)?)
    }

    pub(super) fn health(&self) -> Result<Value> {
        let db = &self.app.db;
        let conn = db.connection.lock().unwrap();
        let now = crate::types::now().timestamp_millis();
        let (waiting, failed, delayed, open, reviews): (i64, i64, i64, i64, i64) = conn.query_row(
            "SELECT (SELECT COUNT(*) FROM jobs WHERE state='waiting'),
             (SELECT COUNT(*) FROM jobs WHERE state='failed'),
             (SELECT COUNT(*) FROM jobs WHERE state='waiting' AND due<?1 AND updated<?1),
             (SELECT COUNT(*) FROM checkout_orders WHERE settled IS NULL AND expires>?2),
             (SELECT COUNT(*) FROM payment_reviews WHERE decision IS NULL)",
            [now - 300000, now],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        let bytes: i64 = conn.query_row(
            "SELECT page_count*page_size FROM pragma_page_count(),pragma_page_size()",
            [],
            |r| r.get(0),
        )?;
        drop(conn);
        let backup = db.backup.lock().unwrap();
        Ok(
            json!({"uptimeSeconds":self.started.elapsed().as_secs(),"version":env!("CARGO_PKG_VERSION"),
            "databaseBytes":bytes,"backup":self.app.settings.backup_dir.as_ref().map(|_|&*backup),
            "waiting":waiting,"failed":failed,"delayed":delayed,"open":open,"reviews":reviews,
            "simulator":self.app.gates.is_simulator_on()}),
        )
    }

    pub fn overview(&self) -> Result<Value> {
        let banks = self.banks()?;
        let payments = self.app.payments.list();
        let today = vn_now().date_naive();
        let today = self.app.payments.totals(today, today)?;
        let in_state = |state| banks.iter().filter(|bank| bank.status.state == state).count();
        Ok(json!({
            "banks": {
                "total": banks.len(),
                "enabled": banks.iter().filter(|bank| bank.enabled).count(),
                // Reading the history of a bank that works takes a moment too.
                "ready": in_state(GateState::Ready) + in_state(GateState::Scanning),
                "errors": in_state(GateState::Error),
            },
            "transactions": {
                "total": self.app.payments.count()?,
                "today": today.iter().map(|hour| hour.count).sum::<i64>(),
                "todayAmount": today.iter().map(|hour| hour.amount).sum::<i64>(),
            },
            "recentTransactions": &payments[..payments.len().min(5)],
        }))
    }

    /// Read leniently, so a mistake in config.yml does not empty the dashboard.
    pub fn banks(&self) -> Result<Vec<Bank>> {
        let gateways = self.app.config.section("gateways")?;
        Ok(gateways
            .iter()
            .filter_map(|entry| {
                let entry = serde_json::to_value(entry).ok()?;
                let gate_type = admin_type(entry["type"].as_str()?)?;
                let text = |key: &str| js_string(&entry[key]);
                let filled = |key: &str| Some(text(key)).filter(|text| !text.is_empty());
                let name = text("name");
                Some(Bank {
                    enabled: text("enabled") != "false",
                    account: text("account"),
                    account_name: text("account_name"),
                    bank_id: filled("bank_id").unwrap_or_else(|| default_bank_id(gate_type)),
                    masked_login_id: mask(&text("login_id")),
                    device_id_configured: filled("device_id").is_some(),
                    user_agent: text("user_agent"),
                    password_configured: filled("password").is_some(),
                    needs_owner: self.app.gates.needs_owner(gate_type),
                    status: self.app.gates.status(&name),
                    gate_type,
                    name,
                })
            })
            .collect())
    }

    fn bank(&self, name: &str) -> Result<Bank> {
        let bank = self.banks()?.into_iter().find(|bank| bank.name == name);
        bank.ok_or_else(not_found)
    }

    pub async fn create_bank(&self, input: BankInput) -> Result<Bank> {
        let _guard = self.editing_banks.lock().await;
        let gate_type = input.gate_type.as_deref().and_then(admin_type);
        let gate_type = gate_type.ok_or_else(unsupported)?;
        let name = input.name.clone().unwrap_or_default();
        let allowed = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
        if !(3..=50).contains(&name.len()) || !name.chars().all(allowed) {
            return Err(AppError::bad_request(
                "Gateway name must be 3-50 letters, digits, hyphens or underscores",
            ));
        }
        if name.eq_ignore_ascii_case(simulator::NAME) {
            return Err(AppError::bad_request(
                "The name test_bank is reserved for the simulator",
            ));
        }
        // Windows and macOS keep the browser data of "VCB" and "vcb" in one folder.
        let mut names = self.banks()?.into_iter().map(|bank| bank.name);
        if self.app.config.gateway(&name)?.is_some() || names.any(|known| known.eq_ignore_ascii_case(&name)) {
            return Err(AppError::conflict("Gateway name already exists"));
        }
        let entry = serde_norway::from_str(
            "repeat_interval_in_sec: 10\nget_transaction_day_limit: 14\nget_transaction_count_limit: 100",
        );
        self.save_bank(&name, gate_type, input, entry.expect("valid YAML"))
            .await
    }

    /// Fields that are missing or blank keep their old value, unless it belongs to another bank.
    pub async fn update_bank(&self, name: &str, input: BankInput) -> Result<Bank> {
        let _guard = self.editing_banks.lock().await;
        let mut existing = self.existing_bank(name)?;
        let old_type = existing.get("type").and_then(Yaml::as_str).and_then(admin_type);
        let gate_type = match input.gate_type.as_deref().filter(|text| !text.is_empty()) {
            Some(gate_type) => admin_type(gate_type),
            None => old_type,
        };
        if gate_type != old_type {
            for secret in [
                "login_id",
                "password",
                "token",
                "device_id",
                "user_agent",
                "bank_id",
            ] {
                existing.shift_remove(secret);
            }
        }
        let gate_type = gate_type.ok_or_else(unsupported)?;
        self.save_bank(name, gate_type, input, existing).await
    }

    pub async fn toggle_bank(&self, name: &str, enabled: bool) -> Result<Bank> {
        let _guard = self.editing_banks.lock().await;
        let bank = self.bank(name)?;
        // Starting the gateway again would repeat a login that the bank has refused.
        if bank.enabled == enabled {
            return Ok(bank);
        }
        let mut entry = self.existing_bank(name)?;
        entry.insert("enabled".into(), enabled.into());
        self.store_bank(name, entry).await
    }

    fn existing_bank(&self, name: &str) -> Result<Mapping> {
        match self.app.config.gateway(name)? {
            Some(Yaml::Mapping(entry)) => Ok(entry),
            _ => Err(not_found()),
        }
    }

    async fn save_bank(
        &self,
        name: &str,
        gate_type: GateType,
        mut input: BankInput,
        mut entry: Mapping,
    ) -> Result<Bank> {
        let window = input.device_from_window.take();
        if let Some(window) = &window {
            let device = self.app.devices.found(window, gate_type)?;
            input.device_id = Some(device.id);
            // The bank ties the id to the browser it came from.
            input.user_agent = (gate_type == GateType::Vcbbank).then_some(device.user_agent);
        }
        let mut set = |key: &str, value: Option<String>| {
            if let Some(value) = value {
                entry.insert(key.into(), value.into());
            }
        };
        let filled = |value: Option<String>| {
            let value = value.map(|text| text.trim().to_owned());
            value.filter(|text| !text.is_empty())
        };
        set("type", Some(js_string(&json!(gate_type))));
        set("login_id", filled(input.login_id));
        set("password", input.password.filter(|text| !text.trim().is_empty()));
        set("account", filled(input.account));
        // The only field that can be emptied.
        set(
            "account_name",
            input.account_name.map(|text| text.trim().to_owned()),
        );
        set("bank_id", filled(input.bank_id));
        set("device_id", filled(input.device_id));
        set("user_agent", filled(input.user_agent));

        let is_blank = |key: &str, entry: &Mapping| {
            let value = entry.get(key);
            value.is_none_or(|value| value.is_null() || value.as_str() == Some(""))
        };
        if is_blank("bank_id", &entry) {
            entry.insert("bank_id".into(), default_bank_id(gate_type).into());
        }
        if gate_type == GateType::Vcbbank && is_blank("user_agent", &entry) {
            entry.insert("user_agent".into(), DEFAULT_VCB_USER_AGENT.into());
        }
        if let Some(enabled) = input.enabled {
            entry.insert("enabled".into(), enabled.into());
        }
        let bank = self.store_bank(name, entry).await?;
        if let Some(window) = window {
            self.app.devices.close(&window);
        }
        Ok(bank)
    }

    async fn store_bank(&self, name: &str, mut entry: Mapping) -> Result<Bank> {
        entry.insert("name".into(), name.into());
        let config = GateConfig::parse(Yaml::Mapping(entry.clone()))
            .map_err(|error| AppError::bad_request(error.message))?;
        self.app.config.set("gateways", name, Some(entry)).await?;
        self.app.gates.apply(config);
        self.bank(name)
    }

    pub fn answer_login(&self, name: &str, body: &Value) -> Result<LoginState> {
        let answer = body["value"].as_str().unwrap_or_default().trim();
        let valid = (1..=20).contains(&answer.len()) && answer.chars().all(|c| c.is_ascii_alphanumeric());
        let id = body["id"].as_str().filter(|_| valid);
        let id = id.ok_or_else(|| AppError::bad_request("The code may only contain letters and digits"))?;
        if !self.app.gates.answer_login(name, id, answer)? {
            return Err(AppError::conflict("The code has expired, enter the new one"));
        }
        self.app.gates.login_state(name)
    }

    /// Without `days`, everything that is stored is searched.
    pub fn transactions(
        &self,
        query: Option<&str>,
        gate: Option<&str>,
        limit: Option<f64>,
        days: Option<(NaiveDate, NaiveDate)>,
    ) -> Result<Vec<Payment>> {
        let query = query.unwrap_or_default().trim().to_lowercase();
        let limit = limit.filter(|limit| *limit != 0.0 && !limit.is_nan());
        let limit = limit.unwrap_or(200.0).clamp(1.0, 500.0) as usize;
        let gate = gate.filter(|gate| !gate.is_empty());
        let mut payments = match days {
            Some((first, last)) => {
                let end = vn_day_start(last) + TimeDelta::days(1);
                self.app.payments.between(vn_day_start(first)..end)?
            }
            // Enough for any limit, and always at hand.
            None if gate.is_none() && query.is_empty() => self.app.payments.list(),
            None => {
                let now = Utc::now();
                let half_a_year = TimeDelta::days(181);
                self.app.payments.between(now - half_a_year..now + half_a_year)?
            }
        };
        payments.retain(|payment| {
            gate.is_none_or(|gate| json!(payment.gate) == gate)
                && [
                    &payment.transaction_id,
                    &payment.content,
                    &payment.account_receiver,
                ]
                .iter()
                .any(|text| text.to_lowercase().contains(&query))
        });
        payments.truncate(limit);
        Ok(payments)
    }
}

fn admin_type(text: &str) -> Option<GateType> {
    let gate_type: GateType = serde_json::from_value(json!(text)).ok()?;
    gate_type.is_admin_managed().then_some(gate_type)
}

fn default_bank_id(gate_type: GateType) -> String {
    gate_type.bank().0.to_owned()
}

fn mask(login_id: &str) -> String {
    let chars: Vec<char> = login_id.chars().collect();
    match chars.len() {
        0 => String::new(),
        // The four letters below would be most of a short one.
        1..=7 => "***".into(),
        length => {
            let text = |part: &[char]| part.iter().collect::<String>();
            format!("{}***{}", text(&chars[..2]), text(&chars[length - 2..]))
        }
    }
}

fn not_found() -> AppError {
    AppError::not_found("Gateway not found")
}

fn unsupported() -> AppError {
    AppError::bad_request("Unsupported bank")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::gates::device::Device;
    use crate::settings::Settings;

    #[tokio::test]
    async fn a_device_id_is_saved_with_the_browser_it_belongs_to() {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("config.yml");
        std::fs::write(&config, "gateways: {}\n").unwrap();
        let mut settings = Settings::for_embedding(config);
        settings.gateway_auto_cron = false;
        settings.gateway_prelogin = false;
        let app = App::start(settings).unwrap();
        let web = Web {
            started: std::time::Instant::now(),
            auth: super::super::AdminAuth::new(app.settings.clone(), app.db.clone()).into(),
            app,
            login_slots: std::sync::Arc::new(tokio::sync::Semaphore::new(4)),
            manual_scans: Default::default(),
            editing_banks: Default::default(),
        };
        let found = Device {
            id: "id-from-the-window".into(),
            user_agent: "Browser of the window".into(),
        };
        let window = web.app.devices.find_for_test(GateType::Vcbbank, found);
        let bank = |name: &str, gate_type: &str, window: &str| -> BankInput {
            serde_json::from_value(json!({
                "name": name, "type": gate_type, "loginId": "0911111111", "password": "p",
                "account": "123", "enabled": false, "deviceId": "typed", "userAgent": "Typed",
                "deviceFromWindow": window,
            }))
            .unwrap()
        };
        // Neither another window nor another bank gets it.
        for (gate_type, window) in [("VCBBANK", "other"), ("TPBANK", &window[..])] {
            let refused = web.create_bank(bank("bank_1", gate_type, window)).await;
            assert_eq!(refused.err().unwrap().status, 400);
        }

        let saved = web.create_bank(bank("bank_1", "VCBBANK", &window)).await.unwrap();
        assert_eq!(saved.user_agent, "Browser of the window");
        assert!(!json!(saved).to_string().contains("id-from-the-window"));
        let entry = web.app.config.gateway("bank_1").unwrap().unwrap();
        assert_eq!(entry["device_id"], "id-from-the-window");
        assert_eq!(entry["user_agent"], "Browser of the window");
        // It is forgotten once a bank has it.
        let again = web.create_bank(bank("bank_2", "VCBBANK", &window)).await;
        assert_eq!(again.err().unwrap().status, 400);
    }
}
