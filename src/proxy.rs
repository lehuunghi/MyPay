use crate::error::{AppError, Result};
use crate::payment_config::PaymentConfig;
use serde::{Deserialize, Deserializer};
use serde_norway::Value;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

#[derive(Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ProxyConfig {
    pub name: String,
    pub schema: String,
    pub ip: String,
    #[serde(deserialize_with = "crate::gates::config::text_or_number")]
    pub port: String,
    #[serde(deserialize_with = "text")]
    pub username: String,
    #[serde(deserialize_with = "text")]
    pub password: String,
    #[serde(deserialize_with = "text")]
    pub change_url: String,
    #[serde(deserialize_with = "seconds")]
    pub change_interval_in_sec: f64,
}

/// Blank and unquoted numeric values are common in hand-written files.
fn text<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(String::new()),
        Value::String(text) => Ok(text),
        Value::Number(number) => Ok(number.to_string()),
        _ => Err(serde::de::Error::custom("expected a string or a number")),
    }
}
fn seconds<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
    // Not "inf" either, which no Duration can hold.
    let seconds = text(d)?.trim().parse().ok();
    Ok(seconds
        .filter(|s| Duration::try_from_secs_f64(*s).is_ok())
        .unwrap_or(0.0))
}

// Hand-written so a log line can never show the password.
impl std::fmt::Debug for ProxyConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ProxyConfig({})", self.name)
    }
}

impl ProxyConfig {
    /// scheme://ip:port, without credentials.
    pub fn server(&self) -> String {
        let ip = match self.ip.parse::<std::net::Ipv6Addr>() {
            Ok(ip) => format!("[{ip}]"),
            Err(_) => self.ip.clone(),
        };
        format!("{}://{ip}:{}", self.schema.trim().to_ascii_lowercase(), self.port)
    }

    /// Written percent-encoded in config.yml when they hold special characters.
    pub fn credentials(&self) -> Option<(String, String)> {
        let plain = |text| {
            let text = percent_encoding::percent_decode_str(text);
            text.decode_utf8_lossy().into_owned()
        };
        (!self.username.is_empty() || !self.password.is_empty())
            .then(|| (plain(&self.username), plain(&self.password)))
    }
}

/// The HTTP library leaves a proxy of any other kind out without a word.
const SCHEMAS: [&str; 6] = ["http", "https", "socks4", "socks4a", "socks5", "socks5h"];

/// Proxies from config.yml, loaded once at startup.
#[derive(Default)]
pub struct Proxies {
    /// Each with the time of its last new IP. Locked while asking for one, so that no other bank
    /// uses the proxy in the middle of a change.
    items: Vec<(ProxyConfig, Mutex<Option<Instant>>)>,
}

impl Proxies {
    pub fn load(config: &PaymentConfig) -> Result<Self> {
        Ok(Self::new(config.typed_section("proxies")?))
    }

    pub fn new(items: Vec<ProxyConfig>) -> Self {
        Self {
            items: items.into_iter().map(|proxy| (proxy, Mutex::default())).collect(),
        }
    }

