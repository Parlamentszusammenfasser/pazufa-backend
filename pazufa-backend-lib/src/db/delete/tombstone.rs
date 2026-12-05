use crate::Result;
use sqlx::PgExecutor;
use uuid::Uuid;

const TABLES_WARN_ROW_COUNT: usize = 1_000_000;

macro_rules! check_large_tables {
    ($count:expr, $table:expr) => {
        if $count >= TABLES_WARN_ROW_COUNT {
            tracing::warn!(
                "Tombstone table {0} is has {1} rows. It might be time to clean it up!
                Example command: DELETE FROM {0} WHERE delete_time < now() - INTERVAL '1 year'",
                $table,
                $count
            );
        }
    };
}

/// logs that the given vorgang api_id has been deleted
pub async fn log_vorgang_deletion_for_api_id<'e, E: PgExecutor<'e>>(
    api_id: Uuid,
    executor: E,
) -> Result<()> {
    let record = sqlx::query!(
        "WITH inserted AS (INSERT INTO vg_tombstone (api_id, delete_time) VALUES ($1, now())
         ON CONFLICT (api_id) DO NOTHING  RETURNING *)
        SELECT COUNT(*) as rows FROM vg_tombstone",
        api_id
    )
    .fetch_one(executor)
    .await?;
    check_large_tables!(
        usize::try_from(record.rows.ok_or(sqlx::Error::RowNotFound)?)?,
        "vg_tombstone"
    );
    Ok(())
}
/// logs that the vorgangs with these ids have been deleted
pub async fn log_bulk_delete_vorgang<'e, E: PgExecutor<'e>>(
    database_ids: &[i32],
    executor: E,
) -> Result<()> {
    let record = sqlx::query!(
        "WITH inserted AS (INSERT INTO vg_tombstone (api_id, delete_time)
                SELECT api_id, now() FROM vorgang where id = ANY($1::int4[])
                 ON CONFLICT (api_id) DO NOTHING RETURNING *)
                SELECT COUNT(*) as rows FROM vg_tombstone",
        &database_ids
    )
    .fetch_one(executor)
    .await?;
    check_large_tables!(
        usize::try_from(record.rows.ok_or(sqlx::Error::RowNotFound)?)?,
        "vg_tombstone"
    );
    Ok(())
}
/// logs that the given dokument `api_id` has been deleted
pub async fn log_dokument_deletion_for_api_id<'e, E: PgExecutor<'e>>(
    api_id: Uuid,
    executor: E,
) -> Result<()> {
    let record = sqlx::query!(
        "WITH inserted AS (INSERT INTO dk_tombstone (api_id, delete_time) VALUES ($1, now())
         ON CONFLICT (api_id) DO NOTHING RETURNING *)
        SELECT COUNT(*) as rows FROM dk_tombstone",
        api_id
    )
    .fetch_one(executor)
    .await?;
    check_large_tables!(
        usize::try_from(record.rows.ok_or(sqlx::Error::RowNotFound)?)?,
        "dk_tombstone"
    );
    Ok(())
}
/// logs that the dokuments with these ids have been deleted
pub async fn log_bulk_delete_dokument<'e, E: PgExecutor<'e>>(
    database_ids: &[i32],
    executor: E,
) -> Result<()> {
    let record = sqlx::query!(
        "WITH inserted AS (INSERT INTO dk_tombstone (api_id, delete_time)
                SELECT api_id, now() FROM dokument where id = ANY($1::int4[])
                 ON CONFLICT (api_id) DO NOTHING RETURNING *)
                SELECT COUNT(*) as rows FROM dk_tombstone",
        &database_ids
    )
    .fetch_one(executor)
    .await?;
    check_large_tables!(
        usize::try_from(record.rows.ok_or(sqlx::Error::RowNotFound)?)?,
        "dk_tombstone"
    );
    Ok(())
}
/// logs that the given sitzung `api_id` has been deleted
pub async fn log_sitzung_deletion_for_api_id<'e, E: PgExecutor<'e>>(
    api_id: Uuid,
    executor: E,
) -> Result<()> {
    let record = sqlx::query!(
        "WITH inserted AS (INSERT INTO si_tombstone (api_id, delete_time) VALUES ($1, now())
         ON CONFLICT (api_id) DO NOTHING RETURNING *)
        SELECT COUNT(*) as rows FROM si_tombstone",
        api_id
    )
    .fetch_one(executor)
    .await?;
    check_large_tables!(
        usize::try_from(record.rows.ok_or(sqlx::Error::RowNotFound)?)?,
        "si_tombstone"
    );
    Ok(())
}
/// logs that the sitzungs with these ids have been deleted
pub async fn log_bulk_delete_sitzung<'e, E: PgExecutor<'e>>(
    database_ids: &[i32],
    executor: E,
) -> Result<()> {
    let record = sqlx::query!(
        "WITH inserted AS (INSERT INTO si_tombstone (api_id, delete_time)
                SELECT api_id, now() FROM sitzung where id = ANY($1::int4[])
                 ON CONFLICT (api_id) DO NOTHING RETURNING *)
                SELECT COUNT(*) as rows FROM si_tombstone",
        &database_ids
    )
    .fetch_one(executor)
    .await?;
    check_large_tables!(
        usize::try_from(record.rows.ok_or(sqlx::Error::RowNotFound)?)?,
        "si_tombstone"
    );
    Ok(())
}
