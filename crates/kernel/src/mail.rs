//! Gửi email. Production: Resend (https://resend.com). Dev: in ra log.

use std::sync::Arc;

use anyhow::Context;
use serde_json::json;

use crate::{Config, secret::SecretString};

#[derive(Debug, Clone)]
pub struct Mail {
    pub to: String,
    pub subject: String,
    pub text: String,
}

pub enum Mailer {
    /// Không gửi, chỉ ghi log. `show_body = false` khi dev dùng mã cố định (`DEV_EMAIL_CODE`).
    Log { show_body: bool },
    Resend {
        http: reqwest::Client,
        api_key: SecretString,
        from: String,
    },
}

impl Mailer {
    /// - `DEV_EMAIL_CODE` đặt → không gửi gì (mã luôn là số đó).
    /// - Có `RESEND_API_KEY` + `MAIL_FROM` → gửi thật qua Resend.
    /// - Còn lại (chỉ dev, production đã bị chặn ở `Config`) → in cả nội dung ra log.
    pub fn from_config(config: &Config) -> Self {
        if config.dev_email_code.is_some() {
            return Self::Log { show_body: false };
        }
        match (&config.resend_api_key, &config.mail_from) {
            (Some(api_key), Some(from)) => Self::Resend {
                http: reqwest::Client::builder()
                    .timeout(std::time::Duration::from_secs(15))
                    .build()
                    .expect("tạo HTTP client"),
                api_key: api_key.clone(),
                from: from.clone(),
            },
            _ => Self::Log { show_body: true },
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Log { show_body: false } => "log (DEV_EMAIL_CODE, không gửi)",
            Self::Log { show_body: true } => "log (in nội dung ra log)",
            Self::Resend { .. } => "resend",
        }
    }

    pub async fn send(&self, mail: &Mail) -> anyhow::Result<()> {
        match self {
            Self::Log { show_body } => {
                if *show_body {
                    tracing::info!(to = %mask_email(&mail.to), subject = %mail.subject, "[mail dev]\n{}", mail.text);
                } else {
                    // Không in tiêu đề: tiêu đề có thể chứa mã.
                    tracing::info!(to = %mask_email(&mail.to), "[mail dev] không gửi (DEV_EMAIL_CODE)");
                }
                Ok(())
            }
            Self::Resend {
                http,
                api_key,
                from,
            } => {
                let res = http
                    .post("https://api.resend.com/emails")
                    .bearer_auth(api_key.expose())
                    .json(&json!({
                        "from": from,
                        "to": [mail.to],
                        "subject": mail.subject,
                        "text": mail.text,
                    }))
                    .send()
                    .await
                    .context("gọi Resend")?;
                if !res.status().is_success() {
                    let status = res.status();
                    let body: String = res
                        .text()
                        .await
                        .unwrap_or_default()
                        .chars()
                        .take(300)
                        .collect();
                    anyhow::bail!("Resend lỗi {status}: {body}");
                }
                tracing::info!(to = %mask_email(&mail.to), "đã gửi email");
                Ok(())
            }
        }
    }

    /// Gửi ở nền: người gọi không phải chờ (và thời gian phản hồi không lộ là có gửi hay không).
    pub fn send_in_background(self: &Arc<Self>, mail: Mail) {
        let mailer = self.clone();
        tokio::spawn(async move {
            if let Err(e) = mailer.send(&mail).await {
                tracing::error!(error = ?e, to = %mask_email(&mail.to), "gửi email thất bại");
            }
        });
    }
}

/// `nguyenvana@gmail.com` → `ng***@gmail.com` (log không chứa đủ email).
pub fn mask_email(email: &str) -> String {
    match email.split_once('@') {
        Some((local, domain)) => {
            let head: String = local.chars().take(2).collect();
            format!("{head}***@{domain}")
        }
        None => "***".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks() {
        assert_eq!(mask_email("nguyenvana@gmail.com"), "ng***@gmail.com");
        assert_eq!(mask_email("a@b.vn"), "a***@b.vn");
    }
}
