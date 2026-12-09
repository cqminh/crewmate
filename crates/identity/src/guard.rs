//! Mức bảo vệ của route. **Mặc định từ chối**: router API chỉ thêm được route qua [`ApiRouter::route`],
//! bắt buộc khai báo [`Access`] — không có cách thêm route "quên" kiểm đăng nhập.

use axum::{
    Router,
    extract::{FromRequestParts, OptionalFromRequestParts, Request, State},
    http::request::Parts,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::MethodRouter,
};
use crewmate_kernel::ApiError;

use crate::{CurrentUser, Identity, SystemRole, session};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Ai cũng gọi được (đăng ký, đăng nhập, health…).
    Public,
    /// Phải đăng nhập. Không có phiên → 401.
    User,
    /// Admin hệ thống. Không phải admin (kể cả chưa đăng nhập) → 404, không lộ là route có tồn tại.
    Admin,
    /// Thành viên chuỗi: đường dẫn bắt buộc bắt đầu bằng `/chains/{chain_id}`. Chưa đăng nhập → 401;
    /// không phải thành viên → 404; chuỗi bị khoá → 423. Phần kiểm thành viên do crate `org` làm
    /// (middleware `resolve_chain` + extractor `ChainCtx`, thiếu thì từ chối).
    Chain,
}

/// Tiền tố bắt buộc của route [`Access::Chain`].
pub const CHAIN_PREFIX: &str = "/chains/{chain_id}";

#[derive(Debug, Clone)]
pub struct RouteInfo {
    /// Đường dẫn trong `/api`, vd `/auth/login`.
    pub path: String,
    pub access: Access,
}

pub struct ApiRouter<S> {
    router: Router<S>,
    routes: Vec<RouteInfo>,
}

impl<S> Default for ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    fn default() -> Self {
        Self {
            router: Router::new(),
            routes: Vec::new(),
        }
    }
}

impl<S> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
{
    pub fn new() -> Self {
        Self::default()
    }

    pub fn route(mut self, path: &str, access: Access, method_router: MethodRouter<S>) -> Self {
        if let Some(existing) = self.routes.iter().find(|r| r.path == path) {
            assert_eq!(
                existing.access, access,
                "{path}: mọi method của 1 đường dẫn phải cùng mức bảo vệ"
            );
        }
        let in_chain = path == CHAIN_PREFIX || path.starts_with(&format!("{CHAIN_PREFIX}/"));
        assert_eq!(
            access == Access::Chain,
            in_chain,
            "{path}: route dưới {CHAIN_PREFIX} phải (và chỉ nó mới được) khai báo Access::Chain"
        );
        let method_router = match access {
            Access::Public => method_router,
            Access::User | Access::Chain => {
                method_router.route_layer(middleware::from_fn(require_user))
            }
            Access::Admin => method_router.route_layer(middleware::from_fn(require_admin)),
        };
        self.router = self.router.route(path, method_router);
        self.routes.push(RouteInfo {
            path: path.to_owned(),
            access,
        });
        self
    }

    pub fn merge(mut self, other: Self) -> Self {
        self.router = self.router.merge(other.router);
        self.routes.extend(other.routes);
        self
    }

    pub fn routes(&self) -> &[RouteInfo] {
        &self.routes
    }

    pub fn into_parts(self) -> (Router<S>, Vec<RouteInfo>) {
        (self.router, self.routes)
    }
}

async fn require_user(req: Request, next: Next) -> Response {
    if req.extensions().get::<CurrentUser>().is_some() {
        next.run(req).await
    } else {
        ApiError::unauthorized().into_response()
    }
}

async fn require_admin(req: Request, next: Next) -> Response {
    match req.extensions().get::<CurrentUser>() {
        Some(u) if u.system_role == SystemRole::Admin => next.run(req).await,
        _ => ApiError::not_found().into_response(),
    }
}

/// Middleware chạy cho mọi request `/api`: đọc cookie phiên → gắn `CurrentUser` vào request.
/// Handler không tự đọc cookie; chỉ dùng extractor `CurrentUser` / `Option<CurrentUser>`.
pub async fn resolve_principal(
    State(identity): State<Identity>,
    mut req: Request,
    next: Next,
) -> Response {
    if let Some(token) = identity.cookie().read(req.headers()) {
        match session::lookup(identity.db(), &token).await {
            Ok(Some(user)) => {
                req.extensions_mut().insert(user);
            }
            Ok(None) => {}
            Err(e) => return ApiError::from(e).into_response(),
        }
    }
    next.run(req).await
}

impl<S: Send + Sync> FromRequestParts<S> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<CurrentUser>()
            .cloned()
            .ok_or_else(ApiError::unauthorized)
    }
}

impl<S: Send + Sync> OptionalFromRequestParts<S> for CurrentUser {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Option<Self>, Self::Rejection> {
        Ok(parts.extensions.get::<CurrentUser>().cloned())
    }
}
