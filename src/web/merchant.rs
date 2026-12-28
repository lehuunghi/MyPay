//! Merchant sessions are independent from operator sessions and machine credentials.
use super::{ok, set_cookie, App, AppError, HeaderMap, Response, Result};
use crate::settings::random_hex;
use crate::sites::Site;
use crate::types::{now, vn_now};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const SESSION_SECONDS: i64 = 8 * 3600;
fn invalid() -> AppError {
    AppError::unauthorized("Invalid or expired store login")
}
fn digest(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}
fn session(headers: &HeaderMap) -> Result<String> {
    let token = headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').find_map(|c| c.trim().strip_prefix("mypay_store=")))
        .filter(|s| s.len() == 64)
        .ok_or_else(invalid)?;
    Ok(digest(token))
}
fn response(headers: &HeaderMap, token: &str) -> Response {
    let secure = if ["origin", "x-forwarded-proto"].iter().any(|k| {
        headers
            .get(*k)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("https"))
    }) {
        " Secure;"
    } else {
        ""
    };
    let ttl = if token.is_empty() { 0 } else { SESSION_SECONDS };
    let mut res = ok(json!({"ok":true}));
    set_cookie(
        &mut res,
        format!("mypay_store={token}; Path=/api/merchant; Max-Age={ttl}; HttpOnly;{secure} SameSite=Strict"),
    );
    res
}

pub(super) fn login(app: &App, headers: &HeaderMap, body: &Value) -> Result<Response> {
    let password = body["password"]
        .as_str()
        .filter(|s| s.starts_with("store_") && s.len() == 70)
        .ok_or_else(invalid)?;
    let token = random_hex(32);
    let key = digest(password);
    let mut db = app.db.connection.lock().unwrap();
    let tx = db.transaction()?;
    let id: String = tx
        .query_row(
            "SELECT site FROM merchant_access WHERE credential=?",
            [&key],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(invalid)?;
    let shop = app.sites.get(&id).map_err(|_| invalid())?;
    if !shop.enabled {
        return Err(invalid());
    }
    let at = now().timestamp_millis();
    if enabled(&tx, &id)? {
        if !valid_code(app, &tx, &id, body, at)? {
            tx.commit()?;
            return Err(AppError::unauthorized(
                "Check the store login code and authenticator code",
            ));
        }
    } else {
        tx.execute(
            "DELETE FROM merchant_totp WHERE site=? AND pending_until>0",
            [&id],
        )?;
    }
    tx.execute(
        "UPDATE merchant_access SET session=?,expires=? WHERE credential=?",
        params![digest(&token), at + SESSION_SECONDS * 1000, key],
    )?;
    tx.execute(
        "INSERT INTO site_activity(site,actor,action,at) VALUES(?,'merchant','login',?)",
        params![id, at],
    )?;
    tx.commit()?;
    Ok(response(headers, &token))
}
pub(super) fn authorize(app: &App, headers: &HeaderMap) -> Result<Site> {
    let id: String = app
        .db
        .connection
        .lock()
        .unwrap()
        .query_row(
            "SELECT site FROM merchant_access WHERE session=? AND expires>?",
            params![session(headers)?, now().timestamp_millis()],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(invalid)?;
    let shop = app.sites.get(&id).map_err(|_| invalid())?;
    if !shop.enabled
        || headers
            .get("x-mypay-store")
            .is_some_and(|value| value.as_bytes() != id.as_bytes())
    {
        return Err(invalid());
    }
    Ok(shop)
}
pub(super) fn logout(app: &App, headers: &HeaderMap, shop: &Site) -> Result<Response> {
    app.db.connection.lock().unwrap().execute(
        "UPDATE merchant_access SET session=NULL, expires=0 WHERE session=?",
        [session(headers)?],
    )?;
    app.db.activity(&shop.name, "merchant", "logout")?;
    Ok(response(headers, ""))
}
pub(super) fn overview(app: &App, shop: &Site, group: &str) -> Result<Response> {
    let mut totals = app.db.site_summary(&shop.name)?;
    totals.as_object_mut().unwrap().remove("activity");
    let two_factor = enabled(&app.db.connection.lock().unwrap(), &shop.name)?;
    let plan = app.db.plan(&shop.name)?;
    let today = vn_now().date_naive();
    use chrono::Datelike;
    let (format, count) = match group {
        "day" => ("%Y-%m-%d", 7),
        "month" => ("%Y-%m", 12),
        "year" => ("%Y", 5),
        _ => return Err(AppError::bad_request("Invalid reporting period")),
    };
    let mut days = (0..count)
        .rev()
        .map(|n| {
            let date = match group {
                "day" => today - chrono::TimeDelta::days(n as i64),
                "month" => today.with_day(1).unwrap() - chrono::Months::new(n),
                _ => chrono::NaiveDate::from_ymd_opt(today.year() - n as i32, 1, 1).unwrap(),
            };
            json!({"day":date.format(format).to_string(),"amount":0})
        })
        .collect::<Vec<_>>();
    {
        let db = app.db.connection.lock().unwrap();
        let mut statement=db.prepare("SELECT strftime(?1,json_extract(snapshot,'$.payment.date'),'+7 hours') AS bucket,
            SUM(json_extract(snapshot,'$.payment.amount')) FROM site_orders s JOIN checkout_orders o ON o.id=s.order_id
            WHERE s.site=?2 AND settled IS NOT NULL AND json_extract(snapshot,'$.payment.gate')<>'TEST' AND bucket BETWEEN ?3 AND ?4 GROUP BY bucket")?;
        let mut rows = statement.query(params![
            format,
            shop.name,
            days.first().unwrap()["day"].as_str(),
            days.last().unwrap()["day"].as_str()
        ])?;
        while let Some(row) = rows.next()? {
            let date = row.get::<_, String>(0)?;
            if let Some(day) = days.iter_mut().find(|d| d["day"] == date) {
                day["amount"] = json!(row.get::<_, i64>(1)?);
            }
        }
    }
    let targets=app.checkout.targets().into_iter().filter(|t|shop.allows(t)).map(|t|json!({"name":t.gateway_name,"bank":t.bank_name,"account":t.account_no,"test":t.gate_type==crate::types::GateType::Test})).collect::<Vec<_>>();
    Ok(ok(
        json!({"id":shop.name,"title":shop.title,"logo":shop.logo,"targets":targets,"totals":totals,"days":days,"twoFactor":two_factor,"plan":plan}),
    ))
}

fn authenticator(id: &str, secret: Vec<u8>) -> Result<totp_rs::Totp> {
    totp_rs::Builder::new()
        .with_secret(secret)
        .with_issuer(Some("Mypay"))
        .with_account_name(id)
        .build()
        .map_err(|_| AppError::internal("Invalid authenticator configuration"))
}

fn enabled(db: &rusqlite::Connection, id: &str) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM merchant_totp WHERE site=? AND pending_until=0)",
        [id],
        |r| r.get(0),
    )?)
}