    /// The proxy, after asking its provider for a new IP when that is due. An unknown or wrongly
    /// written one is an error: without it the bank would see the address that the proxy hides.
    pub async fn get(&self, name: Option<&str>) -> Result<Option<ProxyConfig>> {
        let Some(name) = name.filter(|name| !name.is_empty()) else {
            return Ok(None);
        };
        let (proxy, changed_at) = self
            .items
            .iter()
            .find(|(proxy, _)| proxy.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| AppError::internal(format!("There is no proxy {name} in config.yml")))?;
        if !SCHEMAS.contains(&proxy.schema.trim().to_ascii_lowercase().as_str()) {
            return Err(AppError::internal(format!(
                "The schema of proxy {name} in config.yml must be http, https, socks4 or socks5"
            )));
        }
        if !proxy.change_url.is_empty() && proxy.change_interval_in_sec > 0.0 {
            let mut changed_at = changed_at.lock().await;
            let last = changed_at.get_or_insert_with(Instant::now);
            if last.elapsed() > Duration::from_secs_f64(proxy.change_interval_in_sec) {
                *last = Instant::now();
                let result = async {
                    let request = crate::http::client(None)?.get(&proxy.change_url);
                    // The address often holds the key of the account at the provider.
                    crate::http::check_status(request.send().await.map_err(wreq::Error::without_uri)?)
                };
                match result.await {
                    Ok(_) => tracing::info!("Refresh ip of proxy {} success", proxy.name),
                    Err(error) => {
                        tracing::error!("Error while refresh ip of proxy {}: {error}", proxy.name)
                    }
                }
            }
        }
        Ok(Some(proxy.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_unknown_proxy_is_an_error() {
        let proxy = ProxyConfig {
            name: "home".into(),
            schema: "http".into(),
            ..Default::default()
        };
        let proxies = Proxies::new(vec![proxy]);
        assert!(proxies.get(None).await.unwrap().is_none());
        assert_eq!(proxies.get(Some("Home")).await.unwrap().unwrap().name, "home");
        assert!(proxies.get(Some("hoem")).await.is_err());
    }

    #[tokio::test]
    async fn a_wrongly_written_proxy_never_lets_a_request_through() {
        let page = crate::browser::tests::serve(axum::Router::new().fallback(|| async { "direct" })).await;
        for (schema, ip, server) in [
            ("", "127.0.0.1", None),
            ("htp", "127.0.0.1", None),
            ("SOCKS5", "127.0.0.1", Some("socks5://127.0.0.1:1")),
            ("http", "", Some("http://:1")),
            ("http", "::1", Some("http://[::1]:1")),
        ] {
            let proxies = Proxies::new(vec![ProxyConfig {
                name: "home".into(),
                schema: schema.into(),
                ip: ip.into(),
                port: "1".into(),
                ..Default::default()
            }]);
            let proxy = proxies.get(Some("home")).await.ok().flatten();
            assert_eq!(proxy.as_ref().map(ProxyConfig::server).as_deref(), server);
            if let Some(client) = proxy.and_then(|proxy| crate::http::client(Some(&proxy)).ok()) {
                assert!(client.get(&page).send().await.is_err(), "{schema} {ip}");
            }
        }
    }

    #[test]
    fn a_password_without_a_username_is_sent_too() {
        let proxy = ProxyConfig {
            password: "p%40ss".into(),
            ..Default::default()
        };
        assert_eq!(proxy.credentials(), Some(("".into(), "p@ss".into())));
        assert_eq!(ProxyConfig::default().credentials(), None);
    }

    #[tokio::test]
    async fn nobody_uses_a_proxy_while_its_address_changes() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        static CHANGES: AtomicUsize = AtomicUsize::new(0);
        static DONE: AtomicBool = AtomicBool::new(false);
        let change = || async {
            CHANGES.fetch_add(1, SeqCst);
            tokio::time::sleep(Duration::from_millis(200)).await;
            DONE.store(true, SeqCst);
        };
        let base = crate::browser::tests::serve(axum::Router::new().fallback(change)).await;
        let proxies = Proxies::new(vec![ProxyConfig {
            name: "home".into(),
            schema: "http".into(),
            change_url: base,
            change_interval_in_sec: 0.3,
            ..Default::default()
        }]);
        proxies.get(Some("home")).await.unwrap();
        tokio::time::sleep(Duration::from_millis(350)).await;
        let bank = || async {
            proxies.get(Some("home")).await.unwrap();
            assert!(DONE.load(SeqCst));
        };
        tokio::join!(bank(), bank());
        assert_eq!(CHANGES.load(SeqCst), 1);
    }

    #[tokio::test]
    async fn reads_hand_written_entries_and_logs_in() {
        use axum::http::{HeaderMap, StatusCode};
        let base =
            crate::browser::tests::serve(axum::Router::new().fallback(|headers: HeaderMap| async move {
                let known = headers
                    .get("proxy-authorization")
                    .is_some_and(|login| login == "Basic dXNlcjpwQHNz");
                if known {
                    StatusCode::OK
                } else {
                    StatusCode::PROXY_AUTHENTICATION_REQUIRED
                }
            }))
            .await;
        let port = base.rsplit(':').next().unwrap();
        let yaml = format!("{{name: p, schema: http, ip: 127.0.0.1, port: {port}, username: user, password: p%40ss, change_url: , change_interval_in_sec: '1800'}}");
        let mut proxy: ProxyConfig = serde_norway::from_str(&yaml).unwrap();
        assert_eq!(proxy.change_interval_in_sec, 1800.0);
        let get = |proxy: &ProxyConfig| {
            crate::http::client(Some(proxy))
                .unwrap()
                .get("http://bank.test/")
                .send()
        };
        assert_eq!(get(&proxy).await.unwrap().status(), 200);
        proxy.password = "wrong".into();
        assert_eq!(get(&proxy).await.unwrap().status(), 407);

        let blank: ProxyConfig = serde_norway::from_str("{name: p, username: , password: 123456}").unwrap();
        assert_eq!((blank.username.as_str(), blank.password.as_str()), ("", "123456"));
        // No Duration can hold these.
        for number in ["inf", "'1e300'", "-1", "nan"] {
            let proxy: ProxyConfig =
                serde_norway::from_str(&format!("{{change_interval_in_sec: {number}}}")).unwrap();
            assert_eq!(proxy.change_interval_in_sec, 0.0, "{number}");
        }
    }
}
