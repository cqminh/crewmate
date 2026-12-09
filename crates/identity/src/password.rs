//! Mật khẩu: quy tắc, băm argon2id, kiểm tra.

use std::sync::OnceLock;

use argon2::{
    Algorithm, Argon2, Params, Version,
    password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
};
use crewmate_kernel::{ApiError, SecretString, crypto};

pub const MIN_LEN: usize = 8;
pub const MAX_LEN: usize = 128;

/// Tham số theo khuyến nghị OWASP cho argon2id: 19 MiB bộ nhớ, 2 vòng, 1 luồng.
/// Chuỗi băm lưu kèm tham số → sau tăng tham số vẫn kiểm được mật khẩu cũ.
fn argon2() -> Argon2<'static> {
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(19 * 1024, 2, 1, None).expect("tham số argon2 hợp lệ"),
    )
}

/// Mật khẩu phổ biến (đã chữ thường) — chặn khi đặt mật khẩu.
const COMMON: &[&str] = &[
    "12345678",
    "123456789",
    "1234567890",
    "12345678910",
    "11111111",
    "00000000",
    "88888888",
    "66666666",
    "99999999",
    "87654321",
    "11223344",
    "12341234",
    "123123123",
    "123456123",
    "147258369",
    "123654789",
    "159753456",
    "password",
    "password1",
    "password123",
    "passw0rd",
    "p@ssw0rd",
    "iloveyou",
    "qwertyui",
    "qwerty123",
    "qwertyuiop",
    "1q2w3e4r",
    "1qaz2wsx",
    "zaq12wsx",
    "asdfghjk",
    "asdf1234",
    "abcd1234",
    "abc12345",
    "abcdefgh",
    "aa123456",
    "admin123",
    "administrator",
    "welcome1",
    "letmein1",
    "sunshine",
    "princess",
    "football",
    "baseball",
    "superman",
    "trustno1",
    "dragon123",
    "monkey123",
    "master123",
    "computer",
    "internet",
    "starwars",
    "whatever",
    "matkhau",
    "matkhau1",
    "matkhau123",
    "anhyeuem",
    "anhyeuem1",
    "anhyeuem123",
    "emyeuanh",
    "emyeuanh1",
    "yeuemmaimai",
    "toiyeuban",
    "vietnam1",
    "vietnam123",
    "hanoi123",
    "saigon123",
    "hochiminh",
    "crewmate",
    "crewmate1",
    "crewmate123",
];

/// Kiểm quy tắc mật khẩu. Lỗi là câu tiếng Việt hiện thẳng cho người dùng.
/// `relaxed` (chỉ dev, cờ `DEV_WEAK_PASSWORDS`): chỉ cần không rỗng và không quá dài.
pub fn validate(password: &str, email: &str, relaxed: bool) -> Result<(), ApiError> {
    let len = password.chars().count();
    if relaxed {
        if len == 0 || len > MAX_LEN {
            return Err(ApiError::bad_request(
                "weak_password",
                format!("Mật khẩu cần 1–{MAX_LEN} ký tự."),
            ));
        }
        return Ok(());
    }
    if len < MIN_LEN {
        return Err(ApiError::bad_request(
            "weak_password",
            format!("Mật khẩu cần ít nhất {MIN_LEN} ký tự."),
        ));
    }
    if len > MAX_LEN {
        return Err(ApiError::bad_request(
            "weak_password",
            format!("Mật khẩu tối đa {MAX_LEN} ký tự."),
        ));
    }
    let lower = password.to_lowercase();
    let local = email.split('@').next().unwrap_or_default();
    if COMMON.contains(&lower.as_str())
        || lower == email
        || (local.len() >= 4 && lower == local)
        || lower
            .chars()
            .all(|c| c == lower.chars().next().unwrap_or_default())
    {
        return Err(ApiError::bad_request(
            "weak_password",
            "Mật khẩu quá dễ đoán, vui lòng chọn mật khẩu khác.",
        ));
    }
    Ok(())
}

/// Băm mật khẩu (chạy ở luồng riêng: argon2 tốn CPU ~vài chục ms).
pub async fn hash(password: SecretString) -> anyhow::Result<String> {
    tokio::task::spawn_blocking(move || hash_blocking(password.expose())).await?
}

fn hash_blocking(password: &str) -> anyhow::Result<String> {
    let salt = SaltString::encode_b64(&crypto::random_bytes::<16>())
        .map_err(|e| anyhow::anyhow!("tạo salt: {e}"))?;
    Ok(argon2()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("băm mật khẩu: {e}"))?
        .to_string())
}

/// Kiểm mật khẩu. Không có bản băm (email không tồn tại) vẫn băm thử với bản giả
/// để thời gian trả lời như nhau — không lộ email có tài khoản hay không.
pub async fn verify(password: SecretString, stored: Option<String>) -> bool {
    tokio::task::spawn_blocking(move || {
        let (stored, real) = match stored {
            Some(h) => (h, true),
            None => (dummy_hash().to_owned(), false),
        };
        let Ok(parsed) = PasswordHash::new(&stored) else {
            tracing::error!("bản băm mật khẩu trong DB không đọc được");
            return false;
        };
        // Kiểm bằng tham số lưu trong bản băm (Argon2::default chỉ là khung, tham số lấy từ `parsed`).
        let ok = Argon2::default()
            .verify_password(password.expose().as_bytes(), &parsed)
            .is_ok();
        ok && real
    })
    .await
    .unwrap_or(false)
}

fn dummy_hash() -> &'static str {
    static DUMMY: OnceLock<String> = OnceLock::new();
    DUMMY.get_or_init(|| {
        hash_blocking(&crypto::random_token()).expect("băm mật khẩu giả để cân thời gian")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules() {
        assert!(validate("ngan", "a@b.vn", false).is_err());
        assert!(validate("12345678", "a@b.vn", false).is_err());
        assert!(validate("MatKhau123", "a@b.vn", false).is_err());
        assert!(validate("aaaaaaaaaa", "a@b.vn", false).is_err());
        assert!(validate("minhnguyen", "minhnguyen@b.vn", false).is_err());
        assert!(validate(&"x".repeat(129), "a@b.vn", false).is_err());
        assert!(validate("hoa-hong-do-2026", "a@b.vn", false).is_ok());
        // Dev nới quy tắc: mật khẩu ngắn / phổ biến vẫn nhận, rỗng thì không.
        assert!(validate("1", "a@b.vn", true).is_ok());
        assert!(validate("12345678", "a@b.vn", true).is_ok());
        assert!(validate("", "a@b.vn", true).is_err());
    }

    #[tokio::test]
    async fn hash_and_verify() {
        let h = hash(SecretString::new("hoa-hong-do-2026")).await.unwrap();
        assert!(h.starts_with("$argon2id$v=19$m=19456,t=2,p=1$"));
        assert!(verify(SecretString::new("hoa-hong-do-2026"), Some(h.clone())).await);
        assert!(!verify(SecretString::new("sai-mat-khau"), Some(h)).await);
        assert!(!verify(SecretString::new("bat-ky"), None).await);
    }
}
