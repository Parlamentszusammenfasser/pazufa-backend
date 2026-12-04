use crate::Result;
use sqlx::PgExecutor;
use uuid::Uuid;

/// logs that the given api_id has been deleted
pub async fn log_vorgang_deletion_for_api_id<'e, E: PgExecutor<'e>>(
    api_id: Uuid,
    executor: E,
) -> Result<()> {
    sqlx::query!(
        "INSERT INTO vg_tombstone (api_id, delete_time) VALUES ($1, now())",
        api_id
    )
    .execute(executor)
    .await?;
    Ok(())
}
/// logs that the vorgangs with these ids have been deleted
pub async fn log_bulk_delete_vorgang<'e, E: PgExecutor<'e>>(
    database_ids: &[i32],
    executor: E,
) -> Result<()> {
    sqlx::query!(
        "INSERT INTO vg_tombstone (api_id, delete_time)
                SELECT api_id, now() FROM vorgang where id = ANY($1::int4[])",
        &database_ids
    )
    .execute(executor)
    .await?;
    Ok(())
}
