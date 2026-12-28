use crate::secrets::KeyPlace;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::time::Duration;
use subtle::ConstantTimeEq;

/// Everything read from the environment, checked once at startup. Not Debug, so that its password
/// and token cannot get into a log.
#[derive(Clone)]
pub struct Settings {
    /// Address to listen on; only this computer unless MYPAY_HOST says otherwise.
    pub host: Ipv4Addr,
    pub port: u16,
    /// Folder holding config.yml, mypay.env and mypay.db.
    pub config_path: PathBuf,
    /// Encrypts the secrets in config.yml. Only the program sets it, so that tests and the
    /// embedded version never touch the key of this computer.
    pub config_key: Option<KeyPlace>,
    /// Saved browser profiles and trusted device ids.
    pub browser_data_dir: PathBuf,
    /// Captcha service for MB Bank and ACB: POST {url}/resolver.
    pub captcha_api_base_url: Option<String>,
    pub service_domain: Option<String>,
    pub gateway_auto_cron: bool,
    pub gateway_prelogin: bool,
    pub simulator: bool,
    /// `mypay install` only: do not let this computer go to sleep by itself.
    pub keep_awake: bool,
    pub techcombank_headless: bool,
    pub techcombank_login_timeout: Duration,
    pub acb_manual_login: bool,
    pub payment_check_timeout: Duration,
    pub payment_check_interval: Duration,
    pub payment_check_max_attempts: u32,
    /// Zero turns the fast scan off.
    pub payment_fast_scan_interval: Duration,
    pub gateway_api_token: String,
    pub cf_access_team_domain: Option<String>,
    pub cf_access_aud: Option<String>,
    pub plan_reminders: bool,
    pub admin_totp: Option<totp_rs::Totp>,
    pub admin_password: Option<String>,
    pub staff_password: Option<String>,
    pub accountant_password: Option<String>,
    pub webhook_signing_keys: HashMap<String, String>,
    pub backup_dir: Option<PathBuf>,
    pub admin_auth_disabled: bool,
}

/// How often the banks are read. The environment gives the first values; the
/// dashboard keeps its own under `settings.scan` in config.yml.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScanSettings {
    /// While a payment is expected. Zero turns it off.
    pub order_interval_in_sec: f64,
    /// Read every bank all the time, even without a payment request.
    pub continuous: bool,
    /// None: the `repeat_interval_in_sec` of each gateway.
    pub continuous_interval_in_sec: Option<f64>,
}

impl ScanSettings {
    /// Reading faster than this gains nothing and can get an account locked.
    pub fn check(&self) -> std::result::Result<(), &'static str> {
        let order = self.order_interval_in_sec;
        if order != 0.0 && !(3.0..=60.0).contains(&order) {
            return Err("The interval while an order waits must be from 3 to 60 seconds");
        }
        if self
            .continuous_interval_in_sec
            .is_some_and(|seconds| !(5.0..=3600.0).contains(&seconds))
        {
            return Err("The interval of continuous scans must be from 5 to 3600 seconds");
        }
        Ok(())
    }
}

impl Settings {
    pub fn scan_settings(&self) -> ScanSettings {
        ScanSettings {
            order_interval_in_sec: self.payment_fast_scan_interval.as_secs_f64(),
            continuous: self.gateway_auto_cron,
            continuous_interval_in_sec: None,
        }
    }

