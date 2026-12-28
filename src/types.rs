use chrono::{DateTime, FixedOffset, NaiveDate, NaiveTime, TimeDelta, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GateType {
    Mbbank,
    Acbbank,
    Tpbank,
    Vcbbank,
    Techcombank,
    Vpbank,
    Vietinbank,
    Bidv,
    Ocb,
    Timo,
    /// Simulated bank, only created when SIMULATOR=true.
    Test,
}

impl GateType {
    /// (BIN, display name)
    pub fn bank(self) -> (&'static str, &'static str) {
        match self {
            Self::Mbbank => ("970422", "MB Bank"),
            Self::Acbbank => ("970416", "ACB"),
            Self::Tpbank => ("970423", "TPBank"),
            Self::Vcbbank => ("970436", "Vietcombank"),
            Self::Techcombank => ("970407", "Techcombank"),
            Self::Vpbank => ("970432", "VPBank"),
            Self::Vietinbank => ("970415", "VietinBank"),
            Self::Bidv => ("970418", "BIDV"),
            Self::Ocb => ("970448", "OCB"),
            Self::Timo => ("963388", "Timo"),
            Self::Test => ("TEST", "Simulated bank"),
        }
    }

    /// Banks that only log in when their owner presses "Connect".
    pub fn is_interactive(self) -> bool {
        matches!(self, Self::Vietinbank | Self::Bidv | Self::Ocb | Self::Timo)
    }

    /// Banks the dashboard can add and edit.
    pub fn is_admin_managed(self) -> bool {
        self != Self::Test
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Payment {
    pub transaction_id: String,
    /// Version 0.1 stored no content when the bank sent none.
    #[serde(default)]
    pub content: String,
    /// VND
    pub amount: i64,
    #[serde(with = "iso_date")]
    pub date: DateTime<Utc>,
    pub gate: GateType,
    pub account_receiver: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PaymentTarget {
    pub gateway_name: String,
    #[serde(rename = "type")]
    pub gate_type: GateType,
    pub bank_id: String,
    pub bank_name: String,
    pub account_no: String,
    pub account_name: String,
}

/// Dates in JSON look like JavaScript's: 2026-12-25T08:03:00.000Z
pub mod iso_date {
    use chrono::{DateTime, SecondsFormat, Utc};
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(date: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&date.to_rfc3339_opts(SecondsFormat::Millis, true))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map_err(serde::de::Error::custom)
    }
}

/// Vietnam time; the country has no daylight saving.
pub fn vn_zone() -> FixedOffset {
    FixedOffset::east_opt(7 * 3600).unwrap()
}
/// The system clock. Tests follow tokio's clock, which they can pause and move.
pub fn now() -> DateTime<Utc> {
    #[cfg(test)]
    {
        use std::{sync::LazyLock, time::Instant};
        static START: LazyLock<(Instant, DateTime<Utc>)> = LazyLock::new(|| (Instant::now(), Utc::now()));
        let (started, epoch) = *START;
        let now = tokio::time::Instant::now().into_std();
        epoch + (now - started) - (started - now) // one of the two is zero
    }
    #[cfg(not(test))]
    Utc::now()
}

/// Midnight in Vietnam at the start of that day.
pub fn vn_day_start(day: NaiveDate) -> DateTime<Utc> {
    day.and_time(NaiveTime::MIN).and_utc() - TimeDelta::hours(7)
}

pub fn vn_now() -> DateTime<FixedOffset> {
    Utc::now().with_timezone(&vn_zone())
}
/// Parses a Vietnam-local time with a chrono format; None when it does not fit.
pub fn parse_vn(text: &str, format: &str) -> Option<DateTime<Utc>> {
    chrono::NaiveDateTime::parse_from_str(text, format)
        .ok()?
        .and_local_timezone(vn_zone())
        .single()
        .map(|date| date.with_timezone(&Utc))
}

/// Like `parse_vn`, but refuses anything not written exactly in the format.
pub fn parse_vn_strict(text: &str, format: &str) -> Option<DateTime<Utc>> {
    let date = parse_vn(text, format)?;
    let written = date.with_timezone(&vn_zone()).format(format).to_string();
    (written == text).then_some(date)
}

/// An ISO 8601 date or time; Vietnam time when it names no zone.
pub fn parse_iso(text: &str) -> Option<DateTime<Utc>> {
    if text.len() == 10 {
        return parse_vn_strict(&format!("{text} 00:00:00"), "%Y-%m-%d %H:%M:%S");
    }
    let text = text.replacen(' ', "T", 1).replace('Z', "+0000");
    ["%Y-%m-%dT%H:%M:%S%.f%z", "%Y-%m-%dT%H:%M%z"]
        .iter()
        .find_map(|format| DateTime::parse_from_str(&text, format).ok())
        .map(|date| date.with_timezone(&Utc))
        .or_else(|| parse_vn(&text, "%Y-%m-%dT%H:%M:%S%.f"))
        .or_else(|| parse_vn(&text, "%Y-%m-%dT%H:%M"))
}

/// Logs a date that cannot be read, because its transfer is skipped.
pub fn readable(date: Option<DateTime<Utc>>) -> Option<DateTime<Utc>> {
    if date.is_none() {
        tracing::error!("Skipped a transfer without a readable date: the bank may have changed its format");
    }
    date
}

/// The first readable date that a bank gives for a transfer. Not the scan time when there is
/// none, or the same transfer would come again and again as a new one.
pub fn bank_date(dates: [&serde_json::Value; 3], now: DateTime<FixedOffset>) -> Option<DateTime<Utc>> {
    let read = |value: &serde_json::Value| {
        let text = value.as_str()?.trim();
        let date = parse_iso(text)?;
        // Today without a time: checkout would take midnight for an old transfer.
        let is_today = date.with_timezone(now.offset()).date_naive() == now.date_naive();
        Some(if text.len() == 10 && is_today {
            now.to_utc()
        } else {
            date
        })
    };
    readable(dates.into_iter().find_map(read))
}

/// JavaScript's String(): 50000.0 prints as "50000", a missing field as "".
pub fn js_string(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Number(number) => match number.as_f64() {
            Some(float) if !number.is_i64() && !number.is_u64() => float.to_string(),
            _ => number.to_string(),
        },
        other => other.to_string(),
    }
}

pub(crate) const QR_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

/// All Mypay codes in a normalized ASCII transfer description.
pub(crate) fn qr_codes(text: &str) -> impl Iterator<Item = &str> {
    text.match_indices("PAY").filter_map(|(i, _)| {
        let code = text.get(i..i + 12)?;
        code.as_bytes()[3..]
            .iter()
            .all(|b| QR_ALPHABET.contains(b))
            .then_some(code)
    })
}

/// A whole number from JSON; like JavaScript's Number(), "50000" is accepted too.
pub fn integer(value: &serde_json::Value) -> Option<i64> {
    let number = match value {
        serde_json::Value::Number(number) => number.as_f64()?,
        serde_json::Value::String(text) => text.trim().parse().ok()?,
        _ => return None,
    };
    (number.fract() == 0.0 && number.abs() < 9e15).then_some(number as i64)
}

/// "1,234,000.00" as VND. VND has no fraction, so anything after it is dropped.
pub fn parse_vnd(text: &str) -> Option<i64> {
    let number: f64 = text.trim().replace(',', "").parse().ok()?;
    (number.is_finite() && number.abs() < 9e15).then_some(number as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn strict_and_iso_dates() {
        let vn = "%d/%m/%Y %H:%M:%S";
        let date: DateTime<Utc> = "2026-10-24T03:20:30Z".parse().unwrap();
        assert_eq!(parse_vn_strict("24/10/2026 10:20:30", vn), Some(date));
        for bad in [
            "4/10/2026 10:20:30",
            "24/10/2026 10:20",
            "24/10/26 10:20:30",
            "31/02/2026 10:20:30",
            "",
        ] {
            assert_eq!(parse_vn_strict(bad, vn), None, "{bad}");
        }
        for text in [
            "2026-10-24T10:20:30+07:00",
            "2026-10-24T10:20:30.000+0700",
            "2026-10-24T03:20:30Z",
            "2026-10-24T03:20:30.000Z",
            "2026-10-24T10:20:30",
            "2026-10-24 10:20:30",
        ] {
            assert_eq!(parse_iso(text), Some(date), "{text}");
        }
        assert_eq!(
            parse_iso("2026-10-24"),
            Some("2026-10-23T17:00:00Z".parse().unwrap())
        );
        for bad in ["", "x", "2026-13-24", "2026-10-24T25:00:00Z", "ngày hôm qua"] {
            assert_eq!(parse_iso(bad), None, "{bad}");
        }
    }

    #[test]
    fn numbers_print_like_javascript() {
        for (value, text) in [
            (json!(50000.0), "50000"),
            (json!(50000), "50000"),
            (json!("a"), "a"),
            (json!(0.5), "0.5"),
        ] {
            assert_eq!(js_string(&value), text);
        }
        assert_eq!(js_string(&json!({})["missing"]), "");
    }
}
