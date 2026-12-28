//! Email through the owner's own mailbox: Gmail or any SMTP server, always encrypted.
use crate::error::{AppError, Result};
use futures::{stream::FuturesOrdered, StreamExt};
use lettre::message::{Mailbox as Address, MultiPart, SinglePart};
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::{AsyncSmtpTransportBuilder, Error};
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use serde::{Deserialize, Serialize};
use std::time::Duration;

type Smtp = AsyncSmtpTransport<Tokio1Executor>;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mailbox {
    /// The sender, and the username unless there is one.
    pub address: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    pub host: String,
    /// 465 is encrypted from the start; any other port has to offer STARTTLS.
    pub port: u16,
    pub to: Vec<String>,
}

impl Mailbox {
    pub fn check(&self) -> Result<()> {
        parse(&self.address)?;
        if self.to.is_empty() || self.to.len() > 20 {
            return Err(AppError::bad_request("Enter 1 to 20 recipients"));
        }
        self.to.iter().try_for_each(|to| parse(to).map(drop))?;
        let allowed = |c: char| c.is_ascii_alphanumeric() || c == '.' || c == '-';
        if self.host.is_empty() || !self.host.chars().all(allowed) || self.port == 0 {
            return Err(AppError::bad_request("The mail server or port is not valid"));
        }
        Ok(())
    }

    pub async fn send(
        &self,
        password: &str,
        subject: &str,
        text: String,
        html: Option<String>,
    ) -> Result<()> {
        let domain = domain_of(&self.address);
        let mut message = Message::builder()
            .from(Address::new(Some("Mypay".into()), parse(&self.address)?))
            .message_id(Some(format!("<{}@{domain}>", uuid::Uuid::new_v4())))
            // A transfer description comes from a stranger: it must stay on one line.
            .subject(subject.split_whitespace().collect::<Vec<_>>().join(" "));
        for to in &self.to {
            message = message.to(Address::new(None, parse(to)?));
        }
        let message = match html {
            Some(html) => message.multipart(MultiPart::alternative_plain_html(text, html)),
            None => message.singlepart(SinglePart::plain(text)),
        }
        .map_err(|_| AppError::internal("Could not write the email"))?;
        let user = self.username.as_deref().unwrap_or(&self.address);
        let server =
            server(&self.host, self.port)?.credentials(Credentials::new(user.into(), password.into()));
        let send = |partial: bool| {
            let server = server.clone().allow_partial_recipients(partial);
            let (server, message) = (server.build::<Tokio1Executor>(), message.clone());
            async move { server.send(message).await }
        };
        let mut sent = send(false).await;
        let code = sent.as_ref().err().and_then(Error::status).map(u16::from);
        if matches!(code, Some(550..=554)) && self.to.len() > 1 {
            // One mailbox that is gone must not keep the news from the others.
            tracing::warn!("The mail server refused a recipient, trying the others alone");
            sent = send(true).await;
        }
        sent.map(drop)
            .map_err(|error| reason(&error, &self.host, self.port))
    }
}

fn parse(address: &str) -> Result<lettre::Address> {
    address
        .parse()
        .map_err(|_| AppError::bad_request(format!("Invalid email address: {address}")))
}

pub fn domain_of(address: &str) -> String {
    address
        .rsplit_once('@')
        .map_or("", |(_, domain)| domain)
        .to_ascii_lowercase()
}

fn server(host: &str, port: u16) -> Result<AsyncSmtpTransportBuilder> {
    #[cfg(test)]
    if host == "127.0.0.1" {
        return Ok(Smtp::builder_dangerous(host).port(port));
    }
    let builder = if port == 465 {
        Smtp::relay(host)
    } else {
        Smtp::starttls_relay(host)
    };
    Ok(builder
        .map_err(|_| AppError::bad_request("The mail server or port is not valid"))?
        .port(port)
        .timeout(Some(Duration::from_secs(20))))
}

/// The server's own words are left out: they can quote the address or the login.
fn reason(error: &Error, host: &str, port: u16) -> AppError {
    AppError::internal(match error.status().map(u16::from) {
        Some(530 | 534 | 535 | 538) => {
            "The mail server refused the login. Check the address and password; Gmail needs an app password"
                .to_owned()
        }
        Some(code) => format!("The mail server refused the email (code {code})"),
        None => format!("Could not reach the mail server {host}:{port}"),
    })
}

