//! Сохранённые ящики. Формат общий с Python-версией: пароли зашифрованы DPAPI.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::error::{Error, Result};
use crate::util::{now, seal, unseal, write_atomic};
use crate::{oauth, providers};

/// Один ящик: лишние поля файла сохраняем как есть.
#[derive(Clone, Debug)]
pub struct Account(pub Value);

impl Account {
    fn field(&self, key: &str) -> &str {
        self.0[key].as_str().unwrap_or_default()
    }

    pub fn address(&self) -> &str {
        self.field("address")
    }

    pub fn host(&self) -> &str {
        self.field("host")
    }

    /// false: почта просто есть, без кодов и уведомлений.
    pub fn watch(&self) -> bool {
        self.0["watch"].as_bool().unwrap_or(true)
    }

    /// Меняется, когда ящик подключили заново.
    pub fn extra(&self, key: &str) -> &str {
        self.field(key)
    }

    pub fn stamp(&self) -> Value {
        self.0.get("added").unwrap_or(&self.0["secret"]).clone()
    }

    pub fn password(&self) -> Result<String> {
        unseal(self.field("secret"))
    }
}

#[derive(Clone)]
pub struct AccountStore {
    pub path: PathBuf,
    lock: Arc<Mutex<()>>,
}

impl AccountStore {
    pub fn new(path: PathBuf) -> AccountStore {
        AccountStore { path, lock: Arc::default() }
    }

    pub fn load(&self) -> Result<Vec<Account>> {
        let data = match std::fs::read(&self.path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let rows: Vec<Value> = serde_json::from_slice(&data).map_err(|_| Error::text("Файл с ящиками повреждён"))?;
        Ok(rows.into_iter().map(Account).filter(|a| !a.address().is_empty()).collect())
    }

    pub fn find(&self, address: &str) -> Result<Account> {
        self.load()?.into_iter().find(|a| a.address() == address).ok_or_else(|| Error::text("Этот ящик уже удалён"))
    }

    /// Прочитать, изменить и записать: другие потоки не вклинятся.
    fn change(&self, edit: impl FnOnce(&mut Vec<Account>)) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        let mut accounts = self.load()?;
        edit(&mut accounts);
        let rows: Vec<Value> = accounts.into_iter().map(|a| a.0).collect();
        let text = serde_json::to_string_pretty(&rows).unwrap_or_default();
        Ok(write_atomic(&self.path, text.as_bytes())?)
    }

    pub fn add(&self, address: &str, password: &str, host: &str, kind: &str) -> Result<()> {
        let secret = seal(password)?;
        let fresh = json!({"address": address, "host": host, "secret": secret, "kind": kind, "added": now()});
        self.change(|accounts| {
            // подключают заново: имя, цвет, группа, подпись и уведомления остаются прежними
            match accounts.iter_mut().find(|a| a.address().to_lowercase() == address.to_lowercase()) {
                Some(old) => fresh.as_object().into_iter().flatten().for_each(|(key, value)| old.0[key] = value.clone()),
                None => accounts.push(Account(fresh)),
            }
        })
    }

    fn set(&self, address: &str, key: &str, value: Value) -> Result<()> {
        self.change(|accounts| {
            accounts.iter_mut().filter(|a| a.address() == address).for_each(|a| a.0[key] = value.clone());
        })
    }

    pub fn update_secret(&self, address: &str, value: &str) -> Result<()> {
        self.set(address, "secret", seal(value)?.into())
    }

    /// Имя, цвет, группа и подпись ящика.
    pub fn set_extra(&self, address: &str, key: &str, value: &str) -> Result<()> {
        self.set(address, key, value.into())
    }

    pub fn set_watch(&self, address: &str, watch: bool) -> Result<()> {
        self.set(address, "watch", watch.into())
    }

    pub fn remove(&self, address: &str) -> Result<()> {
        self.change(|accounts| accounts.retain(|a| a.address() != address))
    }
}

/// Чем входить: пароль или функция, выдающая свежий токен Microsoft.
#[derive(Clone)]
pub enum Secret {
    Password(String),
    Token(Arc<dyn Fn() -> Result<String> + Send + Sync>),
}

static TOKENS: Mutex<Option<HashMap<String, (String, f64)>>> = Mutex::new(None);

pub fn secret_of(store: &AccountStore, account: &Account, client_id: &str) -> Result<Secret> {
    if account.field("kind") != "microsoft" {
        return Ok(Secret::Password(account.password()?));
    }
    let (store, address, client_id) = (store.clone(), account.address().to_string(), client_id.to_string());
    Ok(Secret::Token(Arc::new(move || {
        let mut guard = TOKENS.lock().unwrap();
        let tokens = guard.get_or_insert_with(HashMap::new);
        if let Some((token, expires)) = tokens.get(&address) {
            if now() < expires - 120.0 {
                return Ok(token.clone());
            }
        }
        let data = oauth::refresh(&client_id, &store.find(&address)?.password()?)?;
        if let Some(fresh) = data["refresh_token"].as_str().filter(|t| !t.is_empty()) {
            store.update_secret(&address, fresh)?;
        }
        let token = data["access_token"].as_str().ok_or_else(|| Error::OAuth("no_token".into()))?.to_string();
        tokens.insert(address.clone(), (token.clone(), now() + oauth::seconds(&data["expires_in"], 3600) as f64));
        Ok(token)
    })))
}

pub fn forget_token(address: &str) {
    if let Some(tokens) = TOKENS.lock().unwrap().as_mut() {
        tokens.remove(address);
    }
}

fn domain_of(address: &str) -> String {
    address.rsplit('@').next().unwrap_or_default().trim().to_lowercase()
}

pub fn server_for(address: &str) -> String {
    let domain = domain_of(address);
    providers::host_of(&domain).map_or_else(|| format!("imap.{domain}"), str::to_string)
}

pub fn is_microsoft(address: &str) -> bool {
    providers::is_microsoft(&domain_of(address))
}

/// Исправленный адрес, если домен похож на опечатку (yadex.ru -> yandex.ru).
pub fn typo_of(address: &str) -> Option<String> {
    let (name, domain) = address.trim().rsplit_once('@')?;
    let domain = domain.to_lowercase();
    if providers::host_of(&domain).is_some() {
        return None;
    }
    let known = providers::PROVIDERS.iter().filter(|(name, _, _)| providers::POPULAR.contains(name)).flat_map(|p| p.2);
    let word: Vec<char> = domain.chars().collect();
    known
        .map(|good| (similarity(&good.chars().collect::<Vec<_>>(), &word), *good))
        .filter(|(score, _)| *score >= 0.85)
        .max_by(|a, b| a.partial_cmp(b).unwrap())
        .map(|(_, good)| format!("{name}@{good}"))
}

/// Доля совпавших букв от 0 до 1, как SequenceMatcher.ratio в Python.
fn similarity(a: &[char], b: &[char]) -> f64 {
    fn matched(a: &[char], b: &[char]) -> usize {
        let (mut at, mut bt, mut size) = (0, 0, 0);
        for i in 0..a.len() {
            for j in 0..b.len() {
                let len = a[i..].iter().zip(&b[j..]).take_while(|(x, y)| x == y).count();
                if len > size {
                    (at, bt, size) = (i, j, len);
                }
            }
        }
        if size == 0 { 0 } else { size + matched(&a[..at], &b[..bt]) + matched(&a[at + size..], &b[bt + size..]) }
    }
    if a.is_empty() && b.is_empty() { 1.0 } else { 2.0 * matched(a, b) as f64 / (a.len() + b.len()) as f64 }
}
