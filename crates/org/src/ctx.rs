//! Kiểm quyền trong chuỗi. **Mọi** API `/chains/{chain_id}/…` đi qua đây:
//! middleware [`resolve_chain`] kiểm người gọi là thành viên → tạo [`ChainCtx`];
//! handler lấy `chain_id` từ `ChainCtx` (không lấy từ URL / body) và gọi `ctx.require(…)`.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use axum::{
    extract::{FromRequestParts, Request, State},
    http::{StatusCode, request::Parts},
    middleware::Next,
    response::{IntoResponse, Response},
};
use crewmate_apps::{Catalog, Level};
use crewmate_identity::CurrentUser;
use crewmate_kernel::{
    ApiError, ApiResult,
    ids::{BranchId, ChainId, MemberId, UserId},
};
use sqlx::PgPool;

use crate::Org;

/// Thành viên đang gọi API trong 1 chuỗi (đã kiểm: đăng nhập, là thành viên đang hoạt động, chuỗi không khoá).
/// Quyền đọc từ DB ở mỗi request: chủ chuỗi đổi quyền / gỡ thành viên có hiệu lực ngay.
/// Kiểm quyền qua [`Grants`] (`ctx.require(…)`, `ctx.is_owner`… nhờ `Deref`).
#[derive(Debug, Clone)]
pub struct ChainCtx {
    pub chain_id: ChainId,
    pub member_id: MemberId,
    pub user_id: UserId,
    pub grants: Grants,
}

impl std::ops::Deref for ChainCtx {
    type Target = Grants;

    fn deref(&self) -> &Grants {
        &self.grants
    }
}

/// Quyền của 1 thành viên (người hoặc agent) trong chuỗi: chi nhánh × menu × app đang bật.
/// **Chỗ kiểm quyền duy nhất**: API của người và công cụ của agent đều kiểm ở đây.
#[derive(Debug, Clone)]
pub struct Grants {
    pub is_owner: bool,
    /// Mọi chi nhánh, kể cả chi nhánh mở sau này.
    pub all_branches: bool,
    /// Chi nhánh được vào khi `all_branches = false`.
    pub branch_ids: Vec<BranchId>,
    permissions: HashMap<String, Level>,
    catalog: Arc<Catalog>,
    /// App (không lõi) đang bật. App lõi luôn bật.
    apps: HashSet<String>,
}

impl Grants {
    pub fn catalog(&self) -> &Arc<Catalog> {
        &self.catalog
    }

    /// App có trong danh mục và đang bật cho chuỗi (app lõi: luôn bật).
    pub fn app_enabled(&self, app_id: &str) -> bool {
        self.catalog
            .manifest(app_id)
            .is_some_and(|m| m.core || self.apps.contains(app_id))
    }

    /// **Chỗ kiểm duy nhất** "chuỗi có dùng app này không" (sau này kiểm thêm gói cước ở đây).
    /// API của app đang tắt → 404 như route không tồn tại.
    pub fn require_app(&self, app_id: &str) -> ApiResult<()> {
        if self.app_enabled(app_id) {
            Ok(())
        } else {
            Err(ApiError::not_found())
        }
    }

    /// Quyền trên menu. Menu của app đang tắt: không ai thấy (quyền vẫn giữ trong DB, bật lại thì có lại).
    /// Chủ chuỗi: sửa mọi menu. Menu chỉ chủ chuỗi: người khác luôn `None`.
    pub fn level(&self, menu_key: &str) -> Option<Level> {
        let (app, menu) = self.catalog.menu(menu_key)?;
        if !self.app_enabled(app.id) {
            return None;
        }
        if self.is_owner {
            return Some(Level::Edit);
        }
        if menu.owner_only {
            return None;
        }
        self.permissions.get(menu_key).copied()
    }

    /// Có quyền ít nhất `level` trên menu.
    pub fn can(&self, menu_key: &str, level: Level) -> bool {
        self.level(menu_key).is_some_and(|l| l >= level)
    }

    /// Kiểm quyền duy nhất cho API trong chuỗi: menu × mức × (tuỳ chọn) chi nhánh. Thiếu → 403.
    pub fn require(&self, menu_key: &str, level: Level, branch: Option<BranchId>) -> ApiResult<()> {
        if !self.can(menu_key, level) {
            return Err(ApiError::forbidden());
        }
        if let Some(b) = branch {
            self.require_branch(b)?;
        }
        Ok(())
    }

    pub fn has_branch(&self, branch: BranchId) -> bool {
        self.is_owner || self.all_branches || self.branch_ids.contains(&branch)
    }

