use std::{env, net::SocketAddr, path::PathBuf};

use anyhow::{Context, bail};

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
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        // Thiếu file .env không phải lỗi: production đặt biến môi trường trực tiếp.
        let _ = dotenvy::dotenv();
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

        if env == AppEnv::Production {
            if dev_email_code.is_some() {
                bail!("DEV_EMAIL_CODE không được đặt khi APP_ENV=production");
            }
            if !public_base_url
                .as_deref()
                .is_some_and(|u| u.starts_with("https://"))
            {
                bail!("production cần PUBLIC_BASE_URL dạng https://");
            }
        }

        Ok(Self {
            env,
            database_url,
            bind_addr,
            public_base_url,
            web_dist,
            dev_email_code,
        })
    }

    pub fn is_production(&self) -> bool {
        self.env == AppEnv::Production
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
            ("DEV_EMAIL_CODE", "123456"),
        ])
        .unwrap_err();
        assert!(err.to_string().contains("DEV_EMAIL_CODE"));
    }

    #[test]
    fn production_requires_https_base_url() {
        assert!(load(&[("APP_ENV", "production"), ("DATABASE_URL", "postgres://x")]).is_err());
        assert!(
            load(&[
                ("APP_ENV", "production"),
                ("DATABASE_URL", "postgres://x"),
                ("PUBLIC_BASE_URL", "https://crewmate.example/"),
            ])
            .is_ok()
        );
    }
}
