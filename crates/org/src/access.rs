//! Phạm vi + quyền của 1 thành viên (chi nhánh × menu): kiểm đầu vào, đọc / ghi DB.
//! Dùng chung cho lời mời, sửa thành viên, vai mẫu.

use std::collections::{BTreeMap, BTreeSet};

use crewmate_kernel::{
    ApiError, ApiResult,
    ids::{BranchId, ChainId, MemberId},
};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;

use crate::{Level, menu};

/// Quyền trên 1 menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Permission {
    pub menu: String,
    pub level: Level,
}

/// Quyền theo menu, đã kiểm: menu có thật, không phải menu chỉ chủ chuỗi, không trùng.
pub(crate) type PermissionMap = BTreeMap<String, Level>;

pub(crate) fn permissions(input: &[Permission]) -> ApiResult<PermissionMap> {
    let mut map = PermissionMap::new();
    for p in input {
        if menu::find(&p.menu).is_none_or(|m| m.owner_only) {
            return Err(ApiError::bad_request(
                "invalid_permission",
                "Quyền không hợp lệ.",
            ));
        }
        if map.insert(p.menu.clone(), p.level).is_some() {
            return Err(ApiError::bad_request(
                "invalid_permission",
                "Mỗi menu chỉ chọn 1 mức quyền.",
            ));
        }
    }
    Ok(map)
}

/// Quyền lưu trong DB (jsonb của lời mời / vai mẫu) → danh sách trả web. Bỏ menu không còn / không giao được.
pub(crate) fn from_map(map: &PermissionMap) -> Vec<Permission> {
    menu::all()
        .iter()
        .filter(|m| !m.owner_only)
        .filter_map(|m| {
            map.get(m.key).map(|level| Permission {
                menu: m.key.to_owned(),
                level: *level,
            })
        })
        .collect()
}

/// Phạm vi + quyền đã kiểm.
pub(crate) struct Scope {
    pub all_branches: bool,
    /// Rỗng khi `all_branches`.
    pub branch_ids: Vec<BranchId>,
    pub permissions: PermissionMap,
}

impl Scope {
    /// Kiểm phạm vi: chi nhánh phải thuộc chuỗi này; không phải mọi chi nhánh thì chọn ít nhất 1.
    pub async fn validate(
        conn: &mut PgConnection,
        chain_id: ChainId,
        all_branches: bool,
        branch_ids: &[BranchId],
        permissions: &[Permission],
    ) -> ApiResult<Self> {
        let permissions = self::permissions(permissions)?;
        if all_branches {
            return Ok(Self {
                all_branches,
                branch_ids: Vec::new(),
                permissions,
            });
        }
        let ids: Vec<BranchId> = branch_ids
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if ids.is_empty() {
            return Err(ApiError::bad_request(
                "no_branch",
                "Chọn ít nhất 1 chi nhánh.",
            ));
        }
        let found: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM branches WHERE chain_id = $1 AND id = ANY($2)",
        )
        .bind(chain_id)
        .bind(&ids)
        .fetch_one(&mut *conn)
        .await?;
        if found != ids.len() as i64 {
            return Err(ApiError::bad_request(
                "invalid_branch",
                "Chi nhánh không hợp lệ.",
            ));
        }
        Ok(Self {
            all_branches,
            branch_ids: ids,
            permissions,
        })
    }

    /// Ghi đè phạm vi + quyền của thành viên (gọi trong transaction).
    pub async fn write(
        &self,
        conn: &mut PgConnection,
        chain_id: ChainId,
        member_id: MemberId,
    ) -> sqlx::Result<()> {
        sqlx::query(
            "UPDATE members SET all_branches = $3, updated_at = now() WHERE chain_id = $1 AND id = $2",
        )
        .bind(chain_id)
        .bind(member_id)
        .bind(self.all_branches)
        .execute(&mut *conn)
        .await?;
        clear(conn, chain_id, member_id).await?;
        sqlx::query(
            "INSERT INTO member_branches (chain_id, member_id, branch_id)
             SELECT $1, $2, unnest($3::uuid[])",
        )
        .bind(chain_id)
        .bind(member_id)
        .bind(&self.branch_ids)
        .execute(&mut *conn)
        .await?;
        let (menus, levels): (Vec<&str>, Vec<&str>) = self
            .permissions
            .iter()
            .map(|(k, l)| (k.as_str(), l.as_str()))
            .unzip();
        sqlx::query(
            "INSERT INTO member_permissions (chain_id, member_id, menu_key, level)
             SELECT $1, $2, k, l FROM unnest($3::text[], $4::text[]) AS t(k, l)",
        )
        .bind(chain_id)
        .bind(member_id)
        .bind(&menus)
        .bind(&levels)
        .execute(&mut *conn)
        .await?;
        Ok(())
    }
}

/// Xoá hết chi nhánh + quyền của thành viên.
pub(crate) async fn clear(
    conn: &mut PgConnection,
    chain_id: ChainId,
    member_id: MemberId,
) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM member_branches WHERE chain_id = $1 AND member_id = $2")
        .bind(chain_id)
        .bind(member_id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM member_permissions WHERE chain_id = $1 AND member_id = $2")
        .bind(chain_id)
        .bind(member_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(menu: &str, level: Level) -> Permission {
        Permission {
            menu: menu.into(),
            level,
        }
    }

    #[test]
    fn rejects_unknown_owner_only_and_duplicate_menus() {
        assert!(permissions(&[p("team", Level::Edit), p("settings", Level::View)]).is_ok());
        assert!(permissions(&[p("khong-co", Level::View)]).is_err());
        assert!(permissions(&[p("apps", Level::View)]).is_err());
        assert!(permissions(&[p("team", Level::View), p("team", Level::Edit)]).is_err());
    }

    #[test]
    fn stored_map_drops_menus_that_cannot_be_granted() {
        let map: PermissionMap = [
            ("team".to_owned(), Level::Edit),
            ("apps".to_owned(), Level::Edit),
            ("da-bo".to_owned(), Level::View),
        ]
        .into();
        assert_eq!(from_map(&map), vec![p("team", Level::Edit)]);
    }
}
