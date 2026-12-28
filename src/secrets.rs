//! Encrypts the passwords and tokens in config.yml, so that a copy of the file is useless elsewhere.
use aes_gcm::aead::{Aead, Payload};
use aes_gcm::{Aes256Gcm, KeyInit, Nonce};
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::HashMap;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

type Key = [u8; 32];
const NONCE: usize = 12;

/// Where the key is, never next to the file it opens unless Windows protects it.
#[derive(Clone, Debug, PartialEq)]
pub enum KeyPlace {
    File(PathBuf),
    /// A file that only this Windows account can open, on this computer.
    #[cfg(windows)]
    Windows(PathBuf),
    /// The keychain of macOS, through this program (`security`).
    #[cfg(any(target_os = "macos", all(test, unix)))]
    Keychain(PathBuf),
}

impl KeyPlace {
    /// `MYPAY_KEY_FILE`, or the best place this system has. None: nothing can be encrypted.
    #[cfg_attr(not(windows), allow(unused_variables))]
    pub fn find(vars: &HashMap<String, String>, config_path: &Path) -> Option<Self> {
        if let Some(path) = vars.get("MYPAY_KEY_FILE").map(|path| path.trim()) {
            if !path.is_empty() {
                return Some(Self::File(path.into()));
            }
        }
        #[cfg(windows)]
        return Some(Self::Windows(config_path.with_file_name("config.key")));
        #[cfg(target_os = "macos")]
        return Some(Self::Keychain("/usr/bin/security".into()));
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            Some(Self::File(std::env::home_dir()?.join(".config/mypay/config.key")))
        }
    }

    /// None when there is no key yet. A key that cannot be read is an error, so that nothing
    /// replaces it.
    fn load(&self) -> Result<Option<Key>> {
        let text = match self {
            Self::File(path) => match read_file(path)? {
                Some(bytes) => String::from_utf8(bytes).context("the key is damaged")?,
                None => return Ok(None),
            },
            #[cfg(windows)]
            Self::Windows(path) => match read_file(path)? {
                Some(bytes) => String::from_utf8(dpapi::open(&bytes)?).context("the key is damaged")?,
                None => return Ok(None),
            },
            #[cfg(any(target_os = "macos", all(test, unix)))]
            Self::Keychain(program) => match keychain::load(program)? {
                Some(text) => text,
                None => return Ok(None),
            },
        };
        let mut key = Key::default();
        hex::decode_to_slice(text.trim(), &mut key).map_err(|_| anyhow!("the key is damaged"))?;
        Ok(Some(key))
    }

    fn create(&self) -> Result<Key> {
        let mut key = Key::default();
        getrandom::fill(&mut key)?;
        let text = hex::encode(key);
        match self {
            Self::File(path) => create_file(path, text.as_bytes())?,
            #[cfg(windows)]
            Self::Windows(path) => create_file(path, &dpapi::protect(text.as_bytes())?)?,
            #[cfg(any(target_os = "macos", all(test, unix)))]
            Self::Keychain(program) => keychain::store(program, &text)?,
        }
        // What was stored counts: another Mypay may have been faster.
        self.load()?.context("the key was not stored")
    }
}

impl std::fmt::Display for KeyPlace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::File(path) => write!(f, "{}", path.display()),
            #[cfg(windows)]
            Self::Windows(path) => {
                write!(f, "{}, which only this Windows account can open", path.display())
            }
            #[cfg(any(target_os = "macos", all(test, unix)))]
            Self::Keychain(_) => write!(f, "the keychain of this Mac"),
        }
    }
}

