//! Per-site order allowances. All dates follow the Vietnamese calendar.
use crate::{
    db::Db,
    error::{AppError, Result},
    types::{now, vn_now},
};
use chrono::NaiveDate;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Plan {
    name: String,
    renewal_gateway: Option<String>,
    renewal_price: Option<i64>,
    renewal_days: Option<u32>,
    monthly_limit: Option<u32>,
    valid_until: Option<NaiveDate>,
}

fn read(conn: &Connection, id: &str) -> Result<Plan> {
    let raw: Option<String> = conn
        .query_row("SELECT plan FROM site_plans WHERE site=?", [id], |r| r.get(0))
        .optional()?;
    match raw {
        Some(text) => Ok(serde_json::from_str(&text).map_err(anyhow::Error::from)?),
        None => Ok(Plan::default()),
    }
}

fn usage(conn: &Connection, id: &str, today: NaiveDate) -> Result<i64> {
    let month = today.format("%Y-%m").to_string();
    Ok(conn.query_row("SELECT COUNT(*) FROM checkout_orders
        WHERE json_extract(snapshot,'$.siteId')=? AND strftime('%Y-%m',json_extract(snapshot,'$.createdAt'),'+7 hours')=?",
        params![id,month],|r|r.get(0))?)
}

pub(crate) fn check(conn: &Connection, id: &str, today: NaiveDate) -> Result<()> {
    let plan = read(conn, id)?;
    if plan.valid_until.is_some_and(|end| today > end) {
        return Err(AppError::conflict("Store plan expired"));
    }
    if let Some(cap) = plan.monthly_limit {
        if usage(conn, id, today)? >= i64::from(cap) {
            return Err(AppError::conflict("Monthly order limit reached"));
        }
    }
    Ok(())
}