// Commit failed attempts too. A lockout must survive reconnects and restarts.
fn valid_code(app: &App, db: &rusqlite::Connection, id: &str, input: &Value, at: i64) -> Result<bool> {
    let (sealed, last, failures, retry): (String, i64, i64, i64) = db.query_row(
        "SELECT secret,last_step,failures,retry_at FROM merchant_totp WHERE site=?",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    if retry > at {
        return Err(AppError::new(
            axum::http::StatusCode::TOO_MANY_REQUESTS,
            "Wait a minute before trying another code",
        ));
    }
    let plain = app
        .config
        .merchant_vault()?
        .decrypt(&format!("merchant:{id}"), &sealed)?;
    let totp = authenticator(id, plain)?;
    let code = input["code"].as_str().unwrap_or_default().trim();
    let step = totp.check(code, (at / 1000) as u64).map(|n| n as i64);
    if let Some(n) = step.filter(|&n| n > last) {
        db.execute(
            "UPDATE merchant_totp SET last_step=?,failures=0,retry_at=0 WHERE site=?",
            params![n, id],
        )?;
        return Ok(true);
    }
    let block = failures >= 4;
    db.execute(
        "UPDATE merchant_totp SET failures=?,retry_at=? WHERE site=?",
        params![
            if block { 0 } else { failures + 1 },
            if block { at + 60000 } else { 0 },
            id
        ],
    )?;
    Ok(false)
}

pub(super) fn two_factor(
    app: &App,
    headers: &HeaderMap,
    shop: &Site,
    action: &str,
    input: &Value,
) -> Result<Response> {
    let id = &shop.name;
    let at = now().timestamp_millis();
    let mut db = app.db.connection.lock().unwrap();
    let tx = db.transaction()?;
    let authorized:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM merchant_access WHERE site=? AND session=? AND expires>? AND (credential=? OR ?='confirm'))",
        params![id,session(headers)?,at,digest(input["password"].as_str().unwrap_or_default()),action],|r|r.get(0))?;
    if !authorized {
        return Err(AppError::bad_request("Check the store login code"));
    }
    let active = enabled(&tx, id)?;
    let result = match action {
        "setup" if !active => {
            let mut secret = vec![0u8; 20];
            getrandom::fill(&mut secret)
                .map_err(|_| AppError::internal("Could not generate authenticator secret"))?;
            let sealed = app
                .config
                .merchant_vault()?
                .encrypt(&format!("merchant:{id}"), &secret)?;
            let totp = authenticator(id, secret)?;
            let png = totp
                .to_qr_base64()
                .map_err(|_| AppError::internal("Could not generate authenticator QR"))?;
            tx.execute(
                "INSERT OR REPLACE INTO merchant_totp(site,secret,pending_until) VALUES(?,?,?)",
                params![id, sealed, at + 600000],
            )?;
            json!({"qr":format!("data:image/png;base64,{png}"),"secret":totp.secret().to_base32()})
        }
        "confirm" | "disable" if active == (action == "disable") => {
            if !active
                && !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM merchant_totp WHERE site=? AND pending_until>?)",
                    params![id, at],
                    |r| r.get::<_, bool>(0),
                )?
            {
                return Err(AppError::conflict("Start two-factor setup again"));
            }
            if !valid_code(app, &tx, id, input, at)? {
                tx.commit()?;
                return Err(AppError::bad_request("Enter a fresh authenticator code"));
            }
            if active {
                tx.execute("DELETE FROM merchant_totp WHERE site=?", [id])?;
            } else {
                tx.execute("UPDATE merchant_totp SET pending_until=0 WHERE site=?", [id])?;
            }
            json!({"twoFactor":!active})
        }
        _ => return Err(AppError::conflict("Check two-factor settings")),
    };
    tx.execute(
        "INSERT INTO site_activity(site,actor,action,at) VALUES(?,'merchant',?,?)",
        params![id, format!("2fa {action}"), at],
    )?;
    tx.commit()?;
    Ok(ok(result))
}
