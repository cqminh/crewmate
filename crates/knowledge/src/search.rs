//! Tìm trong tri thức: full-text (khớp bất kỳ từ nào, nhiều từ khớp xếp trên) + trigram (gõ sai / thiếu dấu).
//! Cả câu hỏi và nội dung đều được bỏ dấu + chữ thường (`kn_normalize`) trước khi so.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
};
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    ids::ChainId,
    ratelimit::{self, Limit},
};
use crewmate_org::ChainCtx;
use serde::{Deserialize, Serialize};
use sqlx::PgExecutor;
use utoipa::{IntoParams, ToSchema};

use crate::{DocId, FolderId, Knowledge, handlers::DocKind};

/// Tìm thử: tối đa 60 lần / phút / thành viên.
const SEARCH_PER_MEMBER: Limit = Limit::new(60, 60);
const MAX_LIMIT: i64 = 20;

/// 1 đoạn tìm được.
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchHit {
    pub doc_id: DocId,
    pub doc_title: String,
    pub kind: DocKind,
    pub folder_id: FolderId,
    /// Thứ tự đoạn trong tài liệu (từ 0).
    pub chunk_no: i32,
    /// "Tài liệu › Mục".
    pub heading: String,
    pub content: String,
    /// Càng cao càng khớp (chỉ để so giữa các kết quả cùng 1 lần tìm).
    pub score: f32,
}

#[derive(sqlx::FromRow)]
struct HitRow {
    doc_id: DocId,
    doc_title: String,
    kind: String,
    folder_id: FolderId,
    chunk_no: i32,
    heading: String,
    content: String,
    score: f32,
}

/// Tìm các đoạn khớp `query` trong chuỗi, chỉ trong `folders` nếu có (agent: thư mục được gán).
pub async fn search<'e>(
    db: impl PgExecutor<'e>,
    chain_id: ChainId,
    query: &str,
    folders: Option<&[FolderId]>,
    limit: i64,
) -> sqlx::Result<Vec<SearchHit>> {
    let rows: Vec<HitRow> = sqlx::query_as(
        "WITH q AS (SELECT kn_normalize($2) AS t),
              tq AS (SELECT q.t, replace(plainto_tsquery('simple', q.t)::text, ' & ', ' | ')::tsquery AS ts FROM q)
         SELECT c.doc_id, d.title AS doc_title, d.kind, d.folder_id, c.no AS chunk_no, c.heading, c.content,
             (ts_rank(c.tsv, tq.ts) + word_similarity(tq.t, c.search_text))::real AS score
         FROM knowledge_chunks c
         JOIN knowledge_docs d ON d.chain_id = c.chain_id AND d.id = c.doc_id
         CROSS JOIN tq
         WHERE c.chain_id = $1
           AND ($3::uuid[] IS NULL OR d.folder_id = ANY($3))
           AND (c.tsv @@ tq.ts OR tq.t <% c.search_text)
         ORDER BY score DESC, c.doc_id, c.no
         LIMIT $4",
    )
    .bind(chain_id)
    .bind(query)
    .bind(folders)
    .bind(limit.clamp(1, MAX_LIMIT))
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|r| SearchHit {
            doc_id: r.doc_id,
            doc_title: r.doc_title,
            kind: DocKind::from_db(&r.kind),
            folder_id: r.folder_id,
            chunk_no: r.chunk_no,
            heading: r.heading,
            content: r.content,
            score: r.score,
        })
        .collect())
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SearchQuery {
    /// Câu tìm (2–200 ký tự). Không cần dấu.
    pub q: String,
    /// Chỉ tìm trong thư mục này.
    pub folder_id: Option<FolderId>,
    /// Số đoạn tối đa (mặc định 5, tối đa 20).
    pub limit: Option<i64>,
}

/// Tìm thử trong tri thức (như agent sẽ tìm).
#[utoipa::path(get, path = "/api/chains/{chain_id}/knowledge/search", tag = "knowledge",
    params(("chain_id" = ChainId, Path), SearchQuery),
    responses((status = 200, body = Vec<SearchHit>), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn search_handler(
    State(k): State<Knowledge>,
    ctx: ChainCtx,
    query: Result<Query<SearchQuery>, QueryRejection>,
) -> ApiResult<Json<Vec<SearchHit>>> {
    crate::handlers::can_read(&ctx)?;
    let Query(q) =
        query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số không hợp lệ."))?;
    let text = q.q.trim();
    let len = text.chars().count();
    if !(2..=200).contains(&len) || text.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "invalid_query",
            "Nhập 2–200 ký tự để tìm.",
        ));
    }
    ratelimit::hit(
        k.db(),
        &format!("knowledge-search:member:{}", ctx.member_id),
        SEARCH_PER_MEMBER,
    )
    .await?;
    let folders = q.folder_id.map(|f| vec![f]);
    Ok(Json(
        search(
            k.db(),
            ctx.chain_id,
            text,
            folders.as_deref(),
            q.limit.unwrap_or(5),
        )
        .await?,
    ))
}
