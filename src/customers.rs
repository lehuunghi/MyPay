//! Operator directory and store-specific billing history.
use crate::{
    db::Db,
    types::{now, vn_now},
};
use rusqlite::params;
use serde_json::{json, Value};

impl Db {
    pub(crate) fn customers(&self, mut sites: Vec<Value>) -> anyhow::Result<Vec<Value>> {
        let db = self.connection.lock().unwrap();
        let today = vn_now().date_naive();
        let month = today.format("%Y-%m").to_string();
        let mut query=db.prepare_cached(
            "SELECT (SELECT plan FROM site_plans WHERE site=?1),
               EXISTS(SELECT 1 FROM merchant_access WHERE site=?1),
               EXISTS(SELECT 1 FROM merchant_totp WHERE site=?1 AND pending_until=0),
               (SELECT MAX(at) FROM site_activity WHERE site=?1 AND actor='merchant' AND action='login'),
               COUNT(*), COUNT(o.settled),
               COALESCE(SUM(CASE WHEN o.settled IS NOT NULL AND json_extract(o.snapshot,'$.payment.gate')<>'TEST'
                   THEN json_extract(o.snapshot,'$.payment.amount') ELSE 0 END),0),
               COUNT(CASE WHEN strftime('%Y-%m',json_extract(o.snapshot,'$.createdAt'),'+7 hours')=?2 THEN 1 END)
             FROM site_orders s JOIN checkout_orders o ON o.id=s.order_id WHERE s.site=?1")?;
        for site in &mut sites {
            let id = site["id"].as_str().unwrap();
            let (raw,mut stats)=query.query_row(params![id,month],|r|Ok((r.get::<_,Option<String>>(0)?,json!({
                "login":r.get::<_,bool>(1)?,"twoFactor":r.get::<_,bool>(2)?,"lastLogin":r.get::<_,Option<i64>>(3)?,
                "orders":r.get::<_,i64>(4)?,"paid":r.get::<_,i64>(5)?,"revenue":r.get::<_,i64>(6)?,"used":r.get::<_,i64>(7)?
            }))))?;
            let plan: Value = serde_json::from_str(raw.as_deref().unwrap_or("{}"))?;
            let until = plan["validUntil"]
                .as_str()
                .map(|day| day.parse::<chrono::NaiveDate>())
                .transpose()?;
            stats["daysLeft"] = json!(until.map(|d| (d - today).num_days()));
            stats["validUntil"] = plan["validUntil"].clone();
            stats["monthlyLimit"] = plan["monthlyLimit"].clone();
            stats["plan"] = plan["name"].clone();
            site["stats"] = stats;
        }
        Ok(sites)
    }

    pub(crate) fn renewals(&self, site: &str) -> anyhow::Result<Vec<Value>> {
        let db = self.connection.lock().unwrap();
        let mut stmt=db.prepare(
            "SELECT o.code,json_extract(o.snapshot,'$.createdAt'),json_extract(o.snapshot,'$.amount'),
              json_extract(o.snapshot,'$.target.type')='TEST',r.applied_until,
              CASE WHEN r.applied_until IS NOT NULL THEN 'renewed'
                WHEN o.settled IS NOT NULL AND json_extract(o.snapshot,'$.payment.gate')='TEST' THEN 'test'
                WHEN EXISTS(SELECT 1 FROM payment_reviews v WHERE v.order_id=o.id AND decision IS NULL) THEN 'review'
                WHEN o.expires<=?2 THEN 'expired' ELSE 'pending' END,
              json_extract(o.snapshot,'$.payment.date')
             FROM renewal_orders r JOIN checkout_orders o ON r.order_id=o.id
             WHERE r.site=?1 ORDER BY o.rowid DESC LIMIT 50")?;
        let rows = stmt.query_map(params![site, now().timestamp_millis()], |r| {
            Ok(json!({
                "code":r.get::<_,String>(0)?,"created":r.get::<_,String>(1)?,"amount":r.get::<_,i64>(2)?,
                "test":r.get::<_,bool>(3)?,"appliedUntil":r.get::<_,Option<String>>(4)?,
                "status":r.get::<_,String>(5)?,"paidAt":r.get::<_,Option<String>>(6)?
            }))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Template {
    id: Option<i64>,
    name: String,
    monthly_limit: Option<u32>,
    price: i64,
    days: u32,
}
impl Db {
    pub(crate) fn templates(&self) -> crate::error::Result<Vec<Value>> {
        let db = self.connection.lock().unwrap();
        let mut stmt = db.prepare(
            "SELECT id,name,monthly_limit,price,days FROM plan_templates ORDER BY name COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(json!({"id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,
            "monthlyLimit":r.get::<_,Option<u32>>(2)?,"price":r.get::<_,i64>(3)?,"days":r.get::<_,u32>(4)?}))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
    pub(crate) fn save_template(&self, template: Template) -> crate::error::Result<()> {
        use crate::error::AppError;
        let Template {
            id,
            name,
            monthly_limit,
            price,
            days,
        } = template;
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > 60
            || monthly_limit == Some(0)
            || !(2000..=9_999_999_999_999).contains(&price)
            || !(1..=366).contains(&days)
        {
            return Err(AppError::bad_request(
                "Check template name, price, duration and monthly limit",
            ));
        }
        let db = self.connection.lock().unwrap();
        let count = if let Some(id) = id {
            db.execute(
                "UPDATE OR IGNORE plan_templates SET name=?,monthly_limit=?,price=?,days=? WHERE id=?",
                params![name, monthly_limit, price, days, id],
            )?
        } else {
            db.execute(
                "INSERT OR IGNORE INTO plan_templates(name,monthly_limit,price,days) VALUES(?,?,?,?)",
                params![name, monthly_limit, price, days],
            )?
        };
        if count != 1 {
            return Err(AppError::conflict(
                "Template name already exists or template was removed",
            ));
        }
        Ok(())
    }
    pub(crate) fn remove_template(&self, id: i64) -> crate::error::Result<()> {
        if self
            .connection
            .lock()
            .unwrap()
            .execute("DELETE FROM plan_templates WHERE id=?", [id])?
            == 0
        {
            return Err(crate::error::AppError::not_found("Template not found"));
        }
        Ok(())
    }
}