    pub fn from_vars(vars: &HashMap<String, String>) -> Result<Self> {
        let text = |key: &str| {
            vars.get(key)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        };
        let flag = |key: &str, default: bool| match text(key).as_deref() {
            None => Ok(default),
            Some("true") => Ok(true),
            Some("false") => Ok(false),
            Some(_) => bail!("{key} must be true or false"),
        };
        let number = |key: &str, default: f64, min: f64, max: f64| -> Result<f64> {
            let Some(value) = text(key) else {
                return Ok(default);
            };
            match value.parse::<f64>() {
                Ok(value) if value >= min && value <= max => Ok(value),
                _ => bail!("{key} must be a number from {min} to {max}"),
            }
        };
        let seconds = |key: &str, default: f64, min: f64, max: f64| {
            number(key, default, min, max).map(Duration::from_secs_f64)
        };

        let address = address(vars)?;
        let gateway_api_token = text("GATEWAY_API_TOKEN").unwrap_or_default();
        if gateway_api_token.chars().count() < 32 {
            bail!("GATEWAY_API_TOKEN needs at least 32 characters");
        }
        let admin_password = text("ADMIN_PASSWORD");
        if admin_password.as_ref().is_some_and(|p| p.chars().count() < 12) {
            bail!("ADMIN_PASSWORD needs at least 12 characters");
        }

        let admin_totp = if let Some(raw) = text("ADMIN_TOTP_SECRET") {
            if admin_password.is_none()
                || flag("ADMIN_AUTH_DISABLED", false)?
                || (text("CF_ACCESS_AUD").is_some() && text("CF_ACCESS_TEAM_DOMAIN").is_some())
            {
                bail!("ADMIN_TOTP_SECRET requires dashboard password login");
            }
            let secret = totp_rs::Secret::try_from_base32(raw)
                .map_err(|_| anyhow::anyhow!("Invalid ADMIN_TOTP_SECRET"))?;
            if secret.as_bytes().len() < 20 {
                bail!("ADMIN_TOTP_SECRET needs at least 20 random bytes in Base32");
            }
            Some(
                totp_rs::Builder::new()
                    .with_secret(secret)
                    .with_account_name("admin")
                    .build()
                    .map_err(|_| anyhow::anyhow!("Invalid ADMIN_TOTP_SECRET"))?,
            )
        } else {
            None
        };
        let staff_password = text("STAFF_PASSWORD");
        let accountant_password = text("ACCOUNTANT_PASSWORD");
        let mut secrets = vec![gateway_api_token.as_str()];
        secrets.extend(admin_password.as_deref());
        for password in [staff_password.as_deref(), accountant_password.as_deref()]
            .into_iter()
            .flatten()
        {
            if password.chars().count() < 12 || secrets.contains(&password) {
                bail!("Dashboard passwords must be distinct and at least 12 characters");
            }
            if admin_password.is_none()
                || flag("ADMIN_AUTH_DISABLED", false)?
                || (text("CF_ACCESS_AUD").is_some() && text("CF_ACCESS_TEAM_DOMAIN").is_some())
            {
                bail!("Staff accounts require dashboard password login");
            }
            secrets.push(password);
        }
        let webhook_signing_keys: HashMap<String, String> =
            serde_json::from_str(text("WEBHOOK_SIGNING_KEYS").as_deref().unwrap_or("{}"))
                .map_err(|_| anyhow::anyhow!("Invalid WEBHOOK_SIGNING_KEYS JSON"))?;
        let mut signing_keys = std::collections::HashSet::new();
        if webhook_signing_keys
            .values()
            .any(|key| key.len() < 32 || secrets.contains(&key.as_str()) || !signing_keys.insert(key))
        {
            bail!("Use independent webhook signing keys of at least 32 bytes");
        }

        Ok(Self {
            plan_reminders: flag("PLAN_REMINDERS", false)?,
            admin_totp,
            staff_password,
            accountant_password,
            webhook_signing_keys,
            backup_dir: text("MYPAY_BACKUP_DIR").map(PathBuf::from),
            host: *address.ip(),
            port: address.port(),
            config_path: config_path(vars),
            config_key: None,
            browser_data_dir: PathBuf::from(".browser-data"),
            captcha_api_base_url: text("CAPTCHA_API_BASE_URL")
                .map(|url| url.trim_end_matches('/').to_string()),
            service_domain: text("SERVICE_DOMAIN"),
            gateway_auto_cron: flag("GATEWAY_AUTO_CRON", true)?,
            gateway_prelogin: flag("GATEWAY_PRELOGIN", true)?,
            simulator: flag("SIMULATOR", false)?,
            keep_awake: flag("KEEP_AWAKE", true)?,
            techcombank_headless: flag("TECHCOMBANK_HEADLESS", false)?,
            techcombank_login_timeout: Duration::from_millis(number(
                "TECHCOMBANK_LOGIN_TIMEOUT_MS",
                300_000.0,
                1000.0,
                f64::from(u32::MAX),
            )? as u64),
            acb_manual_login: flag("ACB_MANUAL_LOGIN", false)?,
            payment_check_timeout: seconds("PAYMENT_CHECK_TIMEOUT_SEC", 30.0, 1.0, 300.0)?,
            payment_check_interval: seconds("PAYMENT_CHECK_INTERVAL_SEC", 15.0, 1.0, 30.0)?,
            payment_check_max_attempts: number("PAYMENT_CHECK_MAX_ATTEMPTS", 2.0, 1.0, 10.0)? as u32,
            // As in `ScanSettings::check`: off, or from 3 seconds.
            payment_fast_scan_interval: match seconds("PAYMENT_FAST_SCAN_INTERVAL_SEC", 5.0, 0.0, 60.0)? {
                Duration::ZERO => Duration::ZERO,
                interval => interval.max(Duration::from_secs(3)),
            },
            gateway_api_token,
            cf_access_team_domain: text("CF_ACCESS_TEAM_DOMAIN").map(|domain| {
                let domain = domain.strip_prefix("https://").unwrap_or(&domain);
                domain.trim_end_matches('/').to_owned()
            }),
            cf_access_aud: text("CF_ACCESS_AUD"),
            admin_password,
            admin_auth_disabled: flag("ADMIN_AUTH_DISABLED", false)?,
        })
    }

