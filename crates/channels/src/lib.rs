//! Kênh kết nối: nối tài khoản mạng xã hội (Facebook Page, Instagram, TikTok…) vào doanh nghiệp qua Zernio.
//!
//! - **Người dùng chỉ thấy mạng xã hội**: bấm "Kết nối" → trang cấp quyền của mạng xã hội (qua Zernio) →
//!   chọn trang → quay về app. Không cần biết key nào được dùng.
//! - **Key Zernio do chủ doanh nghiệp thêm, bao nhiêu cũng được** (chốt 10/12/2026). Mỗi tài khoản Zernio
//!   miễn phí 2 kết nối → lúc kết nối, hệ thống tự chọn key còn ít kết nối nhất; Zernio báo hết chỗ (402)
//!   thì thử key kế. Key + secret webhook mã hoá (`kernel::cipher`), không bao giờ trả về web.
//! - Mỗi key 1 webhook riêng `POST /api/webhooks/zernio/{key_id}` (HMAC-SHA256 trên body thô, secret do
//!   server sinh). Sự kiện lưu vào `channel_events` rồi trả 200 ngay; Hộp thư khách xử lý sau.
//! - Chỉ chủ doanh nghiệp: thêm / gỡ key, kết nối, ngắt kết nối. Thành viên có quyền menu "Kênh kết nối"
//!   xem danh sách kênh.

mod connect;
mod existing;
mod handlers;
mod keys;
mod webhook;
pub mod zernio;

use std::sync::Arc;

use axum::{
    extract::FromRef,
    routing::{delete, get, post},
};
use crewmate_apps::{App, AppManifest, Category, Menu};
use crewmate_identity::{Access, ApiRouter};
use crewmate_kernel::{ApiError, ApiResult, Config, SecretString, cipher::Cipher, define_id};
use serde::Serialize;
use sqlx::{PgPool, migrate::Migrator};
use utoipa::{OpenApi, ToSchema};

pub use handlers::{ChannelStatus, ChannelView, ChannelsPage, KeyView, PlatformView};
pub use zernio::Zernio;

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

pub const APP_ID: &str = "core.channels";
pub const MENU: &str = "channels";
/// Địa chỉ API Zernio mặc định.
pub const ZERNIO_BASE: &str = "https://zernio.com/api/v1";

define_id!(
    /// 1 tài khoản mạng xã hội đã nối vào doanh nghiệp.
    ChannelId
);
define_id!(
    /// 1 key Zernio của doanh nghiệp.
    ZernioKeyId
);

/// Mục đích mã hoá (AAD): bản mã chép sang cột khác không giải mã được.
const KEY_PURPOSE: &str = "zernio_keys.key";
const SECRET_PURPOSE: &str = "zernio_keys.webhook_secret";

/// Năng lực của 1 nền tảng (hiện trên thẻ kết nối).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Feature {
    /// Tin nhắn riêng.
    Messages,
    /// Bình luận dưới bài.
    Comments,
    /// Đánh giá.
    Reviews,
}

/// 1 mạng xã hội trên trang Kênh kết nối.
pub struct Platform {
    pub key: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub features: &'static [Feature],
    /// Kết nối qua Zernio được chưa (`false` = "Sắp có").
    pub available: bool,
    /// Quyền xin khi cấp quyền (Zernio `scopes`); `None` = mặc định của Zernio.
    pub scopes: Option<&'static str>,
}

use Feature::{Comments, Messages, Reviews};

/// Thứ tự hiển thị. Tên `key` = tên nền tảng của Zernio (`GET /connect/{key}`).
pub const PLATFORMS: &[Platform] = &[
    Platform {
        key: "facebook",
        name: "Facebook Page",
        summary: "Tin nhắn Messenger và bình luận dưới bài đăng của Page.",
        features: &[Messages, Comments, Reviews],
        available: true,
        scopes: Some("messaging,comments"),
    },
    Platform {
        key: "instagram",
        name: "Instagram",
        summary: "Tin nhắn và bình luận của tài khoản Instagram doanh nghiệp.",
        features: &[Messages, Comments],
        available: true,
        scopes: Some("messaging,comments"),
    },
    Platform {
        key: "tiktok",
        name: "TikTok",
        summary: "Tin nhắn và bình luận của tài khoản TikTok.",
        features: &[Messages, Comments],
        available: true,
        scopes: None,
    },
    Platform {
        key: "zalo",
        name: "Zalo OA",
        summary: "Tin nhắn của Zalo Official Account.",
        features: &[Messages],
        available: false,
        scopes: None,
    },
    Platform {
        key: "threads",
        name: "Threads",
        summary: "Bình luận dưới bài đăng Threads.",
        features: &[Comments],
        available: true,
        scopes: None,
    },
    Platform {
        key: "youtube",
        name: "YouTube",
        summary: "Bình luận dưới video của kênh.",
        features: &[Comments],
        available: true,
        scopes: None,
    },
    Platform {
        key: "googlebusiness",
        name: "Google Business",
        summary: "Đánh giá của doanh nghiệp trên Google Maps.",
        features: &[Reviews],
        available: true,
        scopes: None,
    },
    Platform {
        key: "whatsapp",
        name: "WhatsApp",
        summary: "Tin nhắn WhatsApp Business.",
        features: &[Messages],
        available: false,
        scopes: None,
    },
    Platform {
        key: "telegram",
        name: "Telegram",
        summary: "Tin nhắn qua bot Telegram.",
        features: &[Messages],
        available: false,
        scopes: None,
    },
];

