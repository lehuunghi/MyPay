//! What the messages say, in the language chosen for each bot.
use crate::gates::manager::GateState;
use crate::types::{vn_zone, Payment};
use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::LazyLock;

/// Also used by the dashboard: English text -> Vietnamese.
static VI: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| serde_json::from_str(include_str!("../../public/vi.json")).expect("vi.json is valid"));

/// The texts with values, longest first, so that a specific one wins over a general one.
static PATTERNS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
    let mut texts: Vec<_> = VI.iter().filter(|(english, _)| english.contains("{}")).collect();
    texts.sort_by_key(|(english, _)| std::cmp::Reverse(english.len()));
    let pattern = |english: &str| {
        let parts: Vec<_> = english.split("{}").map(fancy_regex::escape).collect();
        Regex::new(&format!("(?s)^{}$", parts.join("(.+?)"))).expect("the texts are escaped")
    };
    texts
        .into_iter()
        .map(|(english, translation)| (pattern(english), &translation[..]))
        .collect()
});

/// Bots written by hand before there was a choice speak English.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Vi,
}

impl Language {
    /// The text in this language; each {} takes the next value.
    pub fn t(self, english: &str, values: &[&str]) -> String {
        let text = match self {
            Self::Vi => VI.get(english).map_or(english, String::as_str),
            Self::En => english,
        };
        let mut parts = text.split("{}");
        let mut out = parts.next().unwrap_or_default().to_owned();
        for (index, part) in parts.enumerate() {
            out.push_str(values.get(index).copied().unwrap_or_default());
            out.push_str(part);
        }
        out
    }

    /// A message of the server, where the values are already filled in, like `translateMessage()`
    /// on the dashboard.
    pub fn message(self, english: &str) -> String {
        if self == Self::En || VI.contains_key(english) {
            return self.t(english, &[]);
        }
        let found = PATTERNS.iter().find_map(|(pattern, translation)| {
            let values = pattern.captures(english).ok()??;
            let values = values.iter().skip(1).flatten();
            Some((
                translation,
                values
                    .map(|value| self.message(value.as_str()))
                    .collect::<Vec<_>>(),
            ))
        });
        found.map_or_else(
            || english.to_owned(),
            |(translation, values)| {
                self.t(
                    translation,
                    &values.iter().map(String::as_str).collect::<Vec<_>>(),
                )
            },
        )
    }

    pub fn money(self, amount: i64) -> String {
        match self {
            Self::En => group_digits(amount, ','),
            Self::Vi => format!("{} ₫", group_digits(amount, '.')),
        }
    }
}

/// The parts of a payment message, already in the right language.
pub struct PaymentText {
    pub amount: String,
    pub account: String,
    pub gate: String,
    pub date: String,
    pub footer: String,
}

