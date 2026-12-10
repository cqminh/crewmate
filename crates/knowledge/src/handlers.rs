//! API thư mục + tài liệu tri thức. Xem: menu `knowledge` mức xem; thêm / sửa / xoá: mức sửa.

use axum::{
    Json,
    extract::{Path, Query, State, rejection::PathRejection, rejection::QueryRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_kernel::{ApiError, ApiResult, error::ErrorBody, http::ClientInfo, ids::ChainId};
use crewmate_org::{ChainCtx, Level, validate};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};

use crate::{APP_ID, DocId, FolderId, Knowledge, MENU, chunk};

/// Số thư mục tối đa 1 chuỗi.
const MAX_FOLDERS: i64 = 100;
/// Số tài liệu tối đa 1 chuỗi.
const MAX_DOCS: i64 = 1000;
/// Độ dài tối đa 1 tài liệu (ký tự).
pub const MAX_CONTENT: usize = 50_000;

pub(crate) fn can_read(ctx: &ChainCtx) -> ApiResult<()> {
    ctx.require_app(APP_ID)?;
    ctx.require(MENU, Level::View, None)
}

fn can_write(ctx: &ChainCtx) -> ApiResult<()> {
    ctx.require_app(APP_ID)?;
    ctx.require(MENU, Level::Edit, None)
}

/// Loại tài liệu: để lọc và để agent biết đây là gì.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum DocKind {
    /// Hỏi đáp.
    Faq,
    /// Chính sách (giao hàng, đổi trả, bảo hành…).
    Policy,
    /// Thông tin chung (giới thiệu, giờ mở cửa…).
    Info,
}

impl DocKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Faq => "faq",
            Self::Policy => "policy",
            Self::Info => "info",
        }
    }

    pub(crate) fn from_db(s: &str) -> Self {
        match s {
            "faq" => Self::Faq,
            "policy" => Self::Policy,
            _ => Self::Info,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct FolderView {
    pub id: FolderId,
    pub name: String,
    pub doc_count: i64,
    pub created_at: DateTime<Utc>,
}

#[derive(Deserialize, ToSchema)]
pub struct FolderInput {
    pub name: String,
}

/// Tài liệu trong danh sách (không kèm nội dung).
#[derive(Serialize, ToSchema)]
pub struct DocSummary {
    pub id: DocId,
    pub folder_id: FolderId,
    pub title: String,
    pub kind: DocKind,
    /// Số ký tự nội dung.
    pub chars: i32,
    pub updated_at: DateTime<Utc>,
    pub updated_by_name: String,
}

#[derive(Serialize, ToSchema)]
pub struct DocView {
    pub id: DocId,
    pub folder_id: FolderId,
    pub title: String,
    pub kind: DocKind,
    pub content: String,
    /// Số đoạn đã cắt để tìm kiếm.
    pub chunk_count: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub updated_by_name: String,
}

#[derive(Deserialize, ToSchema)]
pub struct DocInput {
    pub folder_id: FolderId,
    pub title: String,
    pub kind: DocKind,
    /// Chữ thuần / markdown, tối đa 50.000 ký tự. Dòng bắt đầu bằng `#` là tiêu đề mục.
    pub content: String,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct DocsQuery {
    /// Chỉ tài liệu trong thư mục này.
    pub folder_id: Option<FolderId>,
}

#[derive(Deserialize)]
pub struct FolderPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    folder_id: FolderId,
}

#[derive(Deserialize)]
pub struct DocPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    doc_id: DocId,
}

fn folder_id(path: Result<Path<FolderPath>, PathRejection>) -> ApiResult<FolderId> {
    path.map(|Path(p)| p.folder_id)
        .map_err(|_| ApiError::not_found())
}

fn doc_id(path: Result<Path<DocPath>, PathRejection>) -> ApiResult<DocId> {
    path.map(|Path(p)| p.doc_id)
        .map_err(|_| ApiError::not_found())
}

fn folder_name_taken(e: sqlx::Error) -> ApiError {
    match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::conflict("folder_name_taken", "Đã có thư mục tên này.")
        }
        _ => e.into(),
    }
}

