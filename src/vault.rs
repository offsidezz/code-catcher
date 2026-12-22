//! Замок на вход и перенос настроек одним файлом. Ключ из пароля: PBKDF2, шифр: AES-256-GCM.

use std::path::Path;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use serde_json::{json, Value};
use sha2::Sha256;

use crate::error::{Error, Result};
use crate::store;

const ROUNDS: u32 = 600_000;
const MARK: &[u8] = b"CODECATCHER1";

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut data = [0; N];
    getrandom::fill(&mut data).map_err(|_| Error::text("Система не дала случайных чисел"))?;
    Ok(data)
}

fn key(password: &str, salt: &[u8]) -> [u8; 32] {
    let mut out = [0; 32];
    pbkdf2::pbkdf2_hmac::<Sha256>(password.as_bytes(), salt, ROUNDS, &mut out);
    out
}

fn cipher(key: &[u8]) -> Aes256Gcm {
    Aes256Gcm::new_from_slice(key).expect("ключ всегда 32 байта")
}

/// Зашифровать готовым ключом: номер и шифр подряд.
pub fn lock_with(key: &[u8; 32], data: &[u8]) -> Result<Vec<u8>> {
    let nonce: [u8; 12] = random()?;
    let closed = cipher(key).encrypt(&Nonce::from(nonce), data).map_err(|_| Error::text("Не получилось зашифровать"))?;
    Ok([&nonce[..], &closed].concat())
}

pub fn open_with(key: &[u8; 32], data: &[u8]) -> Option<Vec<u8>> {
    let (nonce, closed) = data.split_first_chunk::<12>()?;
    cipher(key).decrypt(&Nonce::from(*nonce), closed).ok()
}

pub fn pack(password: &str, value: &Value) -> Result<Vec<u8>> {
    let salt: [u8; 16] = random()?;
    Ok([MARK, &salt, &lock_with(&key(password, &salt), value.to_string().as_bytes())?].concat())
}

pub fn unpack(password: &str, data: &[u8]) -> Result<Value> {
    let rest = data.strip_prefix(MARK).and_then(|r| r.split_first_chunk::<16>());
    let (salt, closed) = rest.ok_or_else(|| Error::text("Это не файл настроек «Ловца кодов»"))?;
    let open = open_with(&key(password, salt), closed).ok_or_else(|| Error::text("Пароль не подошёл или файл повреждён"))?;
    serde_json::from_slice(&open).map_err(|_| Error::text("Файл повреждён"))
}

pub fn set_password(folder: &Path, password: &str) -> Result<()> {
    let salt: [u8; 16] = random()?;
    store::save(&folder.join("lock.bin"), &json!({"salt": salt, "key": key(password, &salt)}))
}

pub fn check_password(folder: &Path, password: &str) -> bool {
    let saved = store::load(&folder.join("lock.bin"));
    let bytes = |name: &str| -> Vec<u8> { saved[name].as_array().into_iter().flatten().filter_map(|x| x.as_u64().map(|x| x as u8)).collect() };
    let wanted = bytes("key");
    let given = key(password, &bytes("salt"));
    wanted.len() == 32 && wanted.iter().zip(given).fold(0, |sum, (a, b)| sum | (a ^ b)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_opens_only_with_its_password() {
        let data = pack("длинный пароль", &json!({"a": 1})).unwrap();
        assert_eq!(unpack("длинный пароль", &data).unwrap(), json!({"a": 1}));
        assert!(unpack("другой пароль", &data).is_err());
        assert!(unpack("длинный пароль", b"something else, long enough").is_err());
        let mut broken = data;
        *broken.last_mut().unwrap() ^= 1;
        assert!(unpack("длинный пароль", &broken).is_err());
    }
}
