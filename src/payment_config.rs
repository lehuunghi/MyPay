//! Reads and writes config.yml.
use crate::error::{AppError, Result};
use crate::secrets::{KeyPlace, Vault};
use serde::de::DeserializeOwned;
use serde_norway::{Mapping, Value};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone)]
pub struct PaymentConfig {
    path: PathBuf,
    write_lock: Arc<tokio::sync::Mutex<()>>,
    /// None writes the secrets as they are.
    vault: Option<Arc<Vault>>,
}

/// What config.yml holds as `{encrypted: ...}`. A value written by hand is encrypted at the next
/// start. Version 0.2.3 and earlier refuse such a file, and so never send the text to a bank.
const SECRETS: [(&str, &[&str]); 5] = [
    ("gateways", &["login_id", "password", "token", "device_id"]),
    ("webhooks", &["token"]),
    ("sites", &["token", "signing_key"]),
    ("bots", &["token", "password"]),
    ("proxies", &["password", "change_url"]),
];

impl PaymentConfig {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            write_lock: Arc::default(),
            vault: None,
        }
    }

    pub(crate) fn merchant_vault(&self) -> Result<&Vault> {
        self.vault.as_deref().ok_or_else(|| {
            AppError::conflict("Configuration encryption is required for two-factor authentication")
        })
    }

    pub fn with_key(mut self, place: Option<KeyPlace>) -> Self {
        self.vault = place.map(|place| Arc::new(Vault::new(place)));
        self
    }

    /// Encrypts what an earlier version or the owner wrote. The file is only written if needed,
    /// because that removes its comments.
    pub async fn protect(&self) -> Result<()> {
        let Some(vault) = &self.vault else {
            return Ok(());
        };
        let _guard = self.write_lock.lock().await;
        let mut found = false;
        let mut config = self.read_file()?;
        for_secrets(&mut config, |_, value| {
            found |= is_plain(value);
            Ok(())
        })?;
        if !found {
            return Ok(());
        }
        vault.prepare().map_err(|error| {
            AppError::internal(format!("Could not use the key in {}: {error:#}", vault.place))
        })?;
        self.write(&self.read()?)
    }

    /// For another computer or an earlier version. The next start encrypts again.
    pub async fn unprotect(&self) -> Result<()> {
        let _guard = self.write_lock.lock().await;
        self.write_file(&self.read()?)
    }

    fn read(&self) -> Result<Mapping> {
        let mut config = self.read_file()?;
        for_secrets(&mut config, |field, value| {
            let Some(text) = encrypted(value) else {
                return Ok(());
            };
            let plain = match &self.vault {
                Some(vault) => vault
                    .decrypt(field, text)
                    .map_err(|error| format!("{error:#} ({})", vault.place)),
                None => Err("there is no key".to_owned()),
            };
            let plain = plain.and_then(|json| {
                serde_json::from_slice::<Value>(&json).map_err(|_| "the value is damaged".to_owned())
            });
            *value = plain.map_err(|reason| {
                AppError::internal(format!(
                    "Could not decrypt {field} in config.yml: {reason}. Put the right key back, or write the value again in place of {{encrypted: ...}}"
                ))
            })?;
            Ok(())
        })?;
        Ok(config)
    }

    fn read_file(&self) -> Result<Mapping> {
        let text = std::fs::read_to_string(&self.path).map_err(|error| {
            AppError::internal(format!("Could not read {}: {error}", self.path.display()))
        })?;
        match serde_norway::from_str(&text) {
            Ok(Value::Mapping(config)) => Ok(config),
            Ok(Value::Null) => Ok(Mapping::new()),
            Ok(_) => Err(AppError::internal("config.yml has an invalid structure")),
            Err(error) => {
                // Only the position: the parser may quote a line holding a password.
                let place = error
                    .location()
                    .map(|at| format!(" at line {}, column {}", at.line(), at.column()))
                    .unwrap_or_default();
                Err(AppError::internal(format!(
                    "config.yml has a syntax error{place}"
                )))
            }
        }
    }

    /// Entries of `bots`, `webhooks`, `gateways` or `proxies`, in file order,
    /// each with its key added as `name`.
    pub fn section(&self, key: &str) -> Result<Vec<Value>> {
        let config = self.read()?;
        check_section(&config, key)?;
        let Some(Value::Mapping(entries)) = config.get(key) else {
            return Ok(vec![]);
        };
        entries
            .iter()
            .map(|(name, entry)| named(&key_text(name), entry))
            .collect()
    }

    pub fn typed_section<T: DeserializeOwned>(&self, key: &str) -> Result<Vec<T>> {
        let entries = self.section(key)?;
        entries.into_iter().map(|entry| typed(key, entry)).collect()
    }

    /// An entry of `settings`, which the dashboard writes.
    pub fn setting<T: DeserializeOwned>(&self, name: &str) -> Result<Option<T>> {
        let entries = self.section("settings")?;
        let entry = entries
            .into_iter()
            .find(|entry| entry.get("name").and_then(Value::as_str) == Some(name));
        entry.map(|entry| typed("settings", entry)).transpose()
    }

    /// Whether the file has this entry, perhaps written by hand since the start.
    pub fn has(&self, section: &str, name: &str) -> Result<bool> {
        let entries = self.section(section)?;
        Ok(entries
            .iter()
            .any(|entry| entry.get("name").and_then(Value::as_str) == Some(name)))
    }

    pub fn gateway(&self, name: &str) -> Result<Option<Value>> {
        let config = self.read()?;
        let gateways = config.get("gateways").and_then(Value::as_mapping);
        let entry = gateways.and_then(|gateways| gateways.get(find_key(gateways, name)));
        entry.map(|entry| named(name, entry)).transpose()
    }

    /// Adds or replaces an entry (without its `name`), or removes it when None.
    pub async fn set(&self, section: &str, name: &str, entry: Option<Mapping>) -> Result<()> {
        let _guard = self.write_lock.lock().await;
        let mut config = self.read()?;
        check_section(&config, section)?;
        if !matches!(config.get(section), Some(Value::Mapping(_))) {
            config.insert(section.into(), Value::Mapping(Mapping::new()));
        }
        let entries = config[section].as_mapping_mut().expect("inserted above");
        let key = find_key(entries, name);
        match entry {
            Some(mut entry) => {
                entry.shift_remove("name");
                entries.insert(key, Value::Mapping(entry));
            }
            None => {
                entries.shift_remove(&key);
            }
        }
        self.write(&config)
    }

    fn write(&self, config: &Mapping) -> Result<()> {
        let Some(vault) = &self.vault else {
            return self.write_file(config);
        };
        // Saving a bank must work without a key too, as it did before there was one. Nothing in
        // the file is encrypted then, or reading it would have failed.
        if let Err(error) = vault.prepare() {
            tracing::warn!(
                "Passwords in config.yml are not encrypted, no key in {}: {error:#}",
                vault.place
            );
            return self.write_file(config);
        }
        let mut config = config.clone();
        for_secrets(&mut config, |field, value| {
            if is_plain(value) {
                // As JSON, because a password of digits may be written as a number.
                let text = serde_json::to_vec(value)
                    .map_err(anyhow::Error::from)
                    .and_then(|json| vault.encrypt(field, &json))
                    .map_err(|error| {
                        AppError::internal(format!("Could not encrypt config.yml: {error:#}"))
                    })?;
                *value = Value::Mapping(Mapping::from_iter([("encrypted".into(), text.into())]));
            }
            Ok(())
        })?;
        self.write_file(&config)
    }

    /// Temporary file, then rename: a crash cannot leave half a config.
    fn write_file(&self, config: &Mapping) -> Result<()> {
        let fail = |error: std::io::Error| {
            AppError::internal(format!("Could not write {}: {error}", self.path.display()))
        };
        let text = serde_norway::to_string(config)
            .map_err(|error| AppError::internal(format!("Could not write config.yml: {error}")))?;
        let temporary = self
            .path
            .with_extension(format!("yml.{}.tmp", std::process::id()));
        let written =
            write_private(&temporary, text.as_bytes()).and_then(|()| std::fs::rename(&temporary, &self.path));
        if written.is_err() {
            // It holds every password.
            let _ = std::fs::remove_file(&temporary);
        }
        written.map_err(fail)
    }
}