    pub fn require_branch(&self, branch: BranchId) -> ApiResult<()> {
        if self.has_branch(branch) {
            Ok(())
        } else {
            Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden_branch",
                "Bạn không được phân công ở chi nhánh này.",
            ))
        }
    }

    /// Việc chỉ chủ chuỗi làm được (không giao được cho ai): cài app, mời / gỡ thành viên, key, sửa chuỗi…
    pub fn require_owner(&self) -> ApiResult<()> {
        if self.is_owner {
            Ok(())
        } else {
            Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "owner_only",
                "Chỉ chủ doanh nghiệp làm được việc này.",
            ))
        }
    }

    /// Quyền theo menu (chủ chuỗi: rỗng — chủ có mọi quyền).
    pub fn permissions(&self) -> impl Iterator<Item = (&str, Level)> {
        self.permissions.iter().map(|(k, v)| (k.as_str(), *v))
    }
}

/// Lấy `ChainCtx` do [`resolve_chain`] tạo. Không có (route quên gắn middleware) → 404: mặc định từ chối.
impl<S: Send + Sync> FromRequestParts<S> for ChainCtx {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        parts
            .extensions
            .get::<ChainCtx>()
            .cloned()
            .ok_or_else(ApiError::not_found)
    }
}

pub fn chain_locked() -> ApiError {
    ApiError::new(
        StatusCode::LOCKED,
        "chain_locked",
        "Doanh nghiệp này đang bị khoá. Vui lòng liên hệ hỗ trợ Crewmate.",
    )
}

