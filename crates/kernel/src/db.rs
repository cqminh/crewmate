use std::time::Duration;

use anyhow::Context;
use sqlx::{
    PgPool,
    migrate::Migrator,
    postgres::{PgConnectOptions, PgPoolOptions},
};

/// Migration của kernel: phần mở rộng Postgres mà các crate khác dùng.
pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

pub async fn connect(database_url: &str) -> anyhow::Result<PgPool> {
    let options: PgConnectOptions = database_url.parse().context("DATABASE_URL không hợp lệ")?;
    PgPoolOptions::new()
        .max_connections(20)
        .acquire_timeout(Duration::from_secs(5))
        .connect_with(options)
        .await
        .context("không kết nối được Postgres")
}

/// Chạy migration của các crate theo thứ tự truyền vào.
///
/// Mỗi crate có thư mục `migrations/` riêng, tên file đánh số theo thời gian nên không trùng nhau;
/// tất cả dùng chung bảng `_sqlx_migrations`, nên mỗi migrator phải bỏ qua bản của crate khác.
pub async fn migrate(pool: &PgPool, migrators: &[&Migrator]) -> anyhow::Result<()> {
    for migrator in migrators {
        let mut m = Migrator::with_migrations(migrator.iter().cloned().collect());
        m.set_ignore_missing(true);
        m.run(pool).await.context("chạy migration")?;
    }
    Ok(())
}
