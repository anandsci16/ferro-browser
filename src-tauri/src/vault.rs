//! Saved auto-login passwords, kept in an encrypted file inside Ferro's data folder so
//! they travel with a portable copy (USB stick) to any PC.
//!
//! Encryption: ChaCha20-Poly1305 with a random key stored next to the vault. This keeps
//! passwords out of plain text, but anyone holding the whole FerroData folder can still
//! decrypt them — treat the stick like a key ring.

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct Vault {
    path: PathBuf,
    key: [u8; 32],
    map: Mutex<HashMap<String, String>>,
}

fn random_bytes<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    let mut filled = 0;
    while filled < N {
        let chunk = uuid::Uuid::new_v4().into_bytes();
        let take = (N - filled).min(16);
        out[filled..filled + take].copy_from_slice(&chunk[..take]);
        filled += take;
    }
    out
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path)
}

impl Vault {
    pub fn open(dir: &Path) -> Self {
        let _ = std::fs::create_dir_all(dir);
        let key_path = dir.join("vault.key");
        let key = match std::fs::read(&key_path) {
            Ok(k) if k.len() == 32 => {
                let mut a = [0u8; 32];
                a.copy_from_slice(&k);
                a
            }
            _ => {
                let k = random_bytes::<32>();
                let _ = write_atomic(&key_path, &k);
                k
            }
        };
        let path = dir.join("vault.bin");
        let map = std::fs::read(&path)
            .ok()
            .and_then(|blob| decrypt(&key, &blob))
            .and_then(|plain| serde_json::from_slice::<HashMap<String, String>>(&plain).ok())
            .unwrap_or_default();
        Self {
            path,
            key,
            map: Mutex::new(map),
        }
    }

    pub fn get(&self, id: &str) -> Option<String> {
        self.map.lock().get(id).cloned()
    }

    pub fn set(&self, id: &str, password: &str) -> Result<(), String> {
        let mut map = self.map.lock();
        map.insert(id.to_string(), password.to_string());
        self.save(&map)
    }

    pub fn remove(&self, id: &str) {
        let mut map = self.map.lock();
        if map.remove(id).is_some() {
            let _ = self.save(&map);
        }
    }

    fn save(&self, map: &HashMap<String, String>) -> Result<(), String> {
        let plain = serde_json::to_vec(map).map_err(|e| e.to_string())?;
        let nonce = random_bytes::<12>();
        let cipher = ChaCha20Poly1305::new(Key::from_slice(&self.key));
        let sealed = cipher
            .encrypt(Nonce::from_slice(&nonce), plain.as_ref())
            .map_err(|_| "could not encrypt the password vault".to_string())?;
        let mut blob = nonce.to_vec();
        blob.extend_from_slice(&sealed);
        write_atomic(&self.path, &blob).map_err(|e| e.to_string())
    }
}

fn decrypt(key: &[u8; 32], blob: &[u8]) -> Option<Vec<u8>> {
    if blob.len() < 12 + 16 {
        return None;
    }
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key));
    cipher
        .decrypt(Nonce::from_slice(&blob[..12]), &blob[12..])
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("ferro-vault-{}", uuid::Uuid::new_v4()));
        let v = Vault::open(&dir);
        v.set("a", "s3cret").unwrap();
        let v2 = Vault::open(&dir);
        assert_eq!(v2.get("a").as_deref(), Some("s3cret"));
        let raw = std::fs::read(dir.join("vault.bin")).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("s3cret"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
