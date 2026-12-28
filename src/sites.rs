//! Operator-managed storefronts. Only the API key digest is retained.
use crate::db::Db;
use crate::error::{AppError, Result};
use crate::payment_config::PaymentConfig;
use crate::settings::{random_hex, same_secret};
use crate::types::{now, PaymentTarget};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Site {
    pub name: String,
    pub title: String,
    owner: String,
    pub logo: String,
    pub enabled: bool,
    limit: u32,
    gateways: Vec<PaymentTarget>,
    digest: String,
    pub webhook: String,
    pub token: String,
    pub signing_key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Input {
    title: String,
    owner: String,
    gateways: Vec<String>,
    #[serde(default)]
    logo: String,
    #[serde(default)]
    webhook: String,
    limit: u32,
}

impl Site {
    pub fn allows(&self, target: &PaymentTarget) -> bool {
        self.gateways.iter().any(|g| {
            g.gateway_name == target.gateway_name
                && g.gate_type == target.gate_type
                && g.account_no == target.account_no
                && g.bank_id == target.bank_id
        })
    }
    pub fn active_target(&self, order: &PaymentTarget, targets: &[PaymentTarget]) -> bool {
        self.allows(order)
            && targets.iter().any(|t| {
                t.gateway_name == order.gateway_name
                    && t.account_no == order.account_no
                    && t.bank_id == order.bank_id
                    && t.gate_type == order.gate_type
            })
    }
    fn info(&self) -> Value {
        json!({"id":self.name,"title":self.title,"owner":self.owner,"limit":self.limit,
        "enabled":self.enabled,"gateways":self.gateways.iter().map(|g|&g.gateway_name).collect::<Vec<_>>(),
        "webhook":self.webhook,"logo":self.logo})
    }
    fn validate(&self) -> Result<()> {
        if self.title.trim().is_empty()
            || self.title.chars().count() > 80
            || self.owner.trim().is_empty()
            || self.owner.chars().count() > 120
            || self.gateways.is_empty()
            || !(1..=600).contains(&self.limit)
            || self.name.len() != 32
            || !self.name.bytes().all(|c| c.is_ascii_hexdigit())
            || self.digest.len() != 64
            || self.token.len() < 32
            || self.signing_key.len() < 32
        {
            return Err(AppError::bad_request(
                "Check the site name, owner, gateway and request limit",
            ));
        }
        if !self.logo.is_empty() {
            use base64::Engine;
            let invalid = || AppError::bad_request("Choose a PNG or JPEG logo up to 48 KB");
            let content = self
                .logo
                .strip_prefix("data:image/png;base64,")
                .or_else(|| self.logo.strip_prefix("data:image/jpeg;base64,"))
                .ok_or_else(invalid)?;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(content)
                .map_err(|_| invalid())?;
            if bytes.len() > 49152
                || !matches!(
                    image::guess_format(&bytes),
                    Ok(image::ImageFormat::Png | image::ImageFormat::Jpeg)
                )
            {
                return Err(invalid());
            }
        }
        if !self.webhook.is_empty()
            && (self.webhook.contains(|c: char| c.is_whitespace() || c == '\\')
                || !url::Url::parse(&self.webhook).is_ok_and(|u| {
                    u.scheme() == "https"
                        && u.host_str().is_some()
                        && u.username().is_empty()
                        && u.password().is_none()
                        && u.fragment().is_none()
                }))
        {
            return Err(AppError::bad_request(
                "Use an HTTPS webhook URL without credentials",
            ));
        }
        Ok(())
    }
}

pub(crate) struct Sites {
    config: PaymentConfig,
    db: Arc<Db>,
    items: RwLock<Vec<Site>>,
    rates: Mutex<HashMap<String, (Instant, u32)>>,
    edit: tokio::sync::Mutex<()>,
}
impl Sites {
    pub fn load(config: PaymentConfig, db: Arc<Db>) -> Result<Self> {
        let items: Vec<Site> = config.typed_section("sites")?;
        let mut keys = std::collections::HashSet::new();
        for s in &items {
            s.validate()?;
            if !keys.insert(&s.digest) {
                return Err(AppError::internal("Duplicate site credentials"));
            }
        }
        Ok(Self {
            config,
            db,
            items: RwLock::new(items),
            rates: Mutex::default(),
            edit: Default::default(),
        })
    }
    pub fn list(&self) -> Vec<Value> {
        self.items.read().unwrap().iter().map(Site::info).collect()
    }
    pub fn get(&self, id: &str) -> Result<Site> {
        self.items
            .read()
            .unwrap()
            .iter()
            .find(|s| s.name == id)
            .cloned()
            .ok_or_else(|| AppError::not_found("Site not found"))
    }
    pub fn authorize(&self, key: &str) -> Result<Site> {
        let hash = hex::encode(Sha256::digest(key.as_bytes()));
        let site = self
            .items
            .read()
            .unwrap()
            .iter()
            .find(|s| s.enabled && same_secret(&hash, &s.digest))
            .cloned()
            .ok_or_else(|| AppError::unauthorized("Invalid API token"))?;
        self.check_rate(&site)?;
        Ok(site)
    }
    pub fn check_rate(&self, site: &Site) -> Result<()> {
        let mut rates = self.rates.lock().unwrap();
        let bucket = rates.entry(site.name.clone()).or_insert((Instant::now(), 0));
        if bucket.0.elapsed() >= Duration::from_secs(60) {
            *bucket = (Instant::now(), 0);
        }
        if bucket.1 >= site.limit {
            return Err(AppError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "Site request limit reached",
            ));
        }
        bucket.1 += 1;
        Ok(())
    }
    async fn save(&self, site: Site, actor: &str, action: &str, key: Option<String>) -> Result<Value> {
        site.validate()?;
        let serde_norway::Value::Mapping(value) =
            serde_norway::to_value(&site).map_err(anyhow::Error::from)?
        else {
            return Err(AppError::internal("Cannot store site"));
        };
        self.config.set("sites", &site.name, Some(value)).await?;
        let mut answer = site.info();
        if let Some(key) = key {
            answer["apiKey"] = json!(key);
            answer["webhookToken"] = json!(site.token);
            answer["signingKey"] = json!(site.signing_key);
        }
        let name = site.name.clone();
        {
            let mut items = self.items.write().unwrap();
            items.retain(|s| s.name != name);
            items.push(site);
        }
        self.db.activity(&name, actor, action)?;
        Ok(answer)
    }
    pub async fn create(&self, input: Input, targets: &[PaymentTarget], actor: &str) -> Result<Value> {
        let _lock = self.edit.lock().await;
        let gateways = input
            .gateways
            .iter()
            .map(|n| {
                targets
                    .iter()
                    .find(|g| &g.gateway_name == n)
                    .cloned()
                    .ok_or_else(|| AppError::bad_request("Invalid receiving account"))
            })
            .collect::<Result<Vec<_>>>()?;
        let key = format!("mp_{}", random_hex(32));
        let site = Site {
            name: random_hex(16),
            title: input.title.trim().into(),
            owner: input.owner.trim().into(),
            gateways,
            limit: input.limit,
            webhook: input.webhook.trim().into(),
            logo: input.logo,
            enabled: true,
            digest: hex::encode(Sha256::digest(key.as_bytes())),
            token: random_hex(32),
            signing_key: random_hex(32),
        };
        self.save(site, actor, "created", Some(key)).await
    }
    pub async fn profile(&self, id: &str, input: Value, actor: &str) -> Result<Value> {
        let _lock = self.edit.lock().await;
        let mut site = self.get(id)?;
        site.title = input["title"].as_str().unwrap_or_default().trim().to_owned();
        site.owner = input["owner"].as_str().unwrap_or_default().trim().to_owned();
        site.limit = input["limit"]
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or_default();
        self.save(site, actor, "profile", None).await
    }

    pub async fn change(&self, id: &str, action: &str, actor: &str) -> Result<Value> {
        let _lock = self.edit.lock().await;
        let mut site = self.get(id)?;
        let mut key = None;
        match action {
            "owner-login" | "owner-revoke" | "owner-reset-2fa" => {
                let mut db = self.db.connection.lock().unwrap();
                let tx = db.transaction()?;
                let mut result = json!({"id":id});
                tx.execute("DELETE FROM merchant_access WHERE site=?", [id])?;
                if action == "owner-reset-2fa" {
                    tx.execute("DELETE FROM merchant_totp WHERE site=?", [id])?;
                } else {
                    tx.execute("DELETE FROM merchant_totp WHERE site=? AND pending_until>0", [id])?;
                }
                if action == "owner-login" {
                    if !site.enabled {
                        return Err(AppError::conflict("Website disabled"));
                    }
                    let password = format!("store_{}", random_hex(32));
                    tx.execute(
                        "INSERT INTO merchant_access(site,credential) VALUES(?,?)",
                        rusqlite::params![id, hex::encode(Sha256::digest(password.as_bytes()))],
                    )?;
                    result["password"] = json!(password);
                }
                tx.execute(
                    "INSERT INTO site_activity(site,actor,action,at) VALUES(?,?,?,?)",
                    rusqlite::params![id, actor, action, now().timestamp_millis()],
                )?;
                tx.commit()?;
                return Ok(result);
            }
            "enable" => {
                if !site.enabled {
                    self.db.connection.lock().unwrap().execute(
                        "UPDATE merchant_access SET session=NULL,expires=0 WHERE site=?",
                        [id],
                    )?;
                }
                site.enabled = true;
            }
            "disable" => site.enabled = false,
            "rotate" => {
                let value = format!("mp_{}", random_hex(32));
                site.digest = hex::encode(Sha256::digest(value.as_bytes()));
                site.token = random_hex(32);
                site.signing_key = random_hex(32);
                key = Some(value);
            }
            _ => return Err(AppError::bad_request("Invalid site action")),
        }
        self.save(site, actor, action, key).await
    }
}