pub fn platform(key: &str) -> Option<&'static Platform> {
    PLATFORMS.iter().find(|p| p.key == key)
}

static CHANNELS_APP: AppManifest = AppManifest {
    id: APP_ID,
    name: "Kênh kết nối",
    summary: "Kết nối Facebook, Instagram, TikTok… để gom tin nhắn, bình luận của khách về một nơi.",
    description_md: "",
    category: Category::Core,
    core: true,
    depends_on: &[],
    menus: &[Menu {
        key: MENU,
        label: "Kênh kết nối",
        owner_only: false,
    }],
};

struct ChannelsApp;

impl App for ChannelsApp {
    fn manifest(&self) -> &'static AppManifest {
        &CHANNELS_APP
    }
}

pub fn apps() -> Vec<Arc<dyn App>> {
    vec![Arc::new(ChannelsApp)]
}

/// 1 kênh đang nối, đủ để gọi Zernio thay doanh nghiệp. Key không bao giờ ra khỏi server.
pub struct ChannelHandle {
    pub channel_id: ChannelId,
    pub key_id: ZernioKeyId,
    /// Id tài khoản bên Zernio.
    pub account_id: String,
    pub platform: String,
    pub name: String,
    pub key: SecretString,
}

#[derive(Clone)]
pub struct Channels(Arc<Inner>);

struct Inner {
    db: PgPool,
    cipher: Option<Arc<Cipher>>,
    zernio: Zernio,
    /// Địa chỉ https công khai để Zernio gửi webhook về; không có → lưu key được nhưng chưa nhận tin.
    public_base_url: Option<String>,
}

impl Channels {
    pub fn new(db: PgPool, config: &Config) -> Self {
        Self::with_zernio(
            db,
            config.cipher.clone(),
            Zernio::new(config.zernio_base_url.clone()),
            config.public_base_url.clone(),
        )
    }

    /// Như [`new`](Self::new) với Zernio / địa chỉ công khai khác (test dùng Zernio giả).
    pub fn with_zernio(
        db: PgPool,
        cipher: Option<Arc<Cipher>>,
        zernio: Zernio,
        public_base_url: Option<String>,
    ) -> Self {
        Self(Arc::new(Inner {
            db,
            cipher,
            zernio,
            public_base_url: public_base_url.map(|u| u.trim_end_matches('/').to_owned()),
        }))
    }

    fn db(&self) -> &PgPool {
        &self.0.db
    }

    fn zernio(&self) -> &Zernio {
        &self.0.zernio
    }

    fn cipher(&self) -> ApiResult<&Cipher> {
        self.0.cipher.as_deref().ok_or_else(|| {
            ApiError::new(
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "encryption_unavailable",
                "Máy chủ chưa có khoá mã hoá (TOKEN_ENCRYPTION_KEYS) nên chưa lưu được key.",
            )
        })
    }

    /// Giải mã key / secret đã lưu.
    fn open(&self, purpose: &str, sealed: &str) -> ApiResult<SecretString> {
        self.cipher()?
            .decrypt(purpose, sealed)
            .map_err(|e| ApiError::Internal(anyhow::anyhow!("giải mã {purpose}: {e}")))
    }

    /// Kênh đang nối của doanh nghiệp kèm key để gọi Zernio (cho Hộp thư khách, Đăng bài).
    /// Không có / đã ngắt / không thuộc doanh nghiệp → `None`.
    pub async fn handle(
        &self,
        chain_id: crewmate_kernel::ids::ChainId,
        channel_id: ChannelId,
    ) -> ApiResult<Option<ChannelHandle>> {
        let row: Option<(ZernioKeyId, String, String, String, String)> = sqlx::query_as(
            "SELECT c.key_id, c.account_id, c.platform, c.name, k.key_enc
             FROM channels c JOIN zernio_keys k ON k.chain_id = c.chain_id AND k.id = c.key_id
             WHERE c.chain_id = $1 AND c.id = $2 AND c.status <> 'disconnected'",
        )
        .bind(chain_id)
        .bind(channel_id)
        .fetch_optional(self.db())
        .await?;
        let Some((key_id, account_id, platform, name, sealed)) = row else {
            return Ok(None);
        };
        Ok(Some(ChannelHandle {
            channel_id,
            key_id,
            account_id,
            platform,
            name,
            key: self.open(KEY_PURPOSE, &sealed)?,
        }))
    }

