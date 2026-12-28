use anyhow::{bail, Context, Result};
use async_trait::async_trait;

/// Reads captcha images of MB Bank and ACB. VCB uses its built-in model.
#[async_trait]
pub trait CaptchaSolver: Send + Sync {
    /// False when nothing is set up, so the owner types the captchas.
    fn available(&self) -> bool {
        true
    }
    async fn solve(&self, base64_image: &str) -> Result<String>;
}

/// POST {base_url}/resolver with form field `body`; the answer is `OK|text`.
pub struct HttpCaptchaSolver {
    pub base_url: Option<String>,
}

#[async_trait]
impl CaptchaSolver for HttpCaptchaSolver {
    fn available(&self) -> bool {
        self.base_url.is_some()
    }
    async fn solve(&self, base64_image: &str) -> Result<String> {
        let base_url = self
            .base_url
            .as_deref()
            .context("This bank needs a captcha service: set CAPTCHA_API_BASE_URL")?;
        let answer = crate::http::client(None)?
            .post(format!("{base_url}/resolver"))
            .form(&[("body", base64_image)])
            .send()
            .await
            .map_err(wreq::Error::without_uri)?
            .text()
            .await
            .map_err(wreq::Error::without_uri)?;
        match answer.split_once('|') {
            Some((status, text)) if status.contains("OK") => {
                Ok(text.split('|').next().unwrap_or_default().to_string())
            }
            _ => bail!("Captcha error {}", answer.chars().take(200).collect::<String>()),
        }
    }
}