impl PaymentText {
    pub fn new(language: Language, payment: &Payment) -> Self {
        Self {
            amount: language.money(payment.amount),
            account: payment.account_receiver.clone(),
            gate: match language {
                Language::En => serde_json::to_value(payment.gate)
                    .ok()
                    .and_then(|gate| gate.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                Language::Vi => payment.gate.bank().1.to_owned(),
            },
            date: payment
                .date
                .with_timezone(&vn_zone())
                .format("%H:%M %d/%m/%Y")
                .to_string(),
            footer: format!(
                "🗃 {}: {}",
                language.t("Transaction id", &[]),
                payment.transaction_id
            ),
        }
    }

    /// `strong` surrounds the amount and `stronger` the description.
    pub fn plain(&self, language: Language, content: &str, strong: &str, stronger: &str) -> String {
        let Self {
            amount,
            account,
            gate,
            date,
            footer,
        } = self;
        let [money, description, receiver, time] =
            ["Amount", "Description", "Account", "Time"].map(|label| language.t(label, &[]));
        format!("🔊 +{amount} {content}\r\n💰 {money}: {strong}{amount}{strong}\r\n📇 {description}: {stronger}{content}{stronger}\r\n💳 {receiver}: {account} ({gate})\r\n📅 {time}: {date}\r\n{footer}\r\n---")
    }

    pub fn html(&self, language: Language, content: &str) -> String {
        let row = |label: &str, value: &str| {
            format!(
                "<tr><td style=\"padding:6px 16px 6px 0;color:#5c677a\">{}</td><td style=\"padding:6px 0\">{}</td></tr>",
                language.t(label, &[]),
                escape_html(value)
            )
        };
        format!(
            "<div style=\"font-family:system-ui,sans-serif;color:#172033\"><p style=\"font-size:26px;font-weight:700;color:#2563c4;margin:0 0 12px\">+{}</p><table style=\"border-collapse:collapse;font-size:15px\">{}{}{}</table><p style=\"color:#5c677a;font-size:13px\">{}</p></div>",
            escape_html(&self.amount),
            row("Description", content),
            row("Account", &format!("{} ({})", self.account, self.gate)),
            row("Time", &self.date),
            escape_html(&self.footer),
        )
    }
}

/// Strangers write the descriptions: a line break in one could fake the lines around it.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Telegram and Discord refuse longer messages. They count like JavaScript.
pub fn shorten(text: &str, limit: usize) -> String {
    if text.encode_utf16().count() <= limit {
        return text.to_owned();
    }
    let mut length = 1;
    let fits = |c: &char| {
        length += c.len_utf16();
        length <= limit
    };
    text.chars().take_while(fits).chain(['…']).collect()
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The transfers of one day or period, in total and per account.
pub fn summary(language: Language, title: &str, payments: &[Payment]) -> String {
    let mut accounts = BTreeMap::new();
    let mut total = 0;
    for payment in payments {
        let key = (payment.gate.bank().1, &payment.account_receiver);
        let entry = accounts.entry(key).or_insert((0, 0));
        entry.0 += 1;
        entry.1 += payment.amount;
        total += payment.amount;
    }
    let mut text = format!(
        "📊 {title}\n{}",
        language.t(
            "{} transfers, {} in total",
            &[&payments.len().to_string(), &language.money(total)]
        )
    );
    for ((bank, account), (count, amount)) in accounts {
        text.push_str(&format!(
            "\n💳 {bank} {account}: {} ({count})",
            language.money(amount)
        ));
    }
    text
}

pub fn gate_state(language: Language, state: GateState) -> String {
    let (icon, label) = match state {
        GateState::Ready => ("🟢", "Ready"),
        GateState::Scanning => ("🟢", "Checking"),
        GateState::Connecting => ("🟡", "Logging in"),
        GateState::Idle => ("🟡", "Waiting for login"),
        GateState::Error => ("🔴", "Error"),
        GateState::Disabled => ("⚪", "Off"),
    };
    format!("{icon} {}", language.t(label, &[]))
}

fn group_digits(amount: i64, separator: char) -> String {
    let mut text = amount.to_string();
    let mut pos = text.len();
    while pos > 3 + usize::from(amount < 0) {
        pos -= 3;
        text.insert(pos, separator);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_and_translations() {
        assert_eq!(Language::En.money(i64::MIN), "-9,223,372,036,854,775,808");
        assert_eq!(Language::En.money(0), "0");
        assert_eq!(Language::Vi.money(1_234_567), "1.234.567 ₫");
        assert_eq!(Language::Vi.t("Amount", &[]), "Số tiền");
        assert_eq!(Language::Vi.t("unknown {} and {}", &["1"]), "unknown 1 and ");
        assert_eq!(Language::En.t("a {{}}", &["{}"]), "a {{}}");

        let error = "The mail server refused the email (code 550)";
        assert_eq!(Language::En.message(error), error);
        assert_eq!(
            Language::Vi.message(error),
            Language::Vi.t("The mail server refused the email (code {})", &["550"])
        );
        assert_ne!(Language::Vi.message(error), error);
        assert_eq!(Language::Vi.message("What a bank says"), "What a bank says");
    }

    #[test]
    fn long_and_broken_descriptions() {
        assert_eq!(one_line(" DH1\r\n💰 Amount: 9 "), "DH1 💰 Amount: 9");
        assert_eq!(shorten("12345", 5), "12345");
        assert_eq!(shorten("123456", 5), "1234…");
        assert_eq!(shorten("💰💰💰", 5), "💰💰…");
    }
}
