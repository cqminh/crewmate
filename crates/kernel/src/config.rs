use std::{env, net::SocketAddr, path::PathBuf, sync::Arc};

use anyhow::{Context, bail};

use crate::{cipher::Cipher, secret::SecretString};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppEnv {
    Development,
    Production,
}

/// Cấu hình đọc từ biến môi trường (và `.env` khi chạy dev).
#[derive(Debug, Clone)]
pub struct Config {
    pub env: AppEnv,
    pub database_url: String,
    pub bind_addr: SocketAddr,
    /// Địa chỉ https công khai (nhận webhook, link trong email). Trống khi dev chưa có tunnel.
    pub public_base_url: Option<String>,
    /// Thư mục web đã build (`web/dist`). Không tồn tại thì server chỉ phục vụ API.
    pub web_dist: PathBuf,
    /// Chỉ dùng khi dev: mã email luôn là số này, không gửi email thật.
    pub dev_email_code: Option<String>,
    /// Chỉ dùng khi dev: bỏ quy tắc mật khẩu (độ dài tối thiểu, mật khẩu dễ đoán).
    pub dev_weak_passwords: bool,
    /// Key Resend để gửi email. Bắt buộc khi production.
    pub resend_api_key: Option<SecretString>,
    /// Địa chỉ gửi, vd `Crewmate <no-reply@crewmate.vn>` (domain đã xác thực trên Resend).
    pub mail_from: Option<String>,
    /// Server đứng sau reverse proxy (Caddy…) → lấy IP người dùng từ `X-Forwarded-For`.
    /// Chỉ bật khi proxy ghi đè header này, nếu không người gọi tự khai được IP giả.
    pub trust_proxy: bool,
    /// Khoá mã hoá key / token lưu DB (`TOKEN_ENCRYPTION_KEYS`). Bắt buộc khi production; dev thiếu thì
    /// các chức năng lưu key báo lỗi `encryption_unavailable`.
    pub cipher: Option<Arc<Cipher>>,
    /// Địa chỉ API Zernio (kết nối mạng xã hội). Mặc định `https://zernio.com/api/v1`.
    pub zernio_base_url: String,
    /// Địa chỉ API Haravan (test đổi sang Haravan giả).
    pub haravan_base_url: String,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        // Thiếu file .env không phải lỗi: production đặt biến môi trường trực tiếp. Nhưng .env sai cú pháp
        // thì phải dừng: dotenvy gặp dòng lỗi là bỏ luôn mọi dòng sau (vd `MAIL_FROM=Tên <a@b>` không có
        // ngoặc → mất TOKEN_ENCRYPTION_KEYS ở dưới mà không báo gì).
        if let Err(e) = dotenvy::dotenv()
            && !e.not_found()
        {
            bail!(
                "đọc .env lỗi: {e} (giá trị có khoảng trắng / ký tự đặc biệt thì đặt trong ngoặc '…')"
            );
        }
        Self::from_lookup(|key| env::var(key).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let get = |key: &str| {
            get(key)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty())
        };

