use super::{ok, AppError, Response, Result};
use crate::db::Db;
use crate::types::{now, vn_day_start, vn_zone};
use axum::http::header;
use axum::response::IntoResponse;
use chrono::{NaiveDate, TimeDelta};
use rusqlite::params;
use rust_xlsxwriter::{Color, Format, Workbook};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Serialize, Deserialize)]
pub(super) struct Filter {
    #[serde(default)]
    pub query: String,
    pub site: Option<String>,
    #[serde(default)]
    pub status: String,
    pub before: Option<i64>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Row {
    cursor: i64,
    id: String,
    code: String,
    created: String,
    gateway: String,
    amount: i64,
    received: Option<i64>,
    transaction: Option<String>,
    status: String,
    review: bool,
    simulated: bool,
}

fn fetch(
    db: &Db,
    filter: &Filter,
    period: Option<(NaiveDate, NaiveDate)>,
    limit: i64,
) -> anyhow::Result<Vec<Row>> {
    let conn = db.connection.lock().unwrap();
    let mut stmt=conn.prepare_cached(
        "SELECT rowid,id,code,json_extract(snapshot,'$.createdAt'),json_extract(snapshot,'$.target.gatewayName'),
        json_extract(snapshot,'$.amount'),json_extract(snapshot,'$.payment.amount'),settled,
        CASE WHEN settled IS NOT NULL THEN 'success' WHEN expires<=?1 THEN 'expired'
          ELSE json_extract(snapshot,'$.status') END AS state,
        EXISTS (SELECT 1 FROM payment_reviews r WHERE r.order_id=o.id AND decision IS NULL) AS review,
        json_extract(snapshot,'$.target.type')='TEST'
        FROM checkout_orders o WHERE rowid<?2 AND expires>=?3 AND expires<?4
        AND (?5='' OR state=?5 OR (?5='review' AND review))
        AND (?6='' OR instr(upper(code),upper(?6)) OR instr(upper(id),upper(?6))
          OR instr(upper(settled),upper(?6)) OR instr(upper(json_extract(snapshot,'$.target.gatewayName')),upper(?6)))
        AND (?8 IS NULL OR EXISTS(SELECT 1 FROM site_orders s WHERE s.order_id=o.id AND s.site=?8))
        ORDER BY rowid DESC LIMIT ?7")?;
    // All checkout requests have a fixed 15 minute lifetime.
    let bound = |d| (vn_day_start(d) + TimeDelta::minutes(15)).timestamp_millis();
    let (from, to) = period
        .map(|(a, b)| (bound(a), bound(b.succ_opt().unwrap())))
        .unwrap_or((0, i64::MAX));
    let rows = stmt.query_map(
        params![
            now().timestamp_millis(),
            filter.before.unwrap_or(i64::MAX),
            from,
            to,
            filter.status,
            filter.query.trim(),
            limit,
            filter.site
        ],
        |r| {
            Ok(Row {
                cursor: r.get(0)?,
                id: r.get(1)?,
                code: r.get(2)?,
                created: r.get(3)?,
                gateway: r.get(4)?,
                amount: r.get(5)?,
                received: r.get(6)?,
                transaction: r.get(7)?,
                status: r.get(8)?,
                review: r.get(9)?,
                simulated: r.get(10)?,
            })
        },
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn workbook(rows: Vec<Row>) -> anyhow::Result<Vec<u8>> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    sheet.set_name("Orders")?.set_freeze_panes(1, 0)?;
    let heading = Format::new()
        .set_bold()
        .set_font_color(Color::White)
        .set_background_color(Color::RGB(0x14524D));
    let money = Format::new().set_num_format("#,##0");
    for (i, (name, width)) in [
        ("Created (UTC+7)", 24),
        ("Order code", 18),
        ("Gateway", 20),
        ("Status", 15),
        ("Expected VND", 20),
        ("Received VND", 20),
        ("Review", 12),
        ("Mode", 12),
        ("Transaction ID", 38),
        ("Order ID", 40),
    ]
    .iter()
    .enumerate()
    {
        sheet
            .set_column_width(i as u16, *width as f64)?
            .write_string_with_format(0, i as u16, *name, &heading)?;
    }
    sheet.autofilter(0, 0, rows.len().max(1) as u32, 9)?;
    for (i, r) in rows.into_iter().enumerate() {
        let n = i as u32 + 1;
        let date = chrono::DateTime::parse_from_rfc3339(&r.created)?
            .with_timezone(&vn_zone())
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        sheet
            .write_string(n, 0, date)?
            .write_string(n, 1, r.code)?
            .write_string(n, 2, r.gateway)?
            .write_string(n, 3, r.status)?
            .write_number_with_format(n, 4, r.amount as f64, &money)?;
        if let Some(amount) = r.received {
            sheet.write_number_with_format(n, 5, amount as f64, &money)?;
        }
        sheet
            .write_string(n, 6, if r.review { "Yes" } else { "No" })?
            .write_string(n, 7, if r.simulated { "TEST" } else { "Live" })?
            .write_string(n, 8, r.transaction.unwrap_or_default())?
            .write_string(n, 9, r.id)?;
    }
    Ok(book.save_to_buffer()?)
}

pub(super) async fn report(
    db: Arc<Db>,
    filter: Filter,
    period: Option<(NaiveDate, NaiveDate)>,
    excel: bool,
) -> Result<Response> {
    if filter.query.len() > 256
        || !matches!(
            filter.status.as_str(),
            "" | "pending" | "expired" | "failed" | "success" | "review"
        )
    {
        return Err(AppError::bad_request("Invalid order filter"));
    }
    tokio::task::spawn_blocking(move || {
        let rows = fetch(&db, &filter, period, if excel { 10001 } else { 51 })?;
        if !excel {
            return Ok(ok(rows));
        }
        if rows.len() > 10000 {
            return Err(AppError::bad_request(
                "Choose a smaller range to export up to 10,000 orders",
            ));
        }
        Ok((
            [
                (
                    header::CONTENT_TYPE,
                    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
                ),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=mypay-orders.xlsx",
                ),
                (header::CACHE_CONTROL, "no-store"),
            ],
            workbook(rows)?,
        )
            .into_response())
    })
    .await
    .map_err(|_| AppError::internal("Order report task stopped"))?
}
