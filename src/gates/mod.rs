// Banks are only made by create_bank.
#![allow(clippy::new_without_default)]

pub mod config;
pub mod device;
#[cfg(test)]
pub mod golden;
pub mod login;
pub mod manager;
pub mod simulator;

pub mod acb;
pub mod bidv;
pub mod mbbank;
pub mod ocb;
pub mod techcombank;
pub mod timo;
pub mod tpbank;
pub mod vcb;
pub mod vcb_captcha;
pub mod vcb_crypto;
pub mod vietinbank;
pub mod vpbank;

use crate::browser::create_private;
use crate::captcha::CaptchaSolver;
use crate::payment_config::write_private;
use crate::proxy::ProxyConfig;
use crate::settings::Settings;
use crate::types::{GateType, Payment};
use async_trait::async_trait;
use config::GateConfig;
use login::Owner;
use serde::{de::DeserializeOwned, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// What a bank gets for one operation.
#[derive(Clone)]
pub struct GateContext {
    pub config: GateConfig,
    pub settings: Arc<Settings>,
    pub captcha: Arc<dyn CaptchaSolver>,
    /// Resolved again before every operation, because its IP can rotate.
    pub proxy: Option<ProxyConfig>,
}

/// The bank answered a login, and the answer was no. The manager then stops logging in,
/// because banks lock an account after a few wrong passwords.
#[derive(Debug)]
pub struct LoginRefused {
    pub message: String,
    /// The login details are wrong or the account is locked, so only the owner can help.
    pub for_good: bool,
}

impl std::fmt::Display for LoginRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for LoginRefused {}

/// The error for a refused login. A captcha that was read wrong is not a refusal. A bank that does
/// not say whether that or the password was wrong gets a pause, or every scan would send the
/// password again.
pub fn refused(message: String) -> anyhow::Error {
    let text = message.to_lowercase();
    let mentions = |words: &[&str]| words.iter().any(|word| text.contains(word));
    let captcha = mentions(&[
        "captcha",
        "mã kiểm tra",
        "mã xác thực",
        "mã xác nhận",
        "mã bảo mật",
    ]);
    let details = mentions(&[
        "mật khẩu",
        "password",
        "tên đăng nhập",
        "tên truy cập",
        "username",
        "khóa",
        "khoá",
        "locked",
    ]);
    if captcha && !details {
        return anyhow::anyhow!(message);
    }
    let for_good = !captcha && (details || mentions(&["không đúng", "không chính xác", "incorrect"]));
    LoginRefused { message, for_good }.into()
}

/// Whether to log in again after a scan. A bank that is down for a moment says nothing about the
/// session, but one that stays down might be tired of it. `outage` remembers the last scan.
pub fn session_ended(error: Option<&anyhow::Error>, outage: &mut bool) -> bool {
    let now = error.is_some_and(crate::http::is_outage);
    let before = std::mem::replace(outage, now);
    error.is_some() && (before || !now)
}

/// One bank account. `&mut self` is safe to use for session state:
/// the manager never runs two operations of the same gateway at once.
#[async_trait]
pub trait Bank: Send {
    /// Logs in when there is no session yet, without reading history.
    async fn prepare(&mut self, _cx: &GateContext) -> anyhow::Result<()> {
        Ok(())
    }

    /// Recent incoming transfers. Logs in first when needed.
    async fn history(&mut self, cx: &GateContext) -> anyhow::Result<Vec<Payment>>;

    /// Banks that need their owner (`GateManager::needs_owner`): false until the
    /// owner has logged in, and again once the bank drops the session.
    fn has_session(&self) -> bool {
        true
    }

    /// The same banks: logs in with the owner's help. The manager
    /// calls it only after the owner presses "Connect".
    async fn login(&mut self, _cx: &GateContext, _owner: &Owner) -> anyhow::Result<()> {
        anyhow::bail!("This bank does not use step-by-step login")
    }
}

fn device_file(cx: &GateContext, bank: &str) -> PathBuf {
    // Names written by hand may hold these. They must lead neither to another folder nor to
    // the file of another gateway.
    let name = cx.config.name.replace('%', "%25").replace('/', "%2F");
    let name = name.replace('\\', "%5C").replace(':', "%3A");
    cx.settings.browser_data_dir.join(format!("{bank}-{name}.json"))
}

/// What the bank knows this device by. None when nothing usable is saved: the bank then asks the
/// owner again.
fn load_device<T: DeserializeOwned>(cx: &GateContext, bank: &str) -> Option<T> {
    serde_json::from_slice(&std::fs::read(device_file(cx, bank)).ok()?).ok()
}

fn save_device(cx: &GateContext, bank: &str, device: &impl Serialize) -> anyhow::Result<()> {
    create_private(&cx.settings.browser_data_dir, true)?;
    write_private(&device_file(cx, bank), &serde_json::to_vec(device)?)?;
    Ok(())
}

/// None for the simulator, which the manager handles itself.
pub fn create_bank(config: &GateConfig) -> Option<Box<dyn Bank>> {
    Some(match config.gate_type {
        GateType::Mbbank => Box::new(mbbank::MbBank::new()),
        GateType::Acbbank => Box::new(acb::Acb::new()),
        GateType::Tpbank => Box::new(tpbank::TpBank::new()),
        GateType::Vcbbank => Box::new(vcb::Vcb::new()),
        GateType::Techcombank => Box::new(techcombank::Techcombank::new()),
        GateType::Vpbank => Box::new(vpbank::VpBank::new()),
        GateType::Vietinbank => Box::new(vietinbank::VietinBank::new()),
        GateType::Bidv => Box::new(bidv::Bidv::new()),
        GateType::Ocb => Box::new(ocb::Ocb::new()),
        GateType::Timo => Box::new(timo::Timo::new()),
        GateType::Test => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http;

    #[test]
    fn knows_wrong_details_from_a_wrong_captcha_and_from_a_bank_that_is_down() {
        let kind = |text: &str| {
            let error = refused(text.into());
            assert_eq!(error.to_string(), text);
            error
                .downcast_ref::<LoginRefused>()
                .map(|refused| refused.for_good)
        };
        assert_eq!(
            kind("VCB login failed (1): Quý khách nhập sai Mật khẩu"),
            Some(true)
        );
        assert_eq!(kind("ACB login failed: Tài khoản đã bị khoá"), Some(true));
        assert_eq!(kind("VCB login failed (99): Hệ thống đang bảo trì"), Some(false));
        assert_eq!(
            kind("MBBank login failed (GW283): Mã kiểm tra không chính xác"),
            None
        );
        assert_eq!(
            kind("ACB login failed: Mật khẩu hoặc mã xác thực không đúng"),
            Some(false)
        );
    }

    #[tokio::test]
    async fn one_outage_does_not_end_a_session() {
        use axum::http::StatusCode;
        let router = axum::Router::new().route(
            "/{status}",
            axum::routing::get(|status: axum::extract::Path<u16>| async move {
                (StatusCode::from_u16(status.0).unwrap(), "no JSON")
            }),
        );
        let base = crate::browser::tests::serve(router).await;
        let get = |path: &str| http::client(None).unwrap().get(path).send();
        let mut errors = vec![];
        for (status, outage) in [(500, true), (503, true), (429, true), (401, false), (404, false)] {
            let answer = get(&format!("{base}/{status}")).await.unwrap();
            let error = http::check_status(answer).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("Request failed with status code {status}")
            );
            assert_eq!(http::is_outage(&error), outage, "{status}");
            errors.push(error);
        }
        let closed = get("http://127.0.0.1:1").await.unwrap_err().into();
        assert!(http::is_outage(&closed));
        let answer = get(&format!("{base}/200")).await.unwrap();
        let no_json = answer.json::<serde_json::Value>().await.unwrap_err().into();
        assert!(!http::is_outage(&no_json));
        assert!(!http::is_outage(&anyhow::anyhow!("Session expired")));

        let (down, expired) = (Some(&errors[0]), Some(&errors[3]));
        let mut outage = false;
        for (step, (scan, ended)) in [
            (down, false),
            (None, false),
            (down, false),
            // It may be the session that makes the bank fail.
            (down, true),
            (None, false),
            (expired, true),
            (down, false),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(session_ended(scan, &mut outage), ended, "{step}");
        }
    }
}