    /// Defaults for tests and for embedding; only the token is made up.
    pub fn for_embedding(config_path: PathBuf) -> Self {
        let mut vars = HashMap::new();
        vars.insert("GATEWAY_API_TOKEN".to_string(), "-".repeat(32));
        let mut settings = Self::from_vars(&vars).expect("built-in defaults are valid");
        settings.config_path = config_path;
        settings.gateway_auto_cron = false;
        settings
    }

    pub fn address(&self) -> SocketAddrV4 {
        SocketAddrV4::new(self.host, self.port)
    }

    pub fn database_path(&self) -> PathBuf {
        self.config_path.with_file_name("mypay.db")
    }
}

/// Where the server listens. The health check needs only this.
pub fn address(vars: &HashMap<String, String>) -> Result<SocketAddrV4> {
    let text = |key, default| match vars.get(key).map(|value| value.trim()) {
        None | Some("") => default,
        Some(value) => value,
    };
    let Ok(host) = text("MYPAY_HOST", "127.0.0.1").parse() else {
        bail!("MYPAY_HOST must be an IPv4 address");
    };
    let Ok(port) = text("PORT", "3001").parse() else {
        bail!("PORT must be a number from 0 to 65535");
    };
    Ok(SocketAddrV4::new(host, port))
}

fn config_path(vars: &HashMap<String, String>) -> PathBuf {
    match vars.get("PAYMENT_CONFIG_PATH") {
        Some(path) if !path.is_empty() => PathBuf::from(path),
        _ => Path::new("config").join("config.yml"),
    }
}

const SETTINGS_HEADER: &str = "# Created by Mypay. Keep this file private.
# Restart Mypay after changing it.
# ADMIN_PASSWORD: opens the dashboard (at least 12 characters).
# GATEWAY_API_TOKEN: your website or app uses it to call the Mypay API.
# SIMULATOR=true: fake transactions for testing. NEVER turn it on when selling for real.
SIMULATOR=false
";

/// Fills `vars` from .env and then <config dir>/mypay.env, whose path it returns.
/// Values already in `vars` always win.
pub fn read_env(cwd: &Path, vars: &mut HashMap<String, String>) -> Result<PathBuf> {
    load_into(&cwd.join(".env"), vars)?;
    let settings_path = cwd.join(config_path(vars)).with_file_name("mypay.env");
    load_into(&settings_path, vars)?;
    Ok(settings_path)
}

/// Makes a fresh install start without hand-written config: `read_env`, then creates
/// config.yml and any missing secret.
pub fn prepare_env(cwd: &Path, vars: &mut HashMap<String, String>) -> Result<()> {
    let settings_path = read_env(cwd, vars)?;
    let config_path = cwd.join(config_path(vars));
    std::fs::create_dir_all(config_path.parent().unwrap_or(cwd))?;
    if !config_path.exists() {
        crate::payment_config::write_private(
            &config_path,
            b"gateways: {}\nwebhooks: {}\nbots: {}\nproxies: {}\n",
        )?;
    }

    let set = |vars: &HashMap<String, String>, key: &str| !is_blank(vars.get(key));
    if vars
        .get("GATEWAY_API_TOKEN")
        .is_some_and(|v| v.starts_with("THAY_BANG_"))
    {
        bail!("GATEWAY_API_TOKEN is still the sample value, which everyone knows. Delete that line from .env and Mypay will create a new token.");
    }

    let mut missing = Vec::new();
    if !set(vars, "GATEWAY_API_TOKEN") {
        missing.push(("GATEWAY_API_TOKEN", random_hex(32)));
    }
    let uses_access = set(vars, "CF_ACCESS_TEAM_DOMAIN") && set(vars, "CF_ACCESS_AUD");
    let auth_disabled = vars.get("ADMIN_AUTH_DISABLED").is_some_and(|v| v == "true");
    if !set(vars, "ADMIN_PASSWORD") && !uses_access && !auth_disabled {
        missing.push(("ADMIN_PASSWORD", random_hex(15)));
    }
    if missing.is_empty() {
        return Ok(());
    }

    let mut text = if settings_path.exists() {
        "\n".to_owned()
    } else {
        format!("{SETTINGS_HEADER}\n")
    };
    for (key, value) in missing.iter().cloned() {
        text.push_str(&format!("{key}={value}\n"));
        vars.insert(key.to_owned(), value);
    }
    // At once and to the disk: half a secret or a lost one would lock the owner out.
    let mut options = std::fs::OpenOptions::new();
    let mut file = crate::payment_config::open_private(&settings_path, options.append(true))?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    let names: Vec<_> = missing.iter().map(|(key, _)| *key).collect();
    let shown = settings_path.strip_prefix(cwd).unwrap_or(&settings_path);
    println!("Created {} in {}", names.join(" and "), shown.display());
    Ok(())
}