    /// 1 key đang dùng được của doanh nghiệp (vd để tải ảnh lên trước khi đăng bài).
    pub async fn any_key(
        &self,
        chain_id: crewmate_kernel::ids::ChainId,
    ) -> ApiResult<Option<SecretString>> {
        let sealed: Option<String> = sqlx::query_scalar(
            "SELECT key_enc FROM zernio_keys WHERE chain_id = $1 AND status = 'ok' ORDER BY created_at LIMIT 1",
        )
        .bind(chain_id)
        .fetch_optional(self.db())
        .await?;
        sealed.map(|s| self.open(KEY_PURPOSE, &s)).transpose()
    }

    /// Client Zernio gọi bằng 1 key.
    pub fn api<'a>(&'a self, key: &'a SecretString) -> zernio::ZernioApi<'a> {
        self.zernio().with_key(key.expose())
    }

    /// URL webhook của 1 key; `None` khi máy chủ chưa có địa chỉ https công khai.
    fn webhook_url(&self, key_id: ZernioKeyId) -> Option<String> {
        self.0
            .public_base_url
            .as_deref()
            .filter(|u| u.starts_with("https://"))
            .map(|base| format!("{base}/api/webhooks/zernio/{key_id}"))
    }

    /// Lúc khởi động: địa chỉ máy chủ đổi (tunnel dev, đổi tên miền) hoặc lần trước lỗi →
    /// đăng ký lại webhook cho mọi key. Chạy nền, lỗi chỉ ghi log + `webhook_error`.
    pub fn spawn_webhook_sync(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            match keys::sync_webhooks(&this).await {
                Ok(0) => {}
                Ok(n) => tracing::info!("đã đăng ký lại webhook Zernio cho {n} key"),
                Err(e) => tracing::warn!("đồng bộ webhook Zernio lỗi: {e}"),
            }
            match existing::import_all(&this).await {
                Ok(0) => {}
                Ok(n) => tracing::info!("đã nạp {n} trang có sẵn trên Zernio"),
                Err(e) => tracing::warn!("nạp trang có sẵn trên Zernio lỗi: {e:?}"),
            }
        });
    }
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Channels: FromRef<S>,
{
    ApiRouter::new()
        .route(
            "/chains/{chain_id}/channels",
            Access::Chain,
            get(handlers::page),
        )
        .route(
            "/chains/{chain_id}/channels/connect",
            Access::Chain,
            post(connect::start),
        )
        .route(
            "/chains/{chain_id}/channels/zernio-accounts",
            Access::Chain,
            get(existing::list),
        )
        .route(
            "/chains/{chain_id}/channels/use-existing",
            Access::Chain,
            post(existing::use_existing),
        )
        .route(
            "/chains/{chain_id}/channels/{channel_id}",
            Access::Chain,
            delete(handlers::disconnect),
        )
        .route(
            "/chains/{chain_id}/zernio-keys",
            Access::Chain,
            post(keys::add_key),
        )
        .route(
            "/chains/{chain_id}/zernio-keys/{key_id}",
            Access::Chain,
            delete(keys::remove_key),
        )
        .route(
            "/chains/{chain_id}/zernio-keys/{key_id}/webhook",
            Access::Chain,
            post(keys::retry_webhook),
        )
        // Mạng xã hội (qua Zernio) đưa trình duyệt về đây sau khi cấp quyền. Không cần phiên hợp lệ
        // để trả lời (chuyển về trang đăng nhập); token 1 lần gắn với đúng người bắt đầu kết nối.
        .route(
            "/connect/zernio/{token}",
            Access::Public,
            get(connect::callback),
        )
        // Zernio đẩy sự kiện: xác thực bằng chữ ký HMAC, không bằng phiên.
        .route(
            "/webhooks/zernio/{key_id}",
            Access::Public,
            post(webhook::receive),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        handlers::page,
        handlers::disconnect,
        connect::start,
        connect::callback,
        existing::list,
        existing::use_existing,
        keys::add_key,
        keys::remove_key,
        keys::retry_webhook,
        webhook::receive,
    ),
    tags((name = "channels", description = "Kênh kết nối: mạng xã hội qua Zernio"))
)]
pub struct ApiDoc;
