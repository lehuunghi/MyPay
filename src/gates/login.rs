//! Logins that need the account owner: typing a captcha or OTP, or approving
//! in the bank app.
use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

const ANSWER_TIMEOUT: Duration = Duration::from_secs(3 * 60);
const CLOSED: &str = "The gateway has been turned off";
pub const LOGIN_REQUIRED: &str = "Login needed: press \"Connect\" on the Banks page";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ChallengeKind {
    Captcha,
    Otp,
    Approve,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoginChallenge {
    pub id: String,
    pub kind: ChallengeKind,
    pub message: String,
    /// data: URL of a captcha
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LoginState {
    pub connected: bool,
    pub connecting: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub challenge: Option<LoginChallenge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Default)]
struct Pending {
    challenge: Option<LoginChallenge>,
    answer: Option<oneshot::Sender<String>>,
}

pub struct Approval {
    closed: CancellationToken,
    deadline: tokio::time::Instant,
}

impl Approval {
    pub async fn wait(&self) -> Result<()> {
        tokio::select! {
            () = tokio::time::sleep(Duration::from_secs(3)) => {}
            () = self.closed.cancelled() => bail!(CLOSED),
        }
        if tokio::time::Instant::now() >= self.deadline {
            bail!("The login was not approved in the bank app, connect again");
        }
        Ok(())
    }
}

/// The owner of a bank account, reachable through the dashboard.
#[derive(Default)]
pub struct Owner {
    pending: Mutex<Pending>,
    closed: CancellationToken,
}

impl Owner {
    pub fn new(closed: CancellationToken) -> Self {
        Self {
            pending: Mutex::default(),
            closed,
        }
    }

    /// Shows a captcha (`image` is a data: URL) or asks for an OTP, and waits.
    pub async fn ask(&self, kind: ChallengeKind, message: &str, image: Option<String>) -> Result<String> {
        let (sender, receiver) = oneshot::channel();
        self.show(kind, message, image, Some(sender));
        let answer = tokio::select! {
            answer = receiver => answer.map_err(|_| anyhow!(CLOSED)),
            () = tokio::time::sleep(ANSWER_TIMEOUT) => Err(anyhow!("Timed out waiting for the code, connect again")),
            () = self.closed.cancelled() => Err(anyhow!(CLOSED)),
        };
        self.clear();
        answer
    }

    pub async fn ask_captcha(&self, base64_image: &str) -> Result<String> {
        // Browsers look at the bytes, so the type does not have to be right.
        let image = format!("data:image/png;base64,{base64_image}");
        self.ask(
            ChallengeKind::Captcha,
            "Enter the characters in the image",
            Some(image),
        )
        .await
    }

    /// Asks for an approval in the bank app. The caller polls the bank, and
    /// calls `Approval::wait` between two polls.
    pub fn approval(&self, message: &str) -> Approval {
        self.show(ChallengeKind::Approve, message, None, None);
        Approval {
            closed: self.closed.clone(),
            deadline: tokio::time::Instant::now() + ANSWER_TIMEOUT,
        }
    }

    pub fn challenge(&self) -> Option<LoginChallenge> {
        self.pending.lock().unwrap().challenge.clone()
    }

    /// False when that question is no longer waiting for an answer.
    pub fn answer(&self, id: &str, value: &str) -> bool {
        let mut pending = self.pending.lock().unwrap();
        if pending
            .challenge
            .as_ref()
            .is_none_or(|challenge| challenge.id != id)
        {
            return false;
        }
        match pending.answer.take() {
            Some(sender) => sender.send(value.to_string()).is_ok(),
            None => false,
        }
    }

    pub fn clear(&self) {
        *self.pending.lock().unwrap() = Pending::default();
    }

    fn show(
        &self,
        kind: ChallengeKind,
        message: &str,
        image: Option<String>,
        answer: Option<oneshot::Sender<String>>,
    ) {
        *self.pending.lock().unwrap() = Pending {
            challenge: Some(LoginChallenge {
                id: uuid::Uuid::new_v4().to_string(),
                kind,
                message: message.to_string(),
                image,
            }),
            answer,
        };
    }
}
