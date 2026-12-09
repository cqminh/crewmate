//! Mã hoá key / token của bên ngoài trước khi lưu DB: AES-256-GCM, khoá có phiên bản để xoay khoá.
//!
//! - Khoá đọc từ `TOKEN_ENCRYPTION_KEYS` = `id:base64,id:base64…` (mỗi khoá 32 byte). Khoá **đầu tiên**
//!   dùng để mã hoá; mọi khoá trong danh sách dùng để giải mã → thêm khoá mới lên đầu, giữ khoá cũ
//!   tới khi dữ liệu cũ đã mã hoá lại.
//! - Bản mã dạng chữ `v{id}:{base64url(nonce 12 byte ‖ bản mã ‖ tag)}`.
//! - Mỗi chỗ dùng truyền 1 `purpose` (vd `ai_settings.api_key`) làm dữ liệu gắn kèm (AAD): bản mã
//!   chép sang cột / bảng khác không giải mã được.

use aes_gcm::{
    Aes256Gcm, KeyInit, Nonce,
    aead::{Aead, Payload},
};
use anyhow::{Context, bail};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};

use crate::{SecretString, crypto};

pub struct Cipher {
    /// (id, khoá); phần tử đầu là khoá đang dùng để mã hoá.
    keys: Vec<(u16, Aes256Gcm)>,
}

#[derive(Debug, thiserror::Error)]
pub enum CipherError {
    #[error("bản mã sai dạng")]
    Malformed,
    #[error("không có khoá phiên bản {0}")]
    UnknownKey(u16),
    #[error("giải mã thất bại (sai khoá, sai mục đích hoặc dữ liệu bị sửa)")]
    Decrypt,
}

impl Cipher {
    /// Đọc từ chuỗi `id:base64,id:base64…`.
    pub fn parse(spec: &str) -> anyhow::Result<Self> {
        let mut keys = Vec::new();
        for part in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (id, b64) = part
                .split_once(':')
                .context("mỗi khoá có dạng id:base64 (vd 1:AbC…)")?;
            let id: u16 = id
                .trim()
                .parse()
                .ok()
                .filter(|n| *n > 0)
                .context("id khoá phải là số nguyên dương")?;
            let bytes = STANDARD
                .decode(b64.trim())
                .or_else(|_| URL_SAFE_NO_PAD.decode(b64.trim()))
                .context("khoá không phải base64")?;
            if bytes.len() != 32 {
                bail!("khoá {id} phải đúng 32 byte (đang có {})", bytes.len());
            }
            if keys.iter().any(|(k, _)| *k == id) {
                bail!("trùng id khoá {id}");
            }
            let key = Aes256Gcm::new_from_slice(&bytes).expect("đã kiểm 32 byte");
            keys.push((id, key));
        }
        if keys.is_empty() {
            bail!("chưa có khoá nào");
        }
        Ok(Self { keys })
    }

    /// Phiên bản khoá đang dùng để mã hoá.
    pub fn current_version(&self) -> u16 {
        self.keys[0].0
    }

    pub fn encrypt(&self, purpose: &str, plaintext: &str) -> String {
        let (id, key) = &self.keys[0];
        let nonce = crypto::random_bytes::<12>();
        let sealed = key
            .encrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: plaintext.as_bytes(),
                    aad: purpose.as_bytes(),
                },
            )
            .expect("AES-GCM mã hoá không lỗi với độ dài hợp lệ");
        let mut out = Vec::with_capacity(12 + sealed.len());
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&sealed);
        format!("v{id}:{}", URL_SAFE_NO_PAD.encode(out))
    }

    pub fn decrypt(&self, purpose: &str, sealed: &str) -> Result<SecretString, CipherError> {
        let (version, body) = sealed
            .strip_prefix('v')
            .and_then(|s| s.split_once(':'))
            .ok_or(CipherError::Malformed)?;
        let version: u16 = version.parse().map_err(|_| CipherError::Malformed)?;
        let bytes = URL_SAFE_NO_PAD
            .decode(body)
            .map_err(|_| CipherError::Malformed)?;
        if bytes.len() < 12 + 16 {
            return Err(CipherError::Malformed);
        }
        let key = self
            .keys
            .iter()
            .find(|(id, _)| *id == version)
            .map(|(_, k)| k)
            .ok_or(CipherError::UnknownKey(version))?;
        let (nonce, ct) = bytes.split_at(12);
        let plain = key
            .decrypt(
                Nonce::from_slice(nonce),
                Payload {
                    msg: ct,
                    aad: purpose.as_bytes(),
                },
            )
            .map_err(|_| CipherError::Decrypt)?;
        String::from_utf8(plain)
            .map(SecretString::new)
            .map_err(|_| CipherError::Decrypt)
    }

    /// Bản mã dùng khoá cũ → nên mã hoá lại bằng khoá hiện tại.
    pub fn is_stale(&self, sealed: &str) -> bool {
        !sealed.starts_with(&format!("v{}:", self.current_version()))
    }
}

impl std::fmt::Debug for Cipher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let ids: Vec<u16> = self.keys.iter().map(|(id, _)| *id).collect();
        f.debug_struct("Cipher")
            .field("key_versions", &ids)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(byte: u8) -> String {
        STANDARD.encode([byte; 32])
    }

    #[test]
    fn roundtrip_and_purpose_binding() {
        let c = Cipher::parse(&format!("1:{}", key(7))).unwrap();
        let sealed = c.encrypt("ai.key", "sk-bi-mat-123");
        assert!(sealed.starts_with("v1:"));
        assert!(!sealed.contains("bi-mat"));
        assert_eq!(
            c.decrypt("ai.key", &sealed).unwrap().expose(),
            "sk-bi-mat-123"
        );
        assert!(matches!(
            c.decrypt("khac", &sealed),
            Err(CipherError::Decrypt)
        ));
        // Mỗi lần mã hoá có nonce mới.
        assert_ne!(sealed, c.encrypt("ai.key", "sk-bi-mat-123"));
    }

    #[test]
    fn rotation_keeps_old_data_readable() {
        let old = Cipher::parse(&format!("1:{}", key(1))).unwrap();
        let sealed = old.encrypt("p", "x");
        let rotated = Cipher::parse(&format!("2:{},1:{}", key(2), key(1))).unwrap();
        assert_eq!(rotated.decrypt("p", &sealed).unwrap().expose(), "x");
        assert!(rotated.is_stale(&sealed));
        assert!(!rotated.is_stale(&rotated.encrypt("p", "x")));
        let only_new = Cipher::parse(&format!("2:{}", key(2))).unwrap();
        assert!(matches!(
            only_new.decrypt("p", &sealed),
            Err(CipherError::UnknownKey(1))
        ));
    }

    #[test]
    fn tampering_and_bad_specs() {
        let c = Cipher::parse(&format!("1:{}", key(3))).unwrap();
        let mut sealed = c.encrypt("p", "hello");
        let last = sealed.pop().unwrap();
        sealed.push(if last == 'A' { 'B' } else { 'A' });
        assert!(c.decrypt("p", &sealed).is_err());
        assert!(c.decrypt("p", "rác").is_err());
        assert!(Cipher::parse("").is_err());
        assert!(Cipher::parse("1:abc").is_err());
        assert!(Cipher::parse(&format!("0:{}", key(1))).is_err());
        assert!(Cipher::parse(&format!("1:{},1:{}", key(1), key(2))).is_err());
        assert!(!format!("{c:?}").contains(&key(3)));
    }
}
