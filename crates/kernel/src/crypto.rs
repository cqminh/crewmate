//! Số ngẫu nhiên an toàn (CSPRNG của hệ điều hành), băm, so sánh thời gian hằng.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

/// `N` byte ngẫu nhiên từ hệ điều hành. Hệ điều hành không cấp được thì dừng hẳn (không chạy tiếp với số yếu).
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).expect("hệ điều hành không cấp được số ngẫu nhiên");
    buf
}

/// Token mờ 32 byte (256 bit), mã hoá base64url không đệm (43 ký tự).
pub fn random_token() -> String {
    URL_SAFE_NO_PAD.encode(random_bytes::<32>())
}

/// Mã `digits` chữ số, phân bố đều (loại bỏ phần dư để không lệch).
pub fn random_digits(digits: u32) -> String {
    let modulus = 10u32.pow(digits);
    let limit = u32::MAX - (u32::MAX % modulus);
    loop {
        let n = u32::from_le_bytes(random_bytes::<4>());
        if n < limit {
            return format!("{:0width$}", n % modulus, width = digits as usize);
        }
    }
}

pub fn sha256(parts: &[&[u8]]) -> Vec<u8> {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().to_vec()
}

/// So sánh 2 dãy byte trong thời gian không phụ thuộc vị trí khác nhau đầu tiên.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.ct_eq(b).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_and_digits_shape() {
        let t = random_token();
        assert_eq!(t.len(), 43);
        assert_ne!(t, random_token());
        for _ in 0..200 {
            let c = random_digits(6);
            assert_eq!(c.len(), 6);
            assert!(c.bytes().all(|b| b.is_ascii_digit()));
        }
    }

    #[test]
    fn ct_eq() {
        assert!(constant_time_eq(b"abc", b"abc"));
        assert!(!constant_time_eq(b"abc", b"abd"));
        assert!(!constant_time_eq(b"abc", b"ab"));
    }
}