/// Nội dung nhiều dòng: chuẩn hoá xuống dòng, bỏ khoảng trắng 2 đầu, giới hạn độ dài,
/// không ký tự điều khiển (trừ xuống dòng / tab).
fn content(value: &str) -> ApiResult<String> {
    let v = value.replace("\r\n", "\n").replace('\r', "\n");
    let v = v.trim();
    let invalid = |m: String| ApiError::bad_request("invalid_input", m);
    if v.is_empty() {
        return Err(invalid("Nội dung không được để trống.".into()));
    }
    if v.chars().count() > MAX_CONTENT {
        return Err(invalid(format!("Nội dung tối đa {MAX_CONTENT} ký tự.")));
    }
    if v.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(invalid("Nội dung có ký tự không hợp lệ.".into()));
    }
    Ok(v.to_owned())
}

struct ValidDoc {
    folder_id: FolderId,
    title: String,
    kind: DocKind,
    content: String,
}

impl DocInput {
    fn validate(self) -> ApiResult<ValidDoc> {
        Ok(ValidDoc {
            folder_id: self.folder_id,
            title: validate::text(&self.title, "Tiêu đề", 200, true)?,
            kind: self.kind,
            content: content(&self.content)?,
        })
    }
}

async fn lock_chain(conn: &mut PgConnection, chain_id: ChainId) -> sqlx::Result<()> {
    sqlx::query("SELECT 1 FROM chains WHERE id = $1 FOR UPDATE")
        .bind(chain_id)
        .execute(conn)
        .await
        .map(|_| ())
}

/// Thư mục phải thuộc chuỗi này (không thì 400, không lộ thư mục chuỗi khác có tồn tại).
async fn ensure_folder(
    conn: &mut PgConnection,
    chain_id: ChainId,
    folder: FolderId,
) -> ApiResult<()> {
    let found: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM knowledge_folders WHERE chain_id = $1 AND id = $2)",
    )
    .bind(chain_id)
    .bind(folder)
    .fetch_one(conn)
    .await?;
    if found {
        Ok(())
    } else {
        Err(ApiError::bad_request(
            "invalid_folder",
            "Thư mục không hợp lệ.",
        ))
    }
}

/// Cắt lại đoạn của tài liệu (gọi trong transaction lưu tài liệu).
async fn write_chunks(
    conn: &mut PgConnection,
    chain_id: ChainId,
    doc: DocId,
    title: &str,
    content: &str,
) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM knowledge_chunks WHERE chain_id = $1 AND doc_id = $2")
        .bind(chain_id)
        .bind(doc)
        .execute(&mut *conn)
        .await?;
    let chunks = chunk::split(title, content);
    let nos: Vec<i32> = (0..chunks.len() as i32).collect();
    let (headings, contents): (Vec<String>, Vec<String>) =
        chunks.into_iter().map(|c| (c.heading, c.content)).unzip();
    sqlx::query(
        "INSERT INTO knowledge_chunks (chain_id, doc_id, no, heading, content)
         SELECT $1, $2, * FROM unnest($3::int[], $4::text[], $5::text[])",
    )
    .bind(chain_id)
    .bind(doc)
    .bind(&nos)
    .bind(&headings)
    .bind(&contents)
    .execute(conn)
    .await?;
    Ok(())
}

// ---------- Thư mục ----------

#[derive(sqlx::FromRow)]
struct FolderRow {
    id: FolderId,
    name: String,
    doc_count: i64,
    created_at: DateTime<Utc>,
}

impl From<FolderRow> for FolderView {
    fn from(r: FolderRow) -> Self {
        Self {
            id: r.id,
            name: r.name,
            doc_count: r.doc_count,
            created_at: r.created_at,
        }
    }
}

