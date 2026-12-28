use super::config::GateConfig;
use crate::types::{GateType, Payment};
use chrono::Utc;
use std::sync::Mutex;

pub const NAME: &str = "test_bank";

pub fn config() -> GateConfig {
    GateConfig {
        name: NAME.into(),
        gate_type: GateType::Test,
        enabled: true,
        login_id: None,
        password: None,
        account: "0000000000".into(),
        account_name: Some("SIMULATED ACCOUNT".into()),
        bank_id: None,
        token: None,
        device_id: None,
        user_agent: None,
        proxy: None,
        repeat_interval_in_sec: 5.0,
        get_transaction_day_limit: 1,
        get_transaction_count_limit: 100,
    }
}

/// A bank with no real money, for trying an integration (SIMULATOR=true).
#[derive(Default)]
pub struct Simulator {
    payments: Mutex<Vec<Payment>>,
}

impl Simulator {
    pub fn history(&self) -> Vec<Payment> {
        self.payments.lock().unwrap().clone()
    }

    pub fn add(&self, payment: Payment) {
        let mut payments = self.payments.lock().unwrap();
        payments.insert(0, payment);
        payments.truncate(100);
    }
}

pub fn payment(account: &str, amount: i64, content: &str) -> Payment {
    Payment {
        transaction_id: format!("TEST-{}", uuid::Uuid::new_v4()),
        content: content.to_string(),
        amount,
        date: Utc::now(),
        gate: GateType::Test,
        account_receiver: account.to_string(),
    }
}