/// Calls `change` with the name of each field in `SECRETS`, like `gateways.password`, and its value.
fn for_secrets(config: &mut Mapping, mut change: impl FnMut(&str, &mut Value) -> Result<()>) -> Result<()> {
    for (section, fields) in SECRETS {
        let Some(Value::Mapping(entries)) = config.get_mut(section) else {
            continue;
        };
        for entry in entries.values_mut().filter_map(Value::as_mapping_mut) {
            for field in fields {
                if let Some(value) = entry.get_mut(*field) {
                    change(&format!("{section}.{field}"), value)?;
                }
            }
        }
    }
    Ok(())
}

fn encrypted(value: &Value) -> Option<&str> {
    value.as_mapping()?.get("encrypted")?.as_str()
}

fn is_plain(value: &Value) -> bool {
    value.is_number() || value.as_str().is_some_and(|text| !text.is_empty())
}

/// A list, the other way to write several entries, must be neither ignored nor overwritten.
fn check_section(config: &Mapping, key: &str) -> Result<()> {
    match config.get(key) {
        None | Some(Value::Null | Value::Mapping(_)) => Ok(()),
        Some(Value::Sequence(list)) if list.is_empty() => Ok(()),
        Some(_) => Err(AppError::internal(format!(
            "config.yml: {key} has an invalid structure, write each entry as \"name: {{...}}\""
        ))),
    }
}