/// Thư mục tri thức của chuỗi, theo tên.
#[utoipa::path(get, path = "/api/chains/{chain_id}/knowledge/folders", tag = "knowledge",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = Vec<FolderView>), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list_folders(
    State(k): State<Knowledge>,
    ctx: ChainCtx,
) -> ApiResult<Json<Vec<FolderView>>> {
    can_read(&ctx)?;
    let rows: Vec<FolderRow> = sqlx::query_as(
        "SELECT f.id, f.name, f.created_at,
            (SELECT count(*) FROM knowledge_docs d WHERE d.chain_id = f.chain_id AND d.folder_id = f.id) AS doc_count
         FROM knowledge_folders f WHERE f.chain_id = $1 ORDER BY lower(f.name)",
    )
    .bind(ctx.chain_id)
    .fetch_all(k.db())
    .await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

/// Thêm thư mục. Tên không trùng trong chuỗi (không phân biệt hoa thường).
#[utoipa::path(post, path = "/api/chains/{chain_id}/knowledge/folders", tag = "knowledge",
    params(("chain_id" = ChainId, Path)), request_body = FolderInput,
    responses((status = 201, body = FolderView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn create_folder(
    State(k): State<Knowledge>,
    client: ClientInfo,
    ctx: ChainCtx,
    Json(input): Json<FolderInput>,
) -> ApiResult<(StatusCode, Json<FolderView>)> {
    can_write(&ctx)?;
    let name = validate::text(&input.name, "Tên thư mục", 100, true)?;
    let mut tx = k.db().begin().await?;
    lock_chain(&mut tx, ctx.chain_id).await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM knowledge_folders WHERE chain_id = $1")
            .bind(ctx.chain_id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= MAX_FOLDERS {
        return Err(ApiError::conflict(
            "too_many_folders",
            format!("Mỗi doanh nghiệp tối đa {MAX_FOLDERS} thư mục."),
        ));
    }
    let id = FolderId::new();
    let created_at: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO knowledge_folders (id, chain_id, name) VALUES ($1, $2, $3) RETURNING created_at",
    )
    .bind(id)
    .bind(ctx.chain_id)
    .bind(&name)
    .fetch_one(&mut *tx)
    .await
    .map_err(folder_name_taken)?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "knowledge.folder.create")
            .chain(ctx.chain_id)
            .target("knowledge_folder", id.0)
            .changes(json!({ "name": name }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(FolderView {
            id,
            name,
            doc_count: 0,
            created_at,
        }),
    ))
}

/// Đổi tên thư mục.
#[utoipa::path(patch, path = "/api/chains/{chain_id}/knowledge/folders/{folder_id}", tag = "knowledge",
    params(("chain_id" = ChainId, Path), ("folder_id" = FolderId, Path)), request_body = FolderInput,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn rename_folder(
    State(k): State<Knowledge>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<FolderPath>, PathRejection>,
    Json(input): Json<FolderInput>,
) -> ApiResult<StatusCode> {
    let id = folder_id(path)?;
    can_write(&ctx)?;
    let name = validate::text(&input.name, "Tên thư mục", 100, true)?;
    let mut tx = k.db().begin().await?;
    let before: String = sqlx::query_scalar(
        "SELECT name FROM knowledge_folders WHERE chain_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    sqlx::query("UPDATE knowledge_folders SET name = $3 WHERE chain_id = $1 AND id = $2")
        .bind(ctx.chain_id)
        .bind(id)
        .bind(&name)
        .execute(&mut *tx)
        .await
        .map_err(folder_name_taken)?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "knowledge.folder.rename")
            .chain(ctx.chain_id)
            .target("knowledge_folder", id.0)
            .changes(json!({ "before": before, "after": name }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Xoá thư mục rỗng. Còn tài liệu → 409 `folder_not_empty` (chuyển / xoá tài liệu trước).
#[utoipa::path(delete, path = "/api/chains/{chain_id}/knowledge/folders/{folder_id}", tag = "knowledge",
    params(("chain_id" = ChainId, Path), ("folder_id" = FolderId, Path)),
    responses((status = 204), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn delete_folder(
    State(k): State<Knowledge>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<FolderPath>, PathRejection>,
) -> ApiResult<StatusCode> {
    let id = folder_id(path)?;
    can_write(&ctx)?;
    let mut tx = k.db().begin().await?;
    let name: String = sqlx::query_scalar(
        "SELECT name FROM knowledge_folders WHERE chain_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    let docs: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM knowledge_docs WHERE chain_id = $1 AND folder_id = $2",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if docs > 0 {
        return Err(ApiError::conflict(
            "folder_not_empty",
            format!("Thư mục còn {docs} tài liệu. Chuyển hoặc xoá tài liệu trước khi xoá thư mục."),
        ));
    }
    sqlx::query("DELETE FROM knowledge_folders WHERE chain_id = $1 AND id = $2")
        .bind(ctx.chain_id)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "knowledge.folder.delete")
            .chain(ctx.chain_id)
            .target("knowledge_folder", id.0)
            .changes(json!({ "name": name }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- Tài liệu ----------

#[derive(sqlx::FromRow)]
struct DocSummaryRow {
    id: DocId,
    folder_id: FolderId,
    title: String,
    kind: String,
    chars: i32,
    updated_at: DateTime<Utc>,
    updated_by_name: String,
}

/// Tài liệu của chuỗi (không kèm nội dung), mới sửa trước.
#[utoipa::path(get, path = "/api/chains/{chain_id}/knowledge/docs", tag = "knowledge",
    params(("chain_id" = ChainId, Path), DocsQuery),
    responses((status = 200, body = Vec<DocSummary>), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list_docs(
    State(k): State<Knowledge>,
    ctx: ChainCtx,
    query: Result<Query<DocsQuery>, QueryRejection>,
) -> ApiResult<Json<Vec<DocSummary>>> {
    can_read(&ctx)?;
    let Query(q) =
        query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số không hợp lệ."))?;
    let rows: Vec<DocSummaryRow> = sqlx::query_as(
        "SELECT d.id, d.folder_id, d.title, d.kind, length(d.content) AS chars, d.updated_at,
            m.display_name AS updated_by_name
         FROM knowledge_docs d JOIN members m ON m.chain_id = d.chain_id AND m.id = d.updated_by
         WHERE d.chain_id = $1 AND ($2::uuid IS NULL OR d.folder_id = $2)
         ORDER BY d.updated_at DESC",
    )
    .bind(ctx.chain_id)
    .bind(q.folder_id)
    .fetch_all(k.db())
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| DocSummary {
                id: r.id,
                folder_id: r.folder_id,
                title: r.title,
                kind: DocKind::from_db(&r.kind),
                chars: r.chars,
                updated_at: r.updated_at,
                updated_by_name: r.updated_by_name,
            })
            .collect(),
    ))
}

#[derive(sqlx::FromRow)]
struct DocRow {
    id: DocId,
    folder_id: FolderId,
    title: String,
    kind: String,
    content: String,
    chunk_count: i64,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
    updated_by_name: String,
}

async fn load_doc(conn: &mut PgConnection, chain_id: ChainId, id: DocId) -> ApiResult<DocView> {
    let r: DocRow = sqlx::query_as(
        "SELECT d.id, d.folder_id, d.title, d.kind, d.content, d.created_at, d.updated_at,
            m.display_name AS updated_by_name,
            (SELECT count(*) FROM knowledge_chunks c WHERE c.chain_id = d.chain_id AND c.doc_id = d.id) AS chunk_count
         FROM knowledge_docs d JOIN members m ON m.chain_id = d.chain_id AND m.id = d.updated_by
         WHERE d.chain_id = $1 AND d.id = $2",
    )
    .bind(chain_id)
    .bind(id)
    .fetch_optional(conn)
    .await?
    .ok_or_else(ApiError::not_found)?;
    Ok(DocView {
        id: r.id,
        folder_id: r.folder_id,
        title: r.title,
        kind: DocKind::from_db(&r.kind),
        content: r.content,
        chunk_count: r.chunk_count,
        created_at: r.created_at,
        updated_at: r.updated_at,
        updated_by_name: r.updated_by_name,
    })
}

/// 1 tài liệu kèm nội dung.
#[utoipa::path(get, path = "/api/chains/{chain_id}/knowledge/docs/{doc_id}", tag = "knowledge",
    params(("chain_id" = ChainId, Path), ("doc_id" = DocId, Path)),
    responses((status = 200, body = DocView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn get_doc(
    State(k): State<Knowledge>,
    ctx: ChainCtx,
    path: Result<Path<DocPath>, PathRejection>,
) -> ApiResult<Json<DocView>> {
    let id = doc_id(path)?;
    can_read(&ctx)?;
    let mut conn = k.db().acquire().await?;
    Ok(Json(load_doc(&mut conn, ctx.chain_id, id).await?))
}

/// Thêm tài liệu: lưu + cắt đoạn để tìm kiếm.
#[utoipa::path(post, path = "/api/chains/{chain_id}/knowledge/docs", tag = "knowledge",
    params(("chain_id" = ChainId, Path)), request_body = DocInput,
    responses((status = 201, body = DocView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn create_doc(
    State(k): State<Knowledge>,
    client: ClientInfo,
    ctx: ChainCtx,
    Json(input): Json<DocInput>,
) -> ApiResult<(StatusCode, Json<DocView>)> {
    can_write(&ctx)?;
    let doc = input.validate()?;
    let mut tx = k.db().begin().await?;
    lock_chain(&mut tx, ctx.chain_id).await?;
    ensure_folder(&mut tx, ctx.chain_id, doc.folder_id).await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM knowledge_docs WHERE chain_id = $1")
        .bind(ctx.chain_id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_DOCS {
        return Err(ApiError::conflict(
            "too_many_docs",
            format!("Mỗi doanh nghiệp tối đa {MAX_DOCS} tài liệu."),
        ));
    }
    let id = DocId::new();
    sqlx::query(
        "INSERT INTO knowledge_docs (id, chain_id, folder_id, title, kind, content, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(ctx.chain_id)
    .bind(doc.folder_id)
    .bind(&doc.title)
    .bind(doc.kind.as_str())
    .bind(&doc.content)
    .bind(ctx.member_id)
    .execute(&mut *tx)
    .await?;
    write_chunks(&mut tx, ctx.chain_id, id, &doc.title, &doc.content).await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "knowledge.doc.create")
            .chain(ctx.chain_id)
            .target("knowledge_doc", id.0)
            .changes(json!({
                "title": doc.title,
                "kind": doc.kind,
                "folder_id": doc.folder_id,
                "chars": doc.content.chars().count(),
            }))
            .ip(client.ip_string()),
    )
    .await?;
    let view = load_doc(&mut tx, ctx.chain_id, id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(view)))
}

#[derive(sqlx::FromRow)]
struct DocBefore {
    folder_id: FolderId,
    title: String,
    kind: String,
    content: String,
}

/// Sửa tài liệu (gửi đủ các trường): lưu + cắt lại đoạn. Đổi `folder_id` = chuyển thư mục.
#[utoipa::path(patch, path = "/api/chains/{chain_id}/knowledge/docs/{doc_id}", tag = "knowledge",
    params(("chain_id" = ChainId, Path), ("doc_id" = DocId, Path)), request_body = DocInput,
    responses((status = 200, body = DocView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn update_doc(
    State(k): State<Knowledge>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<DocPath>, PathRejection>,
    Json(input): Json<DocInput>,
) -> ApiResult<Json<DocView>> {
    let id = doc_id(path)?;
    can_write(&ctx)?;
    let doc = input.validate()?;
    let mut tx = k.db().begin().await?;
    let before: DocBefore = sqlx::query_as(
        "SELECT folder_id, title, kind, content FROM knowledge_docs
         WHERE chain_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    ensure_folder(&mut tx, ctx.chain_id, doc.folder_id).await?;
    sqlx::query(
        "UPDATE knowledge_docs SET folder_id = $3, title = $4, kind = $5, content = $6,
            updated_by = $7, updated_at = now()
         WHERE chain_id = $1 AND id = $2",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .bind(doc.folder_id)
    .bind(&doc.title)
    .bind(doc.kind.as_str())
    .bind(&doc.content)
    .bind(ctx.member_id)
    .execute(&mut *tx)
    .await?;
    write_chunks(&mut tx, ctx.chain_id, id, &doc.title, &doc.content).await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "knowledge.doc.update")
            .chain(ctx.chain_id)
            .target("knowledge_doc", id.0)
            .changes(json!({
                "before": { "title": before.title, "kind": before.kind, "folder_id": before.folder_id, "chars": before.content.chars().count() },
                "after": { "title": doc.title, "kind": doc.kind, "folder_id": doc.folder_id, "chars": doc.content.chars().count() },
                "content_changed": before.content != doc.content,
            }))
            .ip(client.ip_string()),
    )
    .await?;
    let view = load_doc(&mut tx, ctx.chain_id, id).await?;
    tx.commit().await?;
    Ok(Json(view))
}

/// Xoá tài liệu (cả các đoạn): agent không tìm thấy nó nữa ngay lập tức.
#[utoipa::path(delete, path = "/api/chains/{chain_id}/knowledge/docs/{doc_id}", tag = "knowledge",
    params(("chain_id" = ChainId, Path), ("doc_id" = DocId, Path)),
    responses((status = 204), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn delete_doc(
    State(k): State<Knowledge>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<DocPath>, PathRejection>,
) -> ApiResult<StatusCode> {
    let id = doc_id(path)?;
    can_write(&ctx)?;
    let mut tx = k.db().begin().await?;
    let title: String = sqlx::query_scalar(
        "DELETE FROM knowledge_docs WHERE chain_id = $1 AND id = $2 RETURNING title",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "knowledge.doc.delete")
            .chain(ctx.chain_id)
            .target("knowledge_doc", id.0)
            .changes(json!({ "title": title }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