/// Finds the server of an address without sending the password anywhere.
pub async fn find_server(domain: &str) -> Result<(String, u16)> {
    let known = match domain {
        "gmail.com" | "googlemail.com" => Some(("smtp.gmail.com", 465)),
        "yahoo.com" | "yahoo.com.vn" => Some(("smtp.mail.yahoo.com", 465)),
        "icloud.com" | "me.com" => Some(("smtp.mail.me.com", 587)),
        "zoho.com" => Some(("smtp.zoho.com", 465)),
        _ => None,
    };
    if let Some((host, port)) = known {
        return Ok((host.into(), port));
    }
    let hosts = ["smtp", "mail"].map(|name| format!("{name}.{domain}"));
    let candidates = hosts
        .iter()
        .flat_map(|host| [(host.clone(), 465), (host.clone(), 587)]);
    let attempts = candidates.map(|(host, port)| async move {
        let connection = async {
            server(&host, port)
                .ok()?
                .build::<Tokio1Executor>()
                .test_connection()
                .await
                .ok()
        };
        let works = tokio::time::timeout(Duration::from_secs(10), connection).await;
        matches!(works, Ok(Some(true))).then_some((host, port))
    });
    // All at once, but the first that works in this order wins.
    let mut attempts: FuturesOrdered<_> = attempts.collect();
    while let Some(found) = attempts.next().await {
        if let Some(server) = found {
            return Ok(server);
        }
    }
    Err(AppError::bad_request(format!(
        "Could not find the mail server of {domain}. Enter it under More options (Google Workspace: smtp.gmail.com)"
    )))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver};

    /// A mail server that accepts the password "right" and reports each message.
    pub async fn fake_server() -> (u16, UnboundedReceiver<String>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (sender, receiver) = unbounded_channel();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let sender = sender.clone();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut lines = BufReader::new(read).lines();
                    let mut message: Option<String> = None;
                    let _ = write.write_all(b"220 fake\r\n").await;
                    while let Ok(Some(line)) = lines.next_line().await {
                        if let Some(text) = &mut message {
                            if line == "." {
                                let _ = sender.send(message.take().unwrap());
                                let _ = write.write_all(b"250 stored\r\n").await;
                            } else {
                                text.push_str(&line);
                                text.push('\n');
                            }
                            continue;
                        }
                        let answer = match line.split(' ').next().unwrap_or_default() {
                            "EHLO" => "250-fake\r\n250 AUTH PLAIN",
                            "AUTH" => {
                                use base64::Engine;
                                let login = line.rsplit(' ').next().unwrap();
                                let login = base64::engine::general_purpose::STANDARD.decode(login);
                                if login.unwrap().ends_with(b"\0right") {
                                    "235 ok"
                                } else {
                                    "535 bad password for me@shop.test"
                                }
                            }
                            "DATA" => {
                                message = Some(String::new());
                                "354 go"
                            }
                            "RCPT" if line.contains("gone@") => "550 no such mailbox",
                            _ => "250 ok",
                        };
                        let _ = write.write_all(format!("{answer}\r\n").as_bytes()).await;
                    }
                });
            }
        });
        (port, receiver)
    }

    pub fn mailbox(port: u16) -> Mailbox {
        Mailbox {
            address: "me@shop.test".into(),
            username: None,
            host: "127.0.0.1".into(),
            port,
            to: vec!["me@shop.test".into(), "staff@shop.test".into()],
        }
    }

    #[tokio::test]
    async fn sends_one_line_subjects_and_explains_a_refused_login() {
        let (port, mut received) = fake_server().await;
        let mailbox = mailbox(port);
        mailbox
            .send("right", "+1 PAY\r\nBcc: x@evil.test", "body".into(), None)
            .await
            .unwrap();
        let message = received.recv().await.unwrap();
        assert!(message.contains("Subject: +1 PAY Bcc: x@evil.test"), "{message}");
        assert!(message.contains("staff@shop.test") && message.contains("@shop.test>"));

        // The others still get it when one mailbox does not exist any more.
        let mut some = mailbox.clone();
        some.to.push("gone@shop.test".into());
        some.send("right", "x", "x".into(), None).await.unwrap();
        assert!(received.recv().await.is_some());
        some.to = vec!["gone@shop.test".into(); 2];
        let error = some.send("right", "x", "x".into(), None).await.unwrap_err();
        assert!(error.message.contains("550"), "{}", error.message);

        let error = mailbox.send("wrong", "x", "x".into(), None).await.unwrap_err();
        assert!(error.message.contains("refused the login"));
        assert!(!error.message.contains("me@shop.test"));
    }

    #[tokio::test]
    async fn never_sends_without_encryption() {
        let (port, mut received) = fake_server().await;
        // Any name but the one of the test above.
        let mailbox = Mailbox {
            host: "localhost".into(),
            ..mailbox(port)
        };
        assert!(mailbox.send("right", "x", "x".into(), None).await.is_err());
        assert!(received.try_recv().is_err());
    }

    #[tokio::test]
    async fn addresses_and_known_servers() {
        let mut mailbox = mailbox(465);
        mailbox.check().unwrap();
        mailbox.host = "smtp.shop.test/x".into();
        assert!(mailbox.check().is_err());
        mailbox.host = "smtp.shop.test".into();
        mailbox.to = vec!["not an address".into()];
        assert!(mailbox.check().is_err());
        assert_eq!(domain_of("Me@Shop.TEST"), "shop.test");
        assert_eq!(find_server("gmail.com").await.unwrap().0, "smtp.gmail.com");
    }
}
