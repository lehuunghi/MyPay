//! Durable HTTP checkout orders. Reconciliation shares the payment and notification transaction.
use crate::checkout::{normalize, CheckoutRequest, CheckoutStatus};
use crate::db::Db;
use crate::error::AppError;
use crate::types::{now, qr_codes, Payment};
use anyhow::Result;
use chrono::TimeDelta;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn decode(snapshot: String) -> Result<CheckoutRequest> {
    let mut order: CheckoutRequest = serde_json::from_str(&snapshot)?;
    order.expire(now());
    Ok(order)
}

fn by_code(conn: &Connection, code: &str) -> Result<Option<CheckoutRequest>> {
    conn.query_row("SELECT snapshot FROM checkout_orders WHERE code=?", [code], |r| {
        r.get(0)
    })
    .optional()?
    .map(decode)
    .transpose()
}

fn settle(conn: &Connection, order: &mut CheckoutRequest, p: &Payment) -> Result<()> {
    let conflict = || AppError::conflict("Order or payment already settled");
    if conn.execute(
        "INSERT INTO payment_claims(transaction_id,code) VALUES(?1,?2)
         ON CONFLICT(transaction_id) DO UPDATE SET code=excluded.code
         WHERE payment_claims.code=excluded.code",
        params![p.transaction_id, order.description],
    )? != 1
    {
        return Err(conflict().into());
    }
    order.status = CheckoutStatus::Success;
    order.updated_at = now();
    order.failure_reason = None;
    order.payment = Some(p.clone());
    if conn.execute(
        "UPDATE checkout_orders SET settled=?,snapshot=? WHERE id=? AND settled IS NULL",
        params![p.transaction_id, serde_json::to_string(order)?, order.id],
    )? != 1
    {
        return Err(conflict().into());
    }
    Ok(())
}

pub(crate) enum Route {
    Global,
    Hold,
    Site(String),
}

pub(crate) fn reconcile(conn: &Connection, p: &Payment) -> Result<Route> {
    let mut route = Route::Global;
    let content = normalize(&p.content);
    let codes: BTreeSet<_> = qr_codes(&content).collect();
    for code in &codes {
        let Some(mut order) = by_code(conn, code)? else {
            continue;
        };
        let renewal = crate::plans::is_renewal(conn, &order.id)?;
        if order.site_id.is_some() || renewal {
            route = Route::Hold;
        }
        if p.gate != order.target.gate_type
            || normalize(&p.account_receiver) != normalize(&order.target.account_no)
        {
            continue;
        }
        let reason = if order.payment.is_some() {
            "duplicate"
        } else if codes.len() > 1 {
            "ambiguous"
        } else if order.status == CheckoutStatus::Expired || p.date >= order.expires_at {
            "late_payment"
        } else if p.date < order.created_at - TimeDelta::minutes(2) || p.date > now() + TimeDelta::minutes(2)
        {
            "invalid_time"
        } else if p.amount < order.amount {
            "underpaid"
        } else if p.amount > order.amount {
            "overpaid"
        } else {
            settle(conn, &mut order, p)?;
            if renewal && p.gate != crate::types::GateType::Test {
                crate::plans::extend(conn, &order.id)?;
            }
            if let Some(site) = &order.site_id {
                if order.site_notifications {
                    route = Route::Site(site.clone());
                }
                conn.execute(
                    "INSERT INTO site_activity(site,actor,action,at) VALUES(?,'system',?,?)",
                    params![
                        site,
                        format!("paid {}", order.description),
                        now().timestamp_millis()
                    ],
                )?;
            }
            continue;
        };
        conn.execute(
            "INSERT INTO payment_reviews(order_id,transfer,reason,payment,opened) VALUES(?,?,?,?,?)",
            params![
                order.id,
                p.transaction_id,
                reason,
                serde_json::to_string(p)?,
                now().timestamp_millis()
            ],
        )?;
    }
    Ok(route)
}

impl Db {
    pub(crate) fn create_order(
        &self,
        order: &CheckoutRequest,
        key: Option<&str>,
        actor: &str,
        renewal: Option<&crate::plans::Offer>,
    ) -> Result<()> {
        let mut db = self.connection.lock().unwrap();
        let conn = db.transaction()?;
        if let Some(id) = &order.site_id {
            crate::plans::check(
                &conn,
                id,
                order
                    .created_at
                    .with_timezone(&crate::types::vn_zone())
                    .date_naive(),
            )?;
        }
        conn.execute(
            "INSERT INTO checkout_orders(id,code,request_key,expires,snapshot) VALUES(?,?,?,?,?)",
            params![
                order.id,
                order.description,
                key,
                order.expires_at.timestamp_millis(),
                serde_json::to_string(order)?
            ],
        )?;
        if let Some(offer) = renewal {
            offer.record(&conn, &order.id)?;
        }
        if let (Some(site), Some(path)) = (&order.site_id, &order.payment_path) {
            conn.execute(
                "INSERT INTO site_orders(order_id,site,link) VALUES(?,?,?)",
                params![order.id, site, path.trim_start_matches("/pay/")],
            )?;
            conn.execute(
                "INSERT INTO site_activity(site,actor,action,at) VALUES(?,?,?,?)",
                params![
                    site,
                    actor,
                    format!("created {}", order.description),
                    now().timestamp_millis()
                ],
            )?;
        }
        conn.commit()?;
        self.changes.send_replace(());
        Ok(())
    }