/// Settings are read without the spaces around them.
fn is_blank(value: Option<&String>) -> bool {
    value.is_none_or(|value| value.trim().is_empty())
}

fn load_into(path: &Path, vars: &mut HashMap<String, String>) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    for (key, value) in parse_env(&std::fs::read_to_string(path)?) {
        if is_blank(vars.get(key)) {
            vars.insert(key.into(), value.into());
        }
    }
    Ok(())
}

/// Reads .env text the way Node does, so passwords from version 0.1 keep working:
/// no `$NAME` expansion, and `#` starts a comment unless the value is quoted.
// shortcut: values end at the line break and `\n` stays as written, no setting needs either.
fn parse_env(text: &str) -> impl Iterator<Item = (&str, &str)> {
    text.trim_start_matches('\u{feff}').lines().filter_map(|line| {
        let line = line.trim();
        let (key, value) = line.strip_prefix("export ").unwrap_or(line).split_once('=')?;
        let (key, value) = (key.trim(), value.trim());
        if key.is_empty() || key.starts_with('#') {
            return None;
        }
        let quoted = ['"', '\'', '`']
            .iter()
            .find_map(|quote| value.strip_prefix(*quote)?.split_once(*quote));
        let bare = value.split('#').next().unwrap_or_default().trim_end();
        Some((key, quoted.map_or(bare, |(inside, _)| inside)))
    })
}

/// Compares in constant time, hashed first so that not even the length can be measured.
pub fn same_secret(a: &str, b: &str) -> bool {
    Sha256::digest(a).ct_eq(&Sha256::digest(b)).into()
}