        let env = match get("APP_ENV").as_deref() {
            None | Some("development") => AppEnv::Development,
            Some("production") => AppEnv::Production,
            Some(other) => bail!("APP_ENV không hợp lệ: {other} (development | production)"),
        };
        let database_url = get("DATABASE_URL").context("thiếu DATABASE_URL")?;
        let bind_addr = get("BIND_ADDR")
            .unwrap_or_else(|| "127.0.0.1:4100".into())
            .parse()
            .context("BIND_ADDR không hợp lệ")?;
        let public_base_url = get("PUBLIC_BASE_URL").map(|v| v.trim_end_matches('/').to_owned());
        let web_dist = get("WEB_DIST").unwrap_or_else(|| "web/dist".into()).into();
        let dev_email_code = get("DEV_EMAIL_CODE");
        let resend_api_key = get("RESEND_API_KEY").map(SecretString::new);
        let mail_from = get("MAIL_FROM");
        let flag = |key: &str| -> anyhow::Result<bool> {
            match get(key).as_deref() {
                None | Some("false") | Some("0") => Ok(false),
                Some("true") | Some("1") => Ok(true),
                Some(other) => bail!("{key} không hợp lệ: {other} (true | false)"),
            }
        };
        let trust_proxy = flag("TRUST_PROXY")?;
        let dev_weak_passwords = flag("DEV_WEAK_PASSWORDS")?;
        let cipher = get("TOKEN_ENCRYPTION_KEYS")
            .map(|spec| Cipher::parse(&spec).context("TOKEN_ENCRYPTION_KEYS không hợp lệ"))
            .transpose()?
            .map(Arc::new);
        let zernio_base_url = get("ZERNIO_BASE_URL")
            .unwrap_or_else(|| "https://zernio.com/api/v1".into())
            .trim_end_matches('/')
            .to_owned();
        let haravan_base_url = get("HARAVAN_BASE_URL")
            .unwrap_or_else(|| "https://apis.haravan.com".into())
            .trim_end_matches('/')
            .to_owned();
        if let Some(code) = &dev_email_code
            && !(code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()))
        {
            bail!("DEV_EMAIL_CODE phải là 6 chữ số");
        }

        if env == AppEnv::Production {
            if dev_email_code.is_some() {
                bail!("DEV_EMAIL_CODE không được đặt khi APP_ENV=production");
            }
            if dev_weak_passwords {
                bail!("DEV_WEAK_PASSWORDS không được bật khi APP_ENV=production");
            }
            if !public_base_url
                .as_deref()
                .is_some_and(|u| u.starts_with("https://"))
            {
                bail!("production cần PUBLIC_BASE_URL dạng https://");
            }
            if resend_api_key.is_none() || mail_from.is_none() {
                bail!("production cần RESEND_API_KEY và MAIL_FROM để gửi email");
            }
            if cipher.is_none() {
                bail!("production cần TOKEN_ENCRYPTION_KEYS để mã hoá key lưu trong DB");
            }
        }

        Ok(Self {
            env,
            database_url,
            bind_addr,
            public_base_url,
            web_dist,
            dev_email_code,
            dev_weak_passwords,
            resend_api_key,
            mail_from,
            trust_proxy,
            cipher,
            zernio_base_url,
            haravan_base_url,
        })
    }

    pub fn is_production(&self) -> bool {
        self.env == AppEnv::Production
    }

    /// Chạy qua https → cookie có cờ `Secure` và tiền tố `__Host-`, header HSTS.
    /// Chỉ production: dev có thể đặt `PUBLIC_BASE_URL` https (tunnel nhận webhook) mà vẫn mở web
    /// qua http trong LAN — cookie `Secure` trên http bị trình duyệt bỏ → đăng nhập xong vẫn 401.
    pub fn is_https(&self) -> bool {
        self.is_production()
            && self
                .public_base_url
                .as_deref()
                .is_some_and(|u| u.starts_with("https://"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn load(pairs: &[(&str, &str)]) -> anyhow::Result<Config> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        Config::from_lookup(|k| map.get(k).cloned())
    }

    #[test]
    fn dev_defaults() {
        let c = load(&[("DATABASE_URL", "postgres://x")]).unwrap();
        assert_eq!(c.env, AppEnv::Development);
        assert_eq!(c.bind_addr.port(), 4100);
    }

    #[test]
    fn production_refuses_dev_email_code() {
        let err = load(&[
            ("APP_ENV", "production"),
            ("DATABASE_URL", "postgres://x"),
            ("PUBLIC_BASE_URL", "https://crewmate.example"),
            ("RESEND_API_KEY", "re_x"),
            ("MAIL_FROM", "Crewmate <no-reply@crewmate.example>"),
            ("DEV_EMAIL_CODE", "123456"),
        ])
        .unwrap_err();
        assert!(err.to_string().contains("DEV_EMAIL_CODE"));
    }

    #[test]
    fn production_refuses_dev_weak_passwords() {
        let err = load(&[
            ("APP_ENV", "production"),
            ("DATABASE_URL", "postgres://x"),
            ("PUBLIC_BASE_URL", "https://crewmate.vn"),
            ("RESEND_API_KEY", "re_x"),
            ("MAIL_FROM", "a@b.vn"),
            ("DEV_WEAK_PASSWORDS", "true"),
        ])
        .unwrap_err();
        assert!(err.to_string().contains("DEV_WEAK_PASSWORDS"));
    }

    #[test]
    fn production_requires_https_base_url() {
        assert!(load(&[("APP_ENV", "production"), ("DATABASE_URL", "postgres://x")]).is_err());
        assert!(
            load(&[
                ("APP_ENV", "production"),
                ("DATABASE_URL", "postgres://x"),
                ("PUBLIC_BASE_URL", "https://crewmate.example/"),
                ("RESEND_API_KEY", "re_x"),
                ("MAIL_FROM", "Crewmate <no-reply@crewmate.example>"),
                (
                    "TOKEN_ENCRYPTION_KEYS",
                    "1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="
                ),
            ])
            .is_ok()
        );
    }

    #[test]
    fn production_requires_encryption_keys() {
        let err = load(&[
            ("APP_ENV", "production"),
            ("DATABASE_URL", "postgres://x"),
            ("PUBLIC_BASE_URL", "https://crewmate.example"),
            ("RESEND_API_KEY", "re_x"),
            ("MAIL_FROM", "a@b.vn"),
        ])
        .unwrap_err();
        assert!(err.to_string().contains("TOKEN_ENCRYPTION_KEYS"));
        assert!(
            load(&[
                ("DATABASE_URL", "postgres://x"),
                ("TOKEN_ENCRYPTION_KEYS", "1:ngan")
            ])
            .is_err()
        );
    }

    #[test]
    fn production_requires_mail() {
        let err = load(&[
            ("APP_ENV", "production"),
            ("DATABASE_URL", "postgres://x"),
            ("PUBLIC_BASE_URL", "https://crewmate.example"),
        ])
        .unwrap_err();
        assert!(err.to_string().contains("RESEND_API_KEY"));
    }

    #[test]
    fn dev_email_code_must_be_six_digits() {
        assert!(
            load(&[
                ("DATABASE_URL", "postgres://x"),
                ("DEV_EMAIL_CODE", "12345")
            ])
            .is_err()
        );
        assert!(
            load(&[
                ("DATABASE_URL", "postgres://x"),
                ("DEV_EMAIL_CODE", "123456")
            ])
            .is_ok()
        );
    }
}