/// Middleware cho `/api`: đường dẫn `/chains/{chain_id}/…` → kiểm thành viên, gắn `ChainCtx`.
/// - chưa đăng nhập → cho đi tiếp, guard của route trả 401;
/// - id sai dạng / không phải thành viên (kể cả chuỗi không tồn tại, thành viên đã bị gỡ) → 404,
///   không lộ chuỗi có tồn tại hay không;
/// - chuỗi bị khoá → 423.
pub async fn resolve_chain(State(org): State<Org>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path();
    let path = path.strip_prefix("/api").unwrap_or(path);
    let Some(rest) = path.strip_prefix("/chains/") else {
        return next.run(req).await;
    };
    let Some(user_id) = req.extensions().get::<CurrentUser>().map(|u| u.user_id) else {
        return next.run(req).await;
    };
    let Ok(chain_id) = rest
        .split('/')
        .next()
        .unwrap_or_default()
        .parse::<ChainId>()
    else {
        return ApiError::not_found().into_response();
    };
    match load(org.db(), org.catalog(), chain_id, user_id).await {
        Ok(Some((_, true))) => chain_locked().into_response(),
        Ok(Some((ctx, false))) => {
            req.extensions_mut().insert(ctx);
            next.run(req).await
        }
        Ok(None) => ApiError::not_found().into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

#[derive(sqlx::FromRow)]
struct MemberRow {
    member_id: MemberId,
    is_owner: bool,
    all_branches: bool,
    chain_status: String,
    apps: Vec<String>,
}

macro_rules! member_select {
    () => {
        "SELECT m.id AS member_id, m.is_owner, m.all_branches, c.status AS chain_status,
            ARRAY(SELECT a.app_id FROM chain_apps a WHERE a.chain_id = c.id AND a.status = 'enabled') AS apps
         FROM members m JOIN chains c ON c.id = m.chain_id"
    };
}

/// Thành viên người đang hoạt động của user trong chuỗi + chuỗi có bị khoá không.
async fn load(
    db: &PgPool,
    catalog: &Arc<Catalog>,
    chain_id: ChainId,
    user_id: UserId,
) -> sqlx::Result<Option<(ChainCtx, bool)>> {
    let row: Option<MemberRow> = sqlx::query_as(concat!(
        member_select!(),
        " WHERE m.chain_id = $1 AND m.user_id = $2 AND m.kind = 'human' AND m.status = 'active'"
    ))
    .bind(chain_id)
    .bind(user_id)
    .fetch_optional(db)
    .await?;
    let Some(row) = row else { return Ok(None) };
    let locked = row.chain_status == "locked";
    let member_id = row.member_id;
    let grants = grants(db, catalog, chain_id, row).await?;
    Ok(Some((
        ChainCtx {
            chain_id,
            member_id,
            user_id,
            grants,
        },
        locked,
    )))
}

/// Quyền của 1 thành viên bất kỳ (người / agent / tích hợp, chưa bị gỡ) — để agent dùng công cụ
/// theo đúng quyền của nó. Không có → `None`.
pub async fn member_grants(
    db: &PgPool,
    catalog: &Arc<Catalog>,
    chain_id: ChainId,
    member_id: MemberId,
) -> sqlx::Result<Option<Grants>> {
    let row: Option<MemberRow> = sqlx::query_as(concat!(
        member_select!(),
        " WHERE m.chain_id = $1 AND m.id = $2 AND m.status <> 'removed'"
    ))
    .bind(chain_id)
    .bind(member_id)
    .fetch_optional(db)
    .await?;
    match row {
        Some(row) => Ok(Some(grants(db, catalog, chain_id, row).await?)),
        None => Ok(None),
    }
}

async fn grants(
    db: &PgPool,
    catalog: &Arc<Catalog>,
    chain_id: ChainId,
    row: MemberRow,
) -> sqlx::Result<Grants> {
    let (branch_ids, permissions) = if row.is_owner {
        (Vec::new(), HashMap::new())
    } else {
        let branch_ids: Vec<BranchId> = sqlx::query_scalar(
            "SELECT branch_id FROM member_branches WHERE chain_id = $1 AND member_id = $2",
        )
        .bind(chain_id)
        .bind(row.member_id)
        .fetch_all(db)
        .await?;
        let perms: Vec<(String, String)> = sqlx::query_as(
            "SELECT menu_key, level FROM member_permissions WHERE chain_id = $1 AND member_id = $2",
        )
        .bind(chain_id)
        .bind(row.member_id)
        .fetch_all(db)
        .await?;
        let permissions = perms
            .into_iter()
            .filter_map(|(k, l)| Level::parse(&l).map(|l| (k, l)))
            .collect();
        (branch_ids, permissions)
    };
    Ok(Grants {
        is_owner: row.is_owner,
        all_branches: row.all_branches,
        branch_ids,
        permissions,
        catalog: catalog.clone(),
        apps: row.apps.into_iter().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crewmate_apps::{App, AppManifest, Category, Declared, Menu};

    static SHOP: AppManifest = AppManifest {
        id: "shop",
        name: "Shop",
        summary: "",
        description_md: "",
        category: Category::Sales,
        core: false,
        depends_on: &[],
        menus: &[Menu {
            key: "orders",
            label: "Đơn",
            owner_only: false,
        }],
    };

    fn catalog() -> Arc<Catalog> {
        let mut apps = [crate::core_apps::apps(), crate::core_apps::trailing_apps()].concat();
        apps.push(Arc::new(Declared(&SHOP)) as Arc<dyn App>);
        Arc::new(Catalog::new(apps, vec![]))
    }

    fn staff(perms: &[(&str, Level)], branches: Vec<BranchId>) -> ChainCtx {
        ChainCtx {
            chain_id: ChainId::new(),
            member_id: MemberId::new(),
            user_id: UserId::new(),
            grants: Grants {
                is_owner: false,
                all_branches: false,
                branch_ids: branches,
                permissions: perms.iter().map(|(k, l)| (k.to_string(), *l)).collect(),
                catalog: catalog(),
                apps: HashSet::new(),
            },
        }
    }

    #[test]
    fn levels_and_branches() {
        let b1 = BranchId::new();
        let b2 = BranchId::new();
        let ctx = staff(
            &[("settings", Level::View), ("team", Level::Edit)],
            vec![b1],
        );
        assert!(ctx.require("settings", Level::View, None).is_ok());
        assert!(ctx.require("settings", Level::Edit, None).is_err());
        assert!(ctx.require("team", Level::Edit, Some(b1)).is_ok());
        assert!(ctx.require("team", Level::Edit, Some(b2)).is_err());
        assert!(ctx.require("knowledge", Level::View, None).is_err());
        assert!(ctx.require_owner().is_err());
    }

    #[test]
    fn owner_only_menu_cannot_be_granted() {
        let ctx = staff(&[("apps", Level::Edit), ("khong-co", Level::Edit)], vec![]);
        assert_eq!(ctx.level("apps"), None);
        assert_eq!(ctx.level("khong-co"), None);
    }

    #[test]
    fn owner_has_everything() {
        let mut ctx = staff(&[], vec![]);
        ctx.grants.is_owner = true;
        assert!(
            ctx.require("apps", Level::Edit, Some(BranchId::new()))
                .is_ok()
        );
        assert!(ctx.require_owner().is_ok());
    }

    #[test]
    fn disabled_app_hides_its_menus_even_from_owner() {
        let mut ctx = staff(&[("orders", Level::Edit)], vec![]);
        assert_eq!(ctx.level("orders"), None);
        assert!(ctx.require_app("shop").is_err());
        assert!(ctx.require_app("core.team").is_ok());
        assert!(ctx.require_app("khong-co").is_err());
        ctx.grants.apps.insert("shop".into());
        assert_eq!(ctx.level("orders"), Some(Level::Edit));
        assert!(ctx.require_app("shop").is_ok());

        let mut owner = staff(&[], vec![]);
        owner.grants.is_owner = true;
        assert_eq!(owner.level("orders"), None);
        assert_eq!(owner.level("khong-co"), None);
        owner.grants.apps.insert("shop".into());
        assert_eq!(owner.level("orders"), Some(Level::Edit));
    }
}