pub fn random_hex(bytes: usize) -> String {
    let mut buffer = vec![0u8; bytes];
    getrandom::fill(&mut buffer).expect("the OS provides random bytes");
    hex::encode(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(items: &[(&str, &str)]) -> HashMap<String, String> {
        items
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }
    fn mypay_env(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("config/mypay.env")).unwrap()
    }

    #[test]
    fn a_fresh_install_gets_its_config_and_secrets_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = HashMap::new();
        prepare_env(dir.path(), &mut first).unwrap();
        assert!(dir.path().join("config/config.yml").exists());
        let settings = Settings::from_vars(&first).unwrap();
        assert_eq!(settings.gateway_api_token.len(), 64);
        assert_eq!(settings.admin_password.as_ref().unwrap().len(), 30);
        assert!(!settings.simulator);

        let saved = mypay_env(dir.path());
        let mut second = HashMap::new();
        prepare_env(dir.path(), &mut second).unwrap();
        for key in ["GATEWAY_API_TOKEN", "ADMIN_PASSWORD"] {
            assert_eq!(first[key], second[key]);
        }
        assert_eq!(saved, mypay_env(dir.path()));
    }

    #[test]
    fn reading_the_address_creates_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let mut found = vars(&[("MYPAY_HOST", " 0.0.0.0 ")]);
        read_env(dir.path(), &mut found).unwrap();
        assert_eq!(address(&found).unwrap().to_string(), "0.0.0.0:3001");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);

        std::fs::create_dir(dir.path().join("config")).unwrap();
        std::fs::write(dir.path().join("config/mypay.env"), "PORT=3005\n").unwrap();
        read_env(dir.path(), &mut found).unwrap();
        assert_eq!(address(&found).unwrap().port(), 3005);
    }

    #[test]
    fn a_blank_password_gets_replaced_in_a_private_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config/mypay.env");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "SIMULATOR=false\n").unwrap();
        let mut vars = vars(&[("ADMIN_PASSWORD", "  ")]);
        prepare_env(dir.path(), &mut vars).unwrap();
        let settings = Settings::from_vars(&vars).unwrap();
        assert_eq!(settings.admin_password.unwrap().len(), 30);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn earlier_sources_win() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join(".env"),
            "PORT=3001\nSIMULATOR=true\nADMIN_PASSWORD=\n",
        )
        .unwrap();
        std::fs::create_dir(dir.path().join("config")).unwrap();
        std::fs::write(
            dir.path().join("config/mypay.env"),
            "SIMULATOR=false\nADMIN_PASSWORD='mat khau #1 rat dai'\nGATEWAY_API_TOKEN=abcdefghijabcdefghijabcdefghij12",
        )
        .unwrap();
        let mut vars = vars(&[("PORT", "3002")]);
        prepare_env(dir.path(), &mut vars).unwrap();
        let settings = Settings::from_vars(&vars).unwrap();
        assert_eq!(settings.port, 3002);
        assert!(settings.simulator);
        assert_eq!(settings.admin_password.as_deref(), Some("mat khau #1 rat dai"));
        assert!(
            !mypay_env(dir.path()).contains("\nGATEWAY_API_TOKEN=abcdefghijabcdefghijabcdefghij12\nGATEWAY")
        );
    }

    #[test]
    fn env_files_read_like_node() {
        // Expected values come from util.parseEnv of Node 22.
        let cases = [
            ("A=MatKhauDai$Rat2026", Some(("A", "MatKhauDai$Rat2026"))),
            ("A=mat khau rat dai", Some(("A", "mat khau rat dai"))),
            ("A=abcdefghijkl#mno", Some(("A", "abcdefghijkl"))),
            ("A = spaced  ", Some(("A", "spaced"))),
            ("export A=1", Some(("A", "1"))),
            ("A='mat khau #1'", Some(("A", "mat khau #1"))),
            ("A=\"x # y\" # note", Some(("A", "x # y"))),
            ("A=`it's`", Some(("A", "it's"))),
            ("A=\"no end", Some(("A", "\"no end"))),
            ("A=", Some(("A", ""))),
            ("# A=1", None),
            ("just text", None),
            ("=1", None),
            ("A=x=y", Some(("A", "x=y"))),
            ("A='$X'", Some(("A", "$X"))),
        ];
        for (line, expected) in cases {
            assert_eq!(parse_env(line).next(), expected, "{line}");
        }
        assert_eq!(parse_env("\u{feff}A=1\r\n\r\n# note\r\nB=2").count(), 2);
    }

    #[test]
    fn no_password_is_made_when_another_login_is_used() {
        let dir = tempfile::tempdir().unwrap();
        let mut vars = vars(&[
            ("CF_ACCESS_TEAM_DOMAIN", "a.cloudflareaccess.com"),
            ("CF_ACCESS_AUD", "aud"),
        ]);
        prepare_env(dir.path(), &mut vars).unwrap();
        assert!(!mypay_env(dir.path()).contains("\nADMIN_PASSWORD="));
    }

    #[test]
    fn rejects_unsafe_or_broken_values() {
        let dir = tempfile::tempdir().unwrap();
        let mut sample = vars(&[("GATEWAY_API_TOKEN", "THAY_BANG_CHUOI_NGAU_NHIEN_IT_NHAT_32_KY_TU")]);
        assert!(prepare_env(dir.path(), &mut sample).is_err());

        let token = ("GATEWAY_API_TOKEN", "abcdefghijabcdefghijabcdefghij12");
        let settings = Settings::from_vars(&vars(&[token])).unwrap();
        assert_eq!(settings.address().to_string(), "127.0.0.1:3001");
        for (seconds, expected) in [("0", 0.0), ("1", 3.0), ("4", 4.0)] {
            let fast = ("PAYMENT_FAST_SCAN_INTERVAL_SEC", seconds);
            let scan = Settings::from_vars(&vars(&[token, fast]))
                .unwrap()
                .scan_settings();
            assert_eq!((scan.order_interval_in_sec, scan.check()), (expected, Ok(())));
        }
        for bad in [
            ("GATEWAY_API_TOKEN", "short"),
            ("ADMIN_PASSWORD", "short"),
            ("SIMULATOR", "yes"),
            ("PORT", "abc"),
            ("MYPAY_HOST", "localhost"),
            ("PAYMENT_CHECK_TIMEOUT_SEC", "0"),
            ("PAYMENT_CHECK_MAX_ATTEMPTS", "11"),
        ] {
            assert!(Settings::from_vars(&vars(&[token, bad])).is_err(), "{bad:?}");
        }
    }
}