impl Db {
    pub(crate) fn reminder(&self, id: &str, today: NaiveDate) -> Result<Option<NaiveDate>> {
        let db = self.connection.lock().unwrap();
        let Some(end) = read(&db, id)?.valid_until else {
            return Ok(None);
        };
        if !matches!((end - today).num_days(), 7 | 3 | 1 | 0) {
            return Ok(None);
        }
        let inserted = db.execute(
            "INSERT OR IGNORE INTO plan_reminders(site,until_day,sent_day) VALUES(?,?,?)",
            params![id, end.to_string(), today.to_string()],
        )?;
        Ok((inserted == 1).then_some(end))
    }
    pub(crate) fn still_due(&self, id: &str, end: NaiveDate) -> bool {
        read(&self.connection.lock().unwrap(), id).is_ok_and(|p| p.valid_until == Some(end))
    }
    pub(crate) fn plan(&self, id: &str) -> Result<Value> {
        let db = self.connection.lock().unwrap();
        let plan = read(&db, id)?;
        let today = vn_now().date_naive();
        let used = usage(&db, id, today)?;
        let revision: Option<String> = db
            .query_row("SELECT revision FROM renewal_offers WHERE site=?", [id], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(
            json!({"name":plan.name,"monthlyLimit":plan.monthly_limit,"validUntil":plan.valid_until,
            "renewalGateway":plan.renewal_gateway,"renewalPrice":plan.renewal_price,"renewalDays":plan.renewal_days,
            "revision":revision,"daysLeft":plan.valid_until.map(|end|(end-today).num_days()),"used":used,"expired":plan.valid_until.is_some_and(|end|today>end),
            "full":plan.monthly_limit.is_some_and(|cap|used>=i64::from(cap))}),
        )
    }
    pub(crate) fn set_plan(
        &self,
        id: &str,
        mut plan: Plan,
        actor: &str,
        targets: &[crate::types::PaymentTarget],
    ) -> Result<()> {
        plan.name = plan.name.trim().to_owned();
        if plan.name.is_empty()
            || plan.name.chars().count() > 60
            || plan.monthly_limit == Some(0)
            || plan
                .valid_until
                .is_some_and(|d| !(2000..=2999).contains(&chrono::Datelike::year(&d)))
        {
            return Err(AppError::bad_request("Invalid plan name, order limit or date"));
        }
        let mut db = self.connection.lock().unwrap();
        let tx = db.transaction()?;
        if pending(&tx, id)?.is_some() {
            return Err(AppError::conflict("Wait for the current renewal QR to expire"));
        }
        tx.execute("DELETE FROM renewal_offers WHERE site=?", [id])?;
        match (
            &plan.renewal_gateway,
            plan.renewal_price,
            plan.renewal_days,
            plan.valid_until,
        ) {
            (None, None, None, _) => {}
            (Some(name), Some(price @ 2000..=9_999_999_999_999), Some(days @ 1..=366), Some(_)) => {
                let target = targets
                    .iter()
                    .find(|t| &t.gateway_name == name)
                    .ok_or_else(|| AppError::bad_request("Invalid receiving account"))?;
                tx.execute(
                    "INSERT INTO renewal_offers(site,revision,price,days,target) VALUES(?,?,?,?,?)",
                    params![
                        id,
                        crate::settings::random_hex(16),
                        price,
                        days,
                        serde_json::to_string(target).map_err(anyhow::Error::from)?
                    ],
                )?;
            }
            _ => {
                return Err(AppError::bad_request(
                    "Choose an expiry date, renewal account, price and duration",
                ))
            }
        }
        let data = serde_json::to_string(&plan).map_err(anyhow::Error::from)?;
        tx.execute("INSERT INTO site_plans(site,plan) VALUES(?,?) ON CONFLICT(site) DO UPDATE SET plan=excluded.plan",params![id,data])?;
        tx.execute(
            "INSERT INTO site_activity(site,actor,action,at) VALUES(?,?,?,?)",
            params![id, actor, format!("plan {data}"), now().timestamp_millis()],
        )?;
        tx.commit()?;
        Ok(())
    }
}

pub(crate) struct Offer {
    pub site: String,
    pub revision: String,
    pub price: i64,
    pub target: crate::types::PaymentTarget,
}
impl Offer {
    pub fn matches(&self, t: &crate::types::PaymentTarget) -> bool {
        self.target.gateway_name == t.gateway_name
            && self.target.gate_type == t.gate_type
            && self.target.bank_id == t.bank_id
            && self.target.account_no == t.account_no
    }
    pub fn record(&self, db: &Connection, order: &str) -> Result<()> {
        if pending(db, &self.site)?.is_some()
            || db.execute(
                "INSERT INTO renewal_orders(order_id,site,revision)
            SELECT ?,site,revision FROM renewal_offers WHERE site=? AND revision=?",
                params![order, self.site, self.revision],
            )? != 1
        {
            return Err(AppError::conflict("Refresh the store plan before renewing"));
        }
        Ok(())
    }
}
fn pending(db: &Connection, id: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT o.id FROM renewal_orders r JOIN checkout_orders o ON r.order_id=o.id
        WHERE r.site=? AND o.expires>? AND o.settled IS NULL LIMIT 1",
            params![id, now().timestamp_millis()],
            |r| r.get(0),
        )
        .optional()?)
}
impl Db {
    pub(crate) fn offer(&self, id: &str, revision: &str) -> Result<(Offer, Option<String>)> {
        let db = self.connection.lock().unwrap();
        let (price, target): (i64, String) = db
            .query_row(
                "SELECT price,target FROM renewal_offers WHERE site=? AND revision=?",
                params![id, revision],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| AppError::conflict("Refresh the store plan before renewing"))?;
        Ok((
            Offer {
                site: id.to_owned(),
                revision: revision.to_owned(),
                price,
                target: serde_json::from_str(&target).map_err(anyhow::Error::from)?,
            },
            pending(&db, id)?,
        ))
    }
    pub(crate) fn renewal_status(&self, id: &str, order: &str) -> Result<Option<String>> {
        self.connection
            .lock()
            .unwrap()
            .query_row(
                "SELECT applied_until FROM renewal_orders WHERE site=? AND order_id=?",
                params![id, order],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| AppError::not_found("Renewal not found"))
    }
}
pub(crate) fn is_renewal(db: &Connection, order: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM renewal_orders WHERE order_id=?)",
        [order],
        |r| r.get(0),
    )?)
}
pub(crate) fn extend(db: &Connection, order: &str) -> Result<()> {
    let (id, days): (String, i64) = db.query_row(
        "SELECT r.site,f.days FROM renewal_orders r JOIN renewal_offers f
        ON f.site=r.site AND f.revision=r.revision WHERE r.order_id=? AND r.applied_until IS NULL",
        [order],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let mut plan = read(db, &id)?;
    let today = vn_now().date_naive();
    let end =
        plan.valid_until.unwrap_or(today).max(today.pred_opt().unwrap()) + chrono::TimeDelta::days(days);
    plan.valid_until = Some(end);
    db.execute(
        "UPDATE site_plans SET plan=? WHERE site=?",
        params![serde_json::to_string(&plan).map_err(anyhow::Error::from)?, id],
    )?;
    db.execute(
        "UPDATE renewal_orders SET applied_until=? WHERE order_id=?",
        params![end.to_string(), order],
    )?;
    db.execute(
        "UPDATE renewal_offers SET revision=? WHERE site=?",
        params![crate::settings::random_hex(16), id],
    )?;
    db.execute(
        "INSERT INTO site_activity(site,actor,action,at) VALUES(?,'system',?,?)",
        params![id, format!("renewed through {end}"), now().timestamp_millis()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usage_rolls_over_at_vietnam_midnight() {
        let db = Db::in_memory().unwrap();
        let conn = db.connection.lock().unwrap();
        for (id, at) in [
            ("a", "2026-12-31T16:59:59.999Z"),
            ("b", "2026-12-31T17:00:00.000Z"),
        ] {
            conn.execute(
                "INSERT INTO checkout_orders(id,code,expires,snapshot) VALUES(?1,?1,0,?2)",
                params![id, json!({"siteId":"shop","createdAt":at}).to_string()],
            )
            .unwrap();
        }
        for day in ["2026-12-31", "2027-01-01"] {
            assert_eq!(usage(&conn, "shop", day.parse().unwrap()).unwrap(), 1);
        }
    }
}