impl Db {
    pub(crate) fn activity(&self, site: &str, actor: &str, action: &str) -> anyhow::Result<()> {
        self.connection.lock().unwrap().execute(
            "INSERT INTO site_activity(site,actor,action,at) VALUES(?,?,?,?)",
            rusqlite::params![site, actor, action, now().timestamp_millis()],
        )?;
        Ok(())
    }
    pub(crate) fn site_summary(&self, site: &str) -> anyhow::Result<Value> {
        let conn = self.connection.lock().unwrap();
        let mut result=conn.query_row("SELECT COUNT(*),COUNT(o.settled),
          COALESCE(SUM(CASE WHEN json_extract(o.snapshot,'$.payment.gate')<>'TEST' THEN json_extract(o.snapshot,'$.payment.amount') ELSE 0 END),0)
          FROM site_orders s JOIN checkout_orders o ON o.id=s.order_id WHERE s.site=?",[site],|r|
          Ok(json!({"orders":r.get::<_,i64>(0)?,"paid":r.get::<_,i64>(1)?,"revenue":r.get::<_,i64>(2)?})))?;
        let mut stmt =
            conn.prepare("SELECT actor,action,at FROM site_activity WHERE site=? ORDER BY id DESC LIMIT 50")?;
        let events = stmt.query_map([site], |r| {
            Ok(json!({"actor":r.get::<_,String>(0)?,"action":r.get::<_,String>(1)?,"at":r.get::<_,i64>(2)?}))
        })?;
        result["activity"] = Value::Array(events.collect::<rusqlite::Result<_>>()?);
        Ok(result)
    }
    pub(crate) fn link_order(&self, link: &str) -> anyhow::Result<(String, String)> {
        use rusqlite::OptionalExtension;
        Ok(self
            .connection
            .lock()
            .unwrap()
            .query_row(
                "SELECT order_id,site FROM site_orders WHERE link=?",
                [link],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| AppError::not_found("Payment link not found"))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reused_gateway_name_does_not_grant_access_to_a_new_account() {
        let original = PaymentTarget {
            gateway_name: "bank".into(),
            gate_type: crate::types::GateType::Mbbank,
            bank_id: "mb".into(),
            bank_name: "MB".into(),
            account_no: "123".into(),
            account_name: "shop".into(),
        };
        let site = Site {
            name: "a".repeat(32),
            title: "a".into(),
            owner: "owner".into(),
            logo: String::new(),
            enabled: true,
            limit: 5,
            gateways: vec![original.clone()],
            digest: "a".repeat(64),
            webhook: String::new(),
            token: "a".repeat(32),
            signing_key: "b".repeat(32),
        };
        assert!(site.active_target(&original, std::slice::from_ref(&original)));
        let mut changed = original.clone();
        changed.account_no = "456".into();
        assert!(!site.allows(&changed));
        assert!(!site.active_target(&original, &[changed]));
        assert!(!site.active_target(&original, &[]));
    }
}