    pub(crate) fn save_failure(&self, order: &CheckoutRequest) -> Result<()> {
        self.connection.lock().unwrap().execute(
            "UPDATE checkout_orders SET snapshot=? WHERE id=? AND settled IS NULL",
            params![serde_json::to_string(order)?, order.id],
        )?;
        Ok(())
    }

    pub(crate) fn reasons(&self, id: &str) -> Result<Vec<String>> {
        let conn = self.connection.lock().unwrap();
        let mut q = conn.prepare("SELECT DISTINCT reason FROM payment_reviews WHERE order_id=? AND decision IS NULL ORDER BY reason")?;
        let rows = q.query_map([id], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn order(&self, id: &str) -> Result<Option<CheckoutRequest>> {
        let conn = self.connection.lock().unwrap();
        conn.query_row("SELECT snapshot FROM checkout_orders WHERE id=?", [id], |r| {
            r.get(0)
        })
        .optional()?
        .map(decode)
        .transpose()
    }

    pub(crate) fn order_by_code(&self, code: &str) -> Result<Option<CheckoutRequest>> {
        by_code(&self.connection.lock().unwrap(), code)
    }

    pub(crate) fn order_by_key(&self, key: &str) -> Result<Option<CheckoutRequest>> {
        let conn = self.connection.lock().unwrap();
        conn.query_row(
            "SELECT snapshot FROM checkout_orders WHERE request_key=?",
            [key],
            |r| r.get(0),
        )
        .optional()?
        .map(decode)
        .transpose()
    }

    pub(crate) fn active_orders(&self) -> Result<Vec<CheckoutRequest>> {
        let conn = self.connection.lock().unwrap();
        let mut q =
            conn.prepare("SELECT snapshot FROM checkout_orders WHERE settled IS NULL AND expires>?")?;
        let rows = q.query_map([now().timestamp_millis()], |r| r.get(0))?;
        rows.map(|r| decode(r?)).collect()
    }

    pub(crate) fn reviews(&self, history: bool, before: i64, code: &str) -> Result<Vec<Value>> {
        let conn = self.connection.lock().unwrap();
        let mut q = conn.prepare(
            "SELECT r.id,r.reason,r.payment,r.opened,r.decision,r.actor,r.note,r.decided,o.snapshot
            FROM payment_reviews r JOIN checkout_orders o ON o.id=r.order_id
            WHERE (r.decision IS NOT NULL)=? AND r.id<? AND (?3='' OR o.code=upper(?3)) ORDER BY r.id DESC LIMIT 100",
        )?;
        let rows = q.query_map(params![history, before, code], |r| {
            Ok((
                r.get::<_, String>(8)?,
                r.get::<_, String>(2)?,
                json!({
                    "id":r.get::<_,i64>(0)?, "reason":r.get::<_,String>(1)?, "opened":r.get::<_,i64>(3)?,
                    "decision":r.get::<_,Option<String>>(4)?, "actor":r.get::<_,Option<String>>(5)?,
                    "note":r.get::<_,Option<String>>(6)?, "decided":r.get::<_,Option<i64>>(7)?
                }),
            ))
        })?;
        rows.map(|row| {
            let (snapshot, payment, mut item) = row?;
            let order = decode(snapshot)?;
            item["order"] = json!({"id":order.id,"code":order.description,"amount":order.amount,
                "status":order.status,"expiresAt":order.expires_at});
            item["payment"] = serde_json::from_str(&payment)?;
            Ok(item)
        })
        .collect()
    }

    pub(crate) fn decide(&self, id: i64, action: &str, actor: &str, note: &str) -> Result<CheckoutRequest> {
        if !matches!(action, "approve" | "dismiss") || note.trim().is_empty() || note.chars().count() > 500 {
            return Err(
                AppError::bad_request("Choose a decision and give a reason (1-500 characters)").into(),
            );
        }
        let mut conn = self.connection.lock().unwrap();
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let (snapshot, payment): (String, String) = tx
            .query_row(
                "SELECT o.snapshot,r.payment FROM payment_reviews r JOIN checkout_orders o ON o.id=r.order_id
             WHERE r.id=? AND r.decision IS NULL",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| AppError::conflict("Review already closed or missing"))?;
        let mut order = decode(snapshot)?;
        let p: Payment = serde_json::from_str(&payment)?;
        let time = now().timestamp_millis();
        if action == "approve" {
            if crate::plans::is_renewal(&tx, &order.id)? {
                return Err(AppError::conflict("Adjust renewal payments manually in the store plan").into());
            }
            if order.payment.is_some()
                || !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM payments WHERE transaction_id=? AND payment=?)",
                    params![p.transaction_id, payment],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Err(AppError::conflict("Order already settled or transfer unavailable").into());
            }
            settle(&tx, &mut order, &p)?;
            tx.execute(
                "UPDATE payment_reviews SET decision='superseded',actor=?,note=?,decided=?
                WHERE transfer=? AND id<>? AND decision IS NULL",
                params![actor, note, time, p.transaction_id, id],
            )?;
        }
        tx.execute(
            "UPDATE payment_reviews SET decision=?,actor=?,note=?,decided=? WHERE id=?",
            params![action, actor, note, time, id],
        )?;
        if let Some(site) = &order.site_id {
            tx.execute(
                "INSERT INTO site_activity(site,actor,action,at) VALUES(?,?,?,?)",
                params![site, actor, format!("{action} {}", order.description), time],
            )?;
        }
        tx.commit()?;
        self.changes.send_replace(());
        Ok(order)
    }
}