/// An empty file is a key that a crash kept from being written, so nothing uses it yet.
fn read_file(path: &Path) -> Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) if bytes.is_empty() => Ok(None),
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// Never replaces a key.
fn create_file(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    if std::fs::metadata(path).is_ok_and(|file| file.len() == 0) {
        std::fs::remove_file(path)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = match options.open(path) {
        Err(error) if error.kind() == ErrorKind::AlreadyExists => return Ok(()),
        file => file?,
    };
    file.write_all(bytes)?;
    Ok(file.sync_all()?)
}

/// The key, read when it is first needed.
pub struct Vault {
    pub place: KeyPlace,
    key: OnceLock<Key>,
}

impl Vault {
    pub fn new(place: KeyPlace) -> Self {
        Self {
            place,
            key: OnceLock::new(),
        }
    }

    /// Makes `encrypt` possible, with a new key if there is none.
    pub fn prepare(&self) -> Result<()> {
        if self.key.get().is_none() {
            let key = match self.place.load()? {
                Some(key) => key,
                None => self.place.create()?,
            };
            let _ = self.key.set(key);
        }
        Ok(())
    }

    /// `field` is where the value belongs: moved to another field, it does not open. Otherwise
    /// someone who may only write the file could have a bank password sent to their webhook.
    pub fn encrypt(&self, field: &str, plain: &[u8]) -> Result<String> {
        self.prepare()?;
        let mut nonce = [0u8; NONCE];
        getrandom::fill(&mut nonce)?;
        let sealed = self
            .cipher()?
            .encrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: plain,
                    aad: field.as_bytes(),
                },
            )
            .map_err(|_| anyhow!("could not encrypt"))?;
        Ok(STANDARD.encode([&nonce[..], &sealed].concat()))
    }

    pub fn decrypt(&self, field: &str, text: &str) -> Result<Vec<u8>> {
        if self.key.get().is_none() {
            match self.place.load()? {
                Some(key) => drop(self.key.set(key)),
                None => bail!("the key is missing"),
            }
        }
        let bytes = STANDARD.decode(text.trim()).context("the value is damaged")?;
        ensure!(bytes.len() > NONCE, "the value is damaged");
        let (nonce, sealed) = bytes.split_at(NONCE);
        let nonce: [u8; NONCE] = nonce.try_into()?;
        self.cipher()?
            .decrypt(
                &Nonce::from(nonce),
                Payload {
                    msg: sealed,
                    aad: field.as_bytes(),
                },
            )
            .map_err(|_| anyhow!("the key does not fit"))
    }

    fn cipher(&self) -> Result<Aes256Gcm> {
        let key = self.key.get().context("the key is missing")?;
        Aes256Gcm::new_from_slice(key).map_err(|_| anyhow!("the key is damaged"))
    }
}

#[cfg(any(target_os = "macos", all(test, unix)))]
mod keychain {
    use super::*;
    use std::process::{Command, Stdio};

    /// Items made by `security` open for `security` without a question, also after an update of Mypay.
    const ITEM: [&str; 4] = ["-s", "Mypay", "-a", "config.yml"];
    const NOT_FOUND: i32 = 44;

