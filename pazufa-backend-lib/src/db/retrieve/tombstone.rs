use crate::Result;
use chrono::DateTime;
use sqlx::{Executor, Postgres};
use uuid::Uuid;

/// Returns api ids for all deleted vorgange since the given timestamp
/// # Errors
/// Database Errors
pub async fn get_deleted_vorgang_since<'a, T>(
    tx: T,
    since: DateTime<chrono::Utc>,
) -> Result<Vec<Uuid>>
where
    T: Executor<'a, Database = Postgres>,
{
    let api_ids = sqlx::query_scalar!(
        "SELECT api_id FROM vg_tombstone where delete_time > $1::timestamptz",
        since
    )
    .fetch_all(tx)
    .await?;
    Ok(api_ids)
}
/// Returns api ids for all deleted sitzunge since the given timestamp
/// # Errors
/// Database Errors
pub async fn get_deleted_sitzung_since<'a, T>(
    tx: T,
    since: DateTime<chrono::Utc>,
) -> Result<Vec<Uuid>>
where
    T: Executor<'a, Database = Postgres>,
{
    let api_ids = sqlx::query_scalar!(
        "SELECT api_id FROM si_tombstone where delete_time > $1::timestamptz",
        since
    )
    .fetch_all(tx)
    .await?;
    Ok(api_ids)
}
/// Returns api ids for all deleted dokumente since the given timestamp
/// # Errors
/// Database Errors
pub async fn get_deleted_dokument_since<'a, T>(
    tx: T,
    since: DateTime<chrono::Utc>,
) -> Result<Vec<Uuid>>
where
    T: Executor<'a, Database = Postgres>,
{
    let api_ids = sqlx::query_scalar!(
        "SELECT api_id FROM dk_tombstone where delete_time > $1::timestamptz",
        since
    )
    .fetch_all(tx)
    .await?;
    Ok(api_ids)
}
