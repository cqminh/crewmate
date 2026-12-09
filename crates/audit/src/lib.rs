//! Nhật ký thao tác (`audit_log`). Đặc tả: `docs/09-core.md` mục 12.

use crewmate_kernel::ids::{ChainId, UserId};
use serde_json::Value;
use sqlx::{PgExecutor, migrate::Migrator};
use uuid::Uuid;

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Ai làm.
#[derive(Debug, Clone, Copy)]
pub enum Actor {
    /// Chưa đăng nhập (vd đăng nhập sai với email không tồn tại).
    Anonymous,
    User(UserId),
    Member(Uuid),
    Admin(UserId),
    System,
}

impl Actor {
    fn parts(self) -> (&'static str, Option<Uuid>) {
        match self {
            Self::Anonymous => ("anonymous", None),
            Self::User(id) => ("user", Some(id.0)),
            Self::Member(id) => ("member", Some(id)),
            Self::Admin(id) => ("admin", Some(id.0)),
            Self::System => ("system", None),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Event {
    pub chain_id: Option<ChainId>,
    pub actor: Actor,
    /// Dạng `nhóm.việc`, vd `auth.login`, `chain.create`.
    pub action: &'static str,
    pub target: Option<(&'static str, Uuid)>,
    /// Thông tin thêm / trước-sau. Không chứa bí mật.
    pub changes: Value,
    pub ip: Option<String>,
}

impl Event {
    pub fn new(actor: Actor, action: &'static str) -> Self {
        Self {
            chain_id: None,
            actor,
            action,
            target: None,
            changes: Value::Object(Default::default()),
            ip: None,
        }
    }

    pub fn chain(mut self, chain_id: ChainId) -> Self {
        self.chain_id = Some(chain_id);
        self
    }

    pub fn target(mut self, kind: &'static str, id: Uuid) -> Self {
        self.target = Some((kind, id));
        self
    }

    pub fn changes(mut self, changes: Value) -> Self {
        self.changes = changes;
        self
    }

    pub fn ip(mut self, ip: impl Into<String>) -> Self {
        self.ip = Some(ip.into());
        self
    }
}

pub async fn record<'e>(db: impl PgExecutor<'e>, event: Event) -> sqlx::Result<()> {
    let (actor_kind, actor_id) = event.actor.parts();
    let (target_type, target_id) = event.target.unzip();
    sqlx::query(
        "INSERT INTO audit_log (id, chain_id, actor_kind, actor_id, action, target_type, target_id, changes, ip)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(Uuid::now_v7())
    .bind(event.chain_id)
    .bind(actor_kind)
    .bind(actor_id)
    .bind(event.action)
    .bind(target_type)
    .bind(target_id)
    .bind(event.changes)
    .bind(event.ip)
    .execute(db)
    .await?;
    Ok(())
}