    pub fn load(program: &Path) -> Result<Option<String>> {
        let output = Command::new(program)
            .arg("find-generic-password")
            .args(ITEM)
            .arg("-w")
            .stdin(Stdio::null())
            .output()?;
        match output.status.code() {
            Some(0) => Ok(Some(String::from_utf8(output.stdout)?)),
            Some(NOT_FOUND) => Ok(None),
            _ => bail!(
                "the keychain did not open: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        }
    }

    /// Through stdin, because other programs can see the arguments. `create` checks the result.
    pub fn store(program: &Path, text: &str) -> Result<()> {
        let mut child = Command::new(program)
            .arg("-i")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut stdin = child.stdin.take().context("no stdin")?;
        writeln!(stdin, "add-generic-password {} -w {text}", ITEM.join(" "))?;
        drop(stdin);
        child.wait()?;
        Ok(())
    }
}

#[cfg(windows)]
mod dpapi {
    use super::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    #[repr(C)]
    struct Blob {
        len: u32,
        data: *mut u8,
    }

    type Convert = unsafe extern "system" fn(
        *const Blob,
        *const c_void,
        *const Blob,
        *mut c_void,
        *mut c_void,
        u32,
        *mut Blob,
    ) -> i32;

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            input: *const Blob,
            description: *const c_void,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            input: *const Blob,
            description: *const c_void,
            entropy: *const Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }
    /// Mypay runs in the background, where nobody would see a window.
    const NO_WINDOW: u32 = 1;

    pub fn protect(bytes: &[u8]) -> Result<Vec<u8>> {
        run(CryptProtectData, bytes).context("Windows did not protect the key")
    }

    pub fn open(bytes: &[u8]) -> Result<Vec<u8>> {
        run(CryptUnprotectData, bytes)
            .context("the key belongs to another Windows account or another computer")
    }

    fn run(convert: Convert, bytes: &[u8]) -> Result<Vec<u8>> {
        let input = Blob {
            len: bytes.len().try_into()?,
            data: bytes.as_ptr().cast_mut(),
        };
        let mut output = Blob {
            len: 0,
            data: null_mut(),
        };
        // SAFETY: the input outlives the call and is only read. On success Windows fills in the
        // output, which is copied and then given back.
        unsafe {
            if convert(
                &input,
                null(),
                null(),
                null_mut(),
                null_mut(),
                NO_WINDOW,
                &mut output,
            ) == 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
            let result = std::slice::from_raw_parts(output.data, output.len as usize).to_vec();
            LocalFree(output.data.cast());
            Ok(result)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(place: KeyPlace) {
        let sealed = Vault::new(place.clone())
            .encrypt("gateways.password", b"secret")
            .unwrap();
        // As after a restart.
        let vault = Vault::new(place.clone());
        assert_eq!(vault.decrypt("gateways.password", &sealed).unwrap(), b"secret");
        assert_ne!(vault.encrypt("gateways.password", b"secret").unwrap(), sealed);
        assert!(vault.decrypt("webhooks.token", &sealed).is_err());
        for damaged in ["", "AAAA", "?", &sealed[4..]] {
            assert!(vault.decrypt("gateways.password", damaged).is_err());
        }
        // A second Mypay finds the key and keeps it.
        let key = place.load().unwrap();
        assert_eq!(Some(place.create().unwrap()), key);
    }

    #[test]
    fn a_key_file_opens_what_it_locked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new/config.key");
        let place = KeyPlace::File(path.clone());
        assert!(place.load().unwrap().is_none());
        check(place.clone());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        // Left by a crash.
        std::fs::write(&path, "").unwrap();
        check(place.clone());
        // Never replaced: something may still need it.
        std::fs::write(&path, "damaged").unwrap();
        assert!(Vault::new(place).encrypt("a", b"b").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "damaged");
    }

    #[test]
    fn a_missing_or_wrong_key_opens_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let place = |name| KeyPlace::File(dir.path().join(name));
        let sealed = Vault::new(place("a")).encrypt("f", b"secret").unwrap();
        let error = Vault::new(place("b")).decrypt("f", &sealed).unwrap_err();
        assert_eq!(error.to_string(), "the key is missing");
        assert!(!dir.path().join("b").exists());
        Vault::new(place("b")).prepare().unwrap();
        let error = Vault::new(place("b")).decrypt("f", &sealed).unwrap_err();
        assert_eq!(error.to_string(), "the key does not fit");
    }

    #[test]
    fn the_key_file_can_be_chosen() {
        let config = Path::new("config/config.yml");
        let vars = HashMap::from([("MYPAY_KEY_FILE".to_owned(), " /run/key ".to_owned())]);
        assert_eq!(
            KeyPlace::find(&vars, config),
            Some(KeyPlace::File("/run/key".into()))
        );
        let blank = HashMap::from([("MYPAY_KEY_FILE".to_owned(), String::new())]);
        assert_eq!(
            KeyPlace::find(&blank, config),
            KeyPlace::find(&HashMap::new(), config)
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_protects_the_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.key");
        let place = KeyPlace::Windows(path.clone());
        check(place.clone());
        let mut bytes = std::fs::read(&path).unwrap();
        let key = hex::encode(place.load().unwrap().unwrap());
        assert!(!bytes.windows(key.len()).any(|part| part == key.as_bytes()));
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        std::fs::write(&path, &bytes).unwrap();
        assert!(place.load().is_err() && place.create().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
    }

    /// Stands in for `security`, with the answers of the real one.
    #[cfg(unix)]
    #[test]
    fn the_keychain_keeps_the_key() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("security");
        std::fs::write(
            &program,
            r#"#!/bin/sh
item="$(dirname "$0")/item"
[ ! -e "$item.locked" ] || { echo 'User interaction is not allowed.' >&2; exit 36; }
case "$*" in
  '-i')
    read -r command service name account user flag value
    [ "$command $service $name $account $user $flag" = 'add-generic-password -s Mypay -a config.yml -w' ] || exit 2
    [ -e "$item" ] || echo "$value" >"$item" ;;
  'find-generic-password -s Mypay -a config.yml -w')
    [ -e "$item" ] || exit 44
    cat "$item" ;;
  *) exit 2 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&program, PermissionsExt::from_mode(0o755)).unwrap();
        let place = KeyPlace::Keychain(program);
        check(place.clone());
        std::fs::write(dir.path().join("item.locked"), "").unwrap();
        let error = place.load().unwrap_err().to_string();
        assert!(error.contains("not allowed"), "{error}");
    }

    /// The real keychain of the Macs in CI. Elsewhere the test above has to do.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_real_keychain_keeps_the_key() {
        if std::env::var_os("CI").is_some() {
            check(KeyPlace::Keychain("/usr/bin/security".into()));
        }
    }
}