fn typed<T: DeserializeOwned>(section: &str, entry: Value) -> Result<T> {
    let name = entry
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("?")
        .to_string();
    serde_norway::from_value(entry)
        .map_err(|error| AppError::internal(format!("config.yml is invalid: {error} on {section}.{name}")))
}

/// Creates a file only its owner can read (on Unix), or takes one from everyone else.
pub fn open_private(path: &Path, options: &mut OpenOptions) -> std::io::Result<File> {
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(options, 0o600);
    let file = options.create(true).open(path)?;
    // The mode above only counts for a new file. Some mounted folders do not allow this.
    #[cfg(unix)]
    let _ = file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600));
    Ok(file)
}

pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = open_private(path, OpenOptions::new().write(true).truncate(true))?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn key_text(key: &Value) -> String {
    match key {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(value) => value.to_string(),
        _ => String::new(),
    }
}

/// The key as written in the file, where `123:` is a number.
fn find_key(entries: &Mapping, name: &str) -> Value {
    let mut keys = entries.keys();
    keys.find(|key| key_text(key) == name)
        .cloned()
        .unwrap_or_else(|| name.into())
}

fn named(name: &str, entry: &Value) -> Result<Value> {
    let Value::Mapping(entry) = entry else {
        return Err(AppError::internal(format!(
            "config.yml: entry {name} has an invalid structure"
        )));
    };
    let mut result = entry.clone();
    result.insert("name".into(), name.into());
    Ok(Value::Mapping(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn keeps_other_entries_and_order_when_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            "bots: {}\ngateways:\n  b:\n    type: 'TPBANK'\n    password: '0123'\n  a:\n    type: 'OCB'\nextra: 1\n",
        )
        .unwrap();
        let config = PaymentConfig::new(&path);
        let entry: Mapping = serde_norway::from_str("name: x\nurl: 'http://a'\ntoken: '123'").unwrap();
        config.set("webhooks", "hook_1", Some(entry)).await.unwrap();

        let gateways = config.section("gateways").unwrap();
        assert_eq!(gateways[0]["name"], "b");
        assert_eq!(gateways[0]["password"], "0123");
        assert_eq!(gateways[1]["name"], "a");
        let hooks = config.section("webhooks").unwrap();
        assert_eq!(hooks[0]["token"], "123");
        assert_eq!(hooks[0]["name"], "hook_1");
        assert!(std::fs::read_to_string(&path).unwrap().contains("extra: 1"));

        config.set("webhooks", "hook_1", None).await.unwrap();
        assert!(config.section("webhooks").unwrap().is_empty());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[tokio::test]
    async fn a_section_written_as_a_list_is_neither_ignored_nor_lost() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yml");
        let text = "webhooks:\n  - {name: shop, url: 'http://a'}\nbots:\nproxies: []\n";
        std::fs::write(&path, text).unwrap();
        let config = PaymentConfig::new(&path);
        assert!(config.section("webhooks").is_err());
        assert!(config
            .set("webhooks", "hook_1", Some(Mapping::new()))
            .await
            .is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        for empty in ["bots", "proxies", "gateways"] {
            assert!(config.section(empty).unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn secrets_are_encrypted_in_the_file_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yml");
        let text = "# mine
gateways:
  b: {type: TPBANK, login_id: login-1, password: 'pass-1', device_id: device-1, account: '456'}
  a: {type: VCBBANK, password: 123456789, token: ''}
webhooks:
  hook: {url: 'http://a', token: hook-token}
bots:
  mail: {type: EMAIL, password: mail-pass}
proxies:
  p: {username: user, password: proxy-pass, change_url: 'http://change-key'}
";
        std::fs::write(&path, text).unwrap();
        let plain = PaymentConfig::new(&path).read().unwrap();
        let file = || std::fs::read_to_string(&path).unwrap();
        let place = KeyPlace::File(dir.path().join("key"));
        let config = PaymentConfig::new(&path).with_key(Some(place.clone()));
        config.protect().await.unwrap();
        let protected = file();
        for secret in [
            "login-1",
            "pass-1",
            "device-1",
            "123456789",
            "hook-token",
            "mail-pass",
            "proxy-pass",
            "change-key",
        ] {
            assert!(!protected.contains(secret), "{secret} in {protected}");
        }
        assert!(
            protected.contains("456") && protected.contains("http://a") && protected.contains("token: ''")
        );
        assert_eq!(config.read().unwrap(), plain);
        // Nothing left to do: the file, and comments added since, stay as they are.
        std::fs::write(&path, format!("# new\n{protected}")).unwrap();
        config.protect().await.unwrap();
        assert_eq!(file(), format!("# new\n{protected}"));

        // After a restart, a change on the dashboard and one by hand.
        let config = PaymentConfig::new(&path).with_key(Some(place.clone()));
        let entry: Mapping = serde_norway::from_str("url: 'http://b'\ntoken: second-token").unwrap();
        config.set("webhooks", "second", Some(entry)).await.unwrap();
        assert!(!file().contains("second-token"));
        assert_eq!(config.section("webhooks").unwrap()[1]["token"], "second-token");
        assert_eq!(config.section("webhooks").unwrap()[0]["token"], "hook-token");
        config.set("webhooks", "second", None).await.unwrap();

        // For an earlier version, which has no key.
        config.unprotect().await.unwrap();
        assert_eq!(PaymentConfig::new(&path).read().unwrap(), plain);
        config.protect().await.unwrap();

        // Without the key nothing is lost, sent or replaced.
        let before = file();
        std::fs::rename(dir.path().join("key"), dir.path().join("lost")).unwrap();
        for config in [
            PaymentConfig::new(&path).with_key(Some(place)),
            PaymentConfig::new(&path),
        ] {
            let error = config.section("gateways").unwrap_err();
            assert!(
                error.message.contains("Could not decrypt gateways.login_id"),
                "{error}"
            );
            assert!(config.set("webhooks", "hook", None).await.is_err());
            assert!(config.unprotect().await.is_err());
        }
        assert_eq!(file(), before);
        assert!(!dir.path().join("key").exists());
    }

    #[tokio::test]
    async fn banks_can_be_saved_where_no_key_can_be_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yml");
        let text = "# mine\ngateways:\n  a: {password: secret}\n";
        std::fs::write(&path, text).unwrap();
        // A file where the folder of the key should be.
        let place = KeyPlace::File(path.join("key"));
        let config = PaymentConfig::new(&path).with_key(Some(place));
        assert!(config.protect().await.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        config.set("gateways", "b", Some(Mapping::new())).await.unwrap();
        assert_eq!(config.section("gateways").unwrap()[0]["password"], "secret");
    }

    #[test]
    fn a_failed_write_leaves_no_copy_of_the_passwords() {
        let dir = tempfile::tempdir().unwrap();
        // Nothing can take the place of a folder that is not empty.
        let path = dir.path().join("config.yml");
        std::fs::create_dir_all(path.join("folder")).unwrap();
        assert!(PaymentConfig::new(&path).write(&Mapping::new()).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn syntax_errors_do_not_quote_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(&path, "gateways:\n  a:\n    password: 'secret\n").unwrap();
        let error = PaymentConfig::new(&path).section("gateways").unwrap_err();
        assert!(!error.message.contains("secret"), "{error}");
    }

    #[tokio::test]
    async fn entries_with_a_numeric_key_can_be_changed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yml");
        std::fs::write(
            &path,
            "webhooks:\n  123: {url: old}\ngateways:\n  456: {type: OCB}\n",
        )
        .unwrap();
        let config = PaymentConfig::new(&path);
        assert!(config.gateway("456").unwrap().is_some());
        let entry: Mapping = serde_norway::from_str("url: new").unwrap();
        config.set("webhooks", "123", Some(entry)).await.unwrap();
        let hooks = config.section("webhooks").unwrap();
        assert_eq!((hooks.len(), &hooks[0]["url"]), (1, &Value::from("new")));
        config.set("webhooks", "123", None).await.unwrap();
        assert!(config.section("webhooks").unwrap().is_empty());
    }
}
