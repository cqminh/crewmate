//! Nguồn việc: mỗi nguồn (vd 1 Page) chỉ 1 agent phụ trách. Chưa có kênh nên chưa có API;
//! kênh (connector) gọi [`assign`] / [`release`] khi chủ chuỗi chọn nguồn cho agent.

use crewmate_kernel::{
    ApiError, ApiResult,
    ids::{ChainId, MemberId},
};
use sqlx::PgConnection;

/// Giao nguồn cho agent. Nguồn đã do agent khác phụ trách → 409 `source_taken`
/// ("đang do agent … phụ trách"), phải gỡ bên kia trước. Giao lại cho chính agent đó → không đổi gì.
pub async fn assign(
    conn: &mut PgConnection,
    chain_id: ChainId,
    source_key: &str,
    agent_id: MemberId,
) -> ApiResult<()> {
    let holder: Option<(MemberId, String)> = sqlx::query_as(
        "SELECT s.agent_member_id, m.display_name FROM agent_sources s
         JOIN members m ON m.chain_id = s.chain_id AND m.id = s.agent_member_id
         WHERE s.chain_id = $1 AND s.source_key = $2 FOR UPDATE OF s",
    )
    .bind(chain_id)
    .bind(source_key)
    .fetch_optional(&mut *conn)
    .await?;
    match holder {
        Some((id, _)) if id == agent_id => Ok(()),
        Some((_, name)) => Err(ApiError::conflict(
            "source_taken",
            format!("Nguồn này đang do agent {name} phụ trách. Gỡ bên đó trước."),
        )),
        None => {
            // 2 yêu cầu cùng lúc: khoá chính (chain_id, source_key) chặn dòng thứ 2.
            let r = sqlx::query(
                "INSERT INTO agent_sources (chain_id, source_key, agent_member_id) VALUES ($1, $2, $3)
                 ON CONFLICT (chain_id, source_key) DO NOTHING",
            )
            .bind(chain_id)
            .bind(source_key)
            .bind(agent_id)
            .execute(&mut *conn)
            .await?;
            if r.rows_affected() == 0 {
                return Err(ApiError::conflict(
                    "source_taken",
                    "Nguồn này vừa được giao cho agent khác.",
                ));
            }
            Ok(())
        }
    }
}

/// Gỡ nguồn khỏi agent (không phải agent đang giữ → không làm gì).
pub async fn release(
    conn: &mut PgConnection,
    chain_id: ChainId,
    source_key: &str,
    agent_id: MemberId,
) -> sqlx::Result<()> {
    sqlx::query(
        "DELETE FROM agent_sources WHERE chain_id = $1 AND source_key = $2 AND agent_member_id = $3",
    )
    .bind(chain_id)
    .bind(source_key)
    .bind(agent_id)
    .execute(conn)
    .await?;
    Ok(())
}

/// Agent đang phụ trách nguồn (để kênh biết giao việc cho ai).
pub async fn holder(
    conn: &mut PgConnection,
    chain_id: ChainId,
    source_key: &str,
) -> sqlx::Result<Option<MemberId>> {
    sqlx::query_scalar(
        "SELECT agent_member_id FROM agent_sources WHERE chain_id = $1 AND source_key = $2",
    )
    .bind(chain_id)
    .bind(source_key)
    .fetch_optional(conn)
    .await
}
