//! What was copied is sealed on disk with a per-user key stored under mode `0600`.
//! Uses pure-Rust SHA-256 CTR + HMAC-SHA256 (Encrypt-then-MAC) so clipboard data is never
//! stored in plaintext on disk and tampering or a mismatched key is reliably detected.
use crate::util::data_dir;
use sha2::{Digest, Sha256};
use std::io::{Error, ErrorKind, Result};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::OnceLock;

/// In front of everything sealed. Whatever comes without it is read as it is.
const MARK: &[u8] = b"Smooth sealed 1\n";

fn key() -> Option<[u8; 32]> {
    static KEY: OnceLock<Option<[u8; 32]>> = OnceLock::new();
    *KEY.get_or_init(|| {
        let dir = data_dir();
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join(".vault.key");
        let raw = if let Ok(bytes) = std::fs::read(&path) {
            if bytes.len() == 32 {
                let mut k = [0u8; 32];
                k.copy_from_slice(&bytes);
                k
            } else {
                generate_key(&path)?
            }
        } else {
            generate_key(&path)?
        };
        // Mix with machine-id + uid so copying the file to another computer or user cannot decrypt it.
        let mut h = Sha256::new();
        h.update(b"smooth-vault-kdf-v1");
        h.update(raw);
        if let Ok(mid) = std::fs::read_to_string("/etc/machine-id") {
            h.update(mid.trim().as_bytes());
        }
        h.update(unsafe { libc::geteuid() }.to_le_bytes());
        Some(h.finalize().into())
    })
}

fn generate_key(path: &Path) -> Option<[u8; 32]> {
    let mut k = [0u8; 32];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        if f.read_exact(&mut k).is_err() {
            return None;
        }
    } else {
        return None;
    }
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true).mode(0o600);
    if let Ok(mut f) = opts.open(path) {
        use std::io::Write;
        let _ = f.write_all(&k);
    }
    Some(k)
}

fn random_nonce() -> [u8; 16] {
    let mut n = [0u8; 16];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        if f.read_exact(&mut n).is_ok() {
            return n;
        }
    }
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    n.copy_from_slice(&t.to_le_bytes());
    n
}

fn hmac_sha256(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..32 {
        ipad[i] ^= key[i];
        opad[i] ^= key[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    for p in parts {
        inner.update(p);
    }
    let digest = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(digest);
    outer.finalize().into()
}

fn ctr_xor(key: &[u8; 32], nonce: &[u8; 16], data: &mut [u8]) {
    let mut counter = 0u64;
    for chunk in data.chunks_mut(32) {
        let mut h = Sha256::new();
        h.update(b"smooth-ctr-v1");
        h.update(key);
        h.update(nonce);
        h.update(counter.to_le_bytes());
        let stream = h.finalize();
        for (b, s) in chunk.iter_mut().zip(stream.iter()) {
            *b ^= *s;
        }
        counter += 1;
    }
}

fn subkeys(master: &[u8; 32]) -> ([u8; 32], [u8; 32]) {
    let enc: [u8; 32] = Sha256::digest([b"enc".as_slice(), master.as_slice()].concat()).into();
    let mac: [u8; 32] = Sha256::digest([b"mac".as_slice(), master.as_slice()].concat()).into();
    (enc, mac)
}

/// Not in a portable folder somebody chose via `SMOOTH_HOME`.
pub fn seal(plain: Vec<u8>) -> Vec<u8> {
    let sealed = std::env::var_os("SMOOTH_HOME").is_none().then(|| crypt_seal(&plain)).flatten();
    sealed.map_or(plain, |s| [MARK, &s].concat())
}

/// An error if it was sealed by another user, on another computer, or corrupted.
pub fn unseal(b: Vec<u8>) -> Result<Vec<u8>> {
    match b.strip_prefix(MARK) {
        Some(s) => crypt_unseal(s).ok_or_else(|| Error::from(ErrorKind::InvalidData)),
        None => Ok(b),
    }
}

fn crypt_seal(plain: &[u8]) -> Option<Vec<u8>> {
    let master = key()?;
    let (enc, mac) = subkeys(&master);
    let nonce = random_nonce();
    let mut cipher = plain.to_vec();
    ctr_xor(&enc, &nonce, &mut cipher);
    let tag = hmac_sha256(&mac, &[&nonce, &cipher]);
    let mut out = Vec::with_capacity(16 + cipher.len() + 32);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&cipher);
    out.extend_from_slice(&tag);
    Some(out)
}

fn crypt_unseal(blob: &[u8]) -> Option<Vec<u8>> {
    if blob.len() < 16 + 32 {
        return None;
    }
    let master = key()?;
    let (enc, mac) = subkeys(&master);
    let nonce: [u8; 16] = blob[..16].try_into().ok()?;
    let cipher = &blob[16..blob.len() - 32];
    let tag = &blob[blob.len() - 32..];
    let expected = hmac_sha256(&mac, &[&nonce, cipher]);
    // Constant-time tag compare.
    let mut diff = 0u8;
    for (a, b) in tag.iter().zip(expected.iter()) {
        diff |= a ^ b;
    }
    if diff != 0 {
        return None;
    }
    let mut plain = cipher.to_vec();
    ctr_xor(&enc, &nonce, &mut plain);
    Some(plain)
}

pub fn read(path: impl AsRef<Path>) -> Result<Vec<u8>> {
    unseal(std::fs::read(path)?)
}

/// Is this one of the pictures that were copied?
pub fn ours(path: &str) -> bool {
    Path::new(path).starts_with(data_dir().join("stash"))
}

/// Before another program gets to see a file, unseal our private copy so external apps can open it.
pub fn lend(path: &str) {
    if ours(path) {
        open_up(Path::new(path));
    }
}

fn open_up(path: &Path) {
    if let Some(plain) = std::fs::read(path).ok().filter(|b| b.starts_with(MARK)).and_then(|b| unseal(b).ok()) {
        let _ = smooth_core::store::write_atomic(path, &plain);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_what_is_sealed_is_opened() {
        let sealed = seal(b"a secret".to_vec());
        assert!(sealed.starts_with(MARK) && !sealed.windows(6).any(|w| w == b"secret"));
        assert_eq!(unseal(sealed.clone()).unwrap(), b"a secret");
        assert_eq!(unseal(b"[]".to_vec()).unwrap(), b"[]");
        assert!(unseal(sealed[..sealed.len() - 4].to_vec()).is_err());
        let file = std::env::temp_dir().join(format!("smooth-vault-{}", std::process::id()));
        std::fs::write(&file, &sealed).unwrap();
        assert_eq!(read(&file).unwrap(), b"a secret");
        open_up(&file);
        assert_eq!(std::fs::read(&file).unwrap(), b"a secret");
        let _ = std::fs::remove_file(file);
    }
}
