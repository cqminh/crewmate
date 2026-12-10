//! Đăng bài lên các kênh đã nối (qua Zernio): soạn 1 lần, chọn nhiều trang, đăng ngay hoặc hẹn giờ.
//!
//! - Ảnh / video: tải lên kho của Zernio (`POST …/posts/media`, server xin link rồi đẩy tệp lên — key không ra
//!   khỏi server) hoặc dán link https.
//! - Nhiều kênh cùng 1 key Zernio → 1 bài bên Zernio; khác key → mỗi key 1 bài. Trạng thái từng kênh lưu ở
//!   `post_targets`; bài hẹn giờ / đang đăng được hỏi lại Zernio khi mở danh sách.
//! - "AI viết giúp": soạn nội dung từ vài ý của người dùng, qua `Ai::acquire` (đếm vào lượng dùng của doanh nghiệp,
//!   key AI riêng nếu có). AI không được tự bịa giá / khuyến mãi.
//! - "Bài trên trang": đọc bài của 1 trang từ Zernio (`/analytics`, gồm cả bài đăng thẳng trên mạng xã hội) kèm
//!   số liệu tương tác. Chỉ đọc, không lưu DB; giữ tạm trong bộ nhớ vài phút vì Zernio giới hạn số lần gọi.
//! - Quyền: menu "Đăng bài" (xem / sửa).

mod handlers;
mod page_posts;

use std::sync::{Arc, Mutex};

use axum::{
    extract::{DefaultBodyLimit, FromRef},
    routing::{delete, get, post},
};
use crewmate_ai::Ai;
use crewmate_apps::{App, AppManifest, Category, Menu};
use crewmate_channels::Channels;
use crewmate_identity::{Access, ApiRouter};
use crewmate_kernel::define_id;
use sqlx::{PgPool, migrate::Migrator};
use utoipa::OpenApi;

pub use handlers::{
    AiWriteInput, AiWriteResult, CreatePostInput, MediaItem, PostChannel, PostTargetView, PostView,
    PostsPage,
};
pub use page_posts::{PagePost, PagePostMetrics, PagePostsResult};

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

pub const APP_ID: &str = "core.posts";
pub const MENU: &str = "posts";

/// Tệp tải lên tối đa (ảnh / video ngắn).
pub const MAX_UPLOAD: usize = 25 * 1024 * 1024;

define_id!(
    /// 1 bài đăng.
    PostId
);

static MANIFEST: AppManifest = AppManifest {
    id: APP_ID,
    name: "Đăng bài",
    summary: "Soạn bài 1 lần, đăng lên nhiều trang mạng xã hội, đăng ngay hoặc hẹn giờ; AI viết giúp.",
    description_md: "",
    category: Category::Core,
    core: true,
    depends_on: &[],
    menus: &[Menu {
        key: MENU,
        label: "Đăng bài",
        owner_only: false,
    }],
};

struct PostsApp;

impl App for PostsApp {
    fn manifest(&self) -> &'static AppManifest {
        &MANIFEST
    }
}

pub fn apps() -> Vec<Arc<dyn App>> {
    vec![Arc::new(PostsApp)]
}

#[derive(Clone)]
pub struct Posts(Arc<Inner>);

struct Inner {
    db: PgPool,
    channels: Channels,
    ai: Ai,
    page_cache: Mutex<page_posts::Cache>,
}

impl Posts {
    pub fn new(db: PgPool, channels: Channels, ai: Ai) -> Self {
        Self(Arc::new(Inner {
            db,
            channels,
            ai,
            page_cache: Mutex::default(),
        }))
    }

    pub(crate) fn db(&self) -> &PgPool {
        &self.0.db
    }

    pub(crate) fn channels(&self) -> &Channels {
        &self.0.channels
    }

    pub(crate) fn ai(&self) -> &Ai {
        &self.0.ai
    }

    pub(crate) fn page_cache(&self) -> std::sync::MutexGuard<'_, page_posts::Cache> {
        self.0.page_cache.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Posts: FromRef<S>,
{
    ApiRouter::new()
        .route(
            "/chains/{chain_id}/posts",
            Access::Chain,
            get(handlers::list).post(handlers::create),
        )
        .route(
            "/chains/{chain_id}/posts/media",
            Access::Chain,
            post(handlers::upload).layer(DefaultBodyLimit::max(MAX_UPLOAD)),
        )
        .route(
            "/chains/{chain_id}/posts/ai-write",
            Access::Chain,
            post(handlers::ai_write),
        )
        .route(
            "/chains/{chain_id}/posts/page-posts",
            Access::Chain,
            get(page_posts::list),
        )
        .route(
            "/chains/{chain_id}/posts/{post_id}",
            Access::Chain,
            delete(handlers::cancel),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        handlers::list,
        handlers::create,
        handlers::upload,
        handlers::ai_write,
        handlers::cancel,
        page_posts::list,
    ),
    tags((name = "posts", description = "Đăng bài lên mạng xã hội"))
)]
pub struct ApiDoc;
