//! Request and response encryption of the VCB web client.
use aes::cipher::{KeyIvInit, StreamCipher};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rsa::pkcs8::{DecodePublicKey, EncodePublicKey};
use rsa::{rand_core::UnwrapErr, Pkcs1v15Encrypt, PrivateKey, PublicKey};
use serde_json::{json, Value};

// SPKI inside the base64-encoded PEM in encrypt.ts.
pub(super) const SERVER_KEY: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEAikqQrIzZJkUvHisjfu5ZCN+TLy//43CIc5hJE709TIK3HbcC9vuc2+PPEtI6peSUGqOnFoYOwl3i8rRdSaK17G2RZN01MIqRIJ/6ac9H4L11dtfQtR7KHqF7KD0fj6vU4kb5+0cwR3RumBvDeMlBOaYEpKwuEY9EGqy9bcb5EhNGbxxNfbUaogutVwG5C1eKYItzaYd6tao3gq7swNH7p6UdltrCpxSwFEvc7douE2sKrPDp807ZG2dFslKxxmR4WHDHWfH0OpzrB5KKWQNyzXxTBXelqrWZECLRypNq7P+1CyfgTSdQ35fdO7M1MniSBT1V33LdhXo73/9qD5e5VQIDAQAB";
const INVALID: &str = "VCB returned an invalid encrypted response";

pub(super) fn generate_key() -> Result<PrivateKey> {
    Ok(PrivateKey::new(&mut UnwrapErr(getrandom::SysRng), 1024)?)
}

pub(super) fn encrypt_request(server: &str, client: &PrivateKey, body: Value) -> Result<Value> {
    let public = client.to_public_key().to_public_key_der()?;
    let mut message = json!({"clientPubKey": STANDARD.encode(public.as_bytes())});
    let Value::Object(fields) = body else {
        anyhow::bail!("Invalid VCB request")
    };
    message
        .as_object_mut()
        .context("Invalid VCB request")?
        .extend(fields);
    encrypt(server, &message)
}

pub(super) fn encrypt(public: &str, message: &Value) -> Result<Value> {
    let public = PublicKey::from_public_key_der(&STANDARD.decode(public)?)?;
    let mut key = [0u8; 32];
    let mut iv = [0u8; 16];
    getrandom::fill(&mut key)?;
    getrandom::fill(&mut iv)?;
    let mut data = iv.to_vec();
    serde_json::to_writer(&mut data, message)?;
    ctr::Ctr128BE::<aes::Aes256>::new(&key.into(), &iv.into()).try_apply_keystream(&mut data[16..])?;
    let wrapped = public.encrypt(
        &mut UnwrapErr(getrandom::SysRng),
        Pkcs1v15Encrypt,
        STANDARD.encode(key).as_bytes(),
    )?;
    Ok(json!({"d": STANDARD.encode(data), "k": STANDARD.encode(wrapped)}))
}

pub(super) fn decrypt(private: &PrivateKey, envelope: &Value) -> Result<Value> {
    let field = |name: &str| {
        let text = envelope
            .get(name)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .context(INVALID)?;
        STANDARD.decode(text).ok().context(INVALID)
    };
    let mut data = field("d")?;
    let (iv, body) = data.split_at_mut_checked(16).context(INVALID)?;
    ensure!(!body.is_empty(), INVALID);
    let wrapped = private
        .decrypt(Pkcs1v15Encrypt, &field("k")?)
        .ok()
        .context(INVALID)?;
    let key = STANDARD.decode(wrapped).ok().context(INVALID)?;
    ctr::Ctr128BE::<aes::Aes256>::new_from_slices(&key, iv)
        .ok()
        .context(INVALID)?
        .try_apply_keystream(body)
        .ok()
        .context(INVALID)?;
    serde_json::from_slice(body).ok().context(INVALID)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    pub(crate) fn public(key: &PrivateKey) -> String {
        STANDARD.encode(key.to_public_key().to_public_key_der().unwrap().as_bytes())
    }

    pub(crate) fn response(client: &str, value: &Value) -> Value {
        encrypt(client, value).unwrap()
    }

    #[test]
    fn request_round_trip() {
        let server = generate_key().unwrap();
        let client = generate_key().unwrap();
        let body = json!({"user":"Đặng", "mid":6, "E":null});
        let wire = encrypt_request(&public(&server), &client, body.clone()).unwrap();
        let plain = decrypt(&server, &wire).unwrap();
        assert_eq!(
            plain.to_string(),
            format!(
                r#"{{"clientPubKey":"{}","user":"Đặng","mid":6,"E":null}}"#,
                public(&client)
            )
        );
        let real = encrypt_request(SERVER_KEY, &client, body).unwrap();
        assert_eq!(STANDARD.decode(real["k"].as_str().unwrap()).unwrap().len(), 256);
    }

    #[test]
    fn decrypts_response_and_rejects_bad_envelopes() {
        let client = generate_key().unwrap();
        let key = [42u8; 32];
        let iv = [7u8; 16];
        let wrapped = client
            .to_public_key()
            .encrypt(
                &mut UnwrapErr(getrandom::SysRng),
                Pkcs1v15Encrypt,
                STANDARD.encode(key).as_bytes(),
            )
            .unwrap();
        let mut data = br#"{"code":"00","nextIndex":1}"#.to_vec();
        ctr::Ctr128BE::<aes::Aes256>::new(&key.into(), &iv.into()).apply_keystream(&mut data);
        let mut wire =
            json!({"k":STANDARD.encode(wrapped),"d":STANDARD.encode([iv.to_vec(), data].concat())});
        assert_eq!(
            decrypt(&client, &wire).unwrap(),
            json!({"code":"00","nextIndex":1})
        );
        for bad in [
            Value::Null,
            json!({}),
            json!({"k":1,"d":""}),
            json!({"k":"!!","d":wire["d"]}),
            json!({"k":"AAAA","d":wire["d"]}),
        ] {
            assert!(decrypt(&client, &bad).is_err());
        }
        for len in [0, 1, 15, 16, 17, 40] {
            wire["d"] = json!(STANDARD.encode(vec![0; len]));
            assert!(decrypt(&client, &wire).is_err());
        }
    }
}
