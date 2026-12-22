//! Маленькие зашифрованные файлы: черновики, отложенные письма, сохранённые письма для работы без интернета.

use std::path::{Path, PathBuf};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::Result;
use crate::util::{seal_bytes, unseal_bytes, write_atomic};

pub fn load(path: &Path) -> Value {
    let read = || -> Option<Value> { serde_json::from_slice(&unseal_bytes(&std::fs::read(path).ok()?).ok()?).ok() };
    read().unwrap_or_default()
}

pub fn save(path: &Path, value: &Value) -> Result<()> {
    Ok(write_atomic(path, &seal_bytes(value.to_string().as_bytes())?)?)
}

/// Письма и списки на диске. Самые старые вытесняются.
pub struct Cache {
    folder: PathBuf,
}

const FILES: usize = 400;
const BIG: usize = 3 << 20;

impl Cache {
    pub fn new(folder: &Path) -> Cache {
        Cache { folder: folder.join("cache") }
    }

    fn path(&self, key: &str) -> PathBuf {
        let name: String = Sha256::digest(key.as_bytes()).iter().take(16).map(|b| format!("{b:02x}")).collect();
        self.folder.join(name + ".bin")
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        Some(load(&self.path(key))).filter(|v| !v.is_null())
    }

    pub fn put(&self, key: &str, value: &Value) {
        if std::fs::create_dir_all(&self.folder).is_err() || value.to_string().len() > BIG {
            return;
        }
        let _ = save(&self.path(key), value);
        let mut files: Vec<_> = std::fs::read_dir(&self.folder).into_iter().flatten().flatten()
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
        if files.len() > FILES {
            files.sort();
            files.iter().take(files.len() - FILES).for_each(|(_, path)| _ = std::fs::remove_file(path));
        }
    }

    pub fn size(&self) -> u64 {
        std::fs::read_dir(&self.folder).into_iter().flatten().flatten().filter_map(|e| Some(e.metadata().ok()?.len())).sum()
    }

    pub fn clear(&self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}
