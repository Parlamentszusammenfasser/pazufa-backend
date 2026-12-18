use crate::{Configuration, Result};
use sqlx::PgExecutor;

macro_rules! check_large_tables {
    ($count:expr, $cutoff:expr, $table:expr) => {
        if $count >= $cutoff {
            tracing::warn!("Tombstone tables reached limits");
            tracing::warn!(
                "Tombstone table {0} is has {1} rows. It might be time to clean it up!
                Example command: DELETE FROM {0} WHERE delete_time < now() - INTERVAL '1 year'",
                $table,
                $count
            );
        }
    };
}

/// logs that the vorgangs with these ids have been deleted
/// # Errors
/// Can return Err(_) if
/// - the returned row count (i64) holds a larger value than usize can fit
/// - a database error occurs
pub async fn log_bulk_delete_vorgang<'e, E: PgExecutor<'e>>(
    database_ids: &[i32],
    executor: E,
    config: &Configuration,
) -> Result<()> {
    let rows = sqlx::query_scalar!(
        r#"WITH inserted AS (INSERT INTO vg_tombstone (api_id, delete_time)
                SELECT api_id, now() FROM vorgang where id = ANY($1::int4[])
                 ON CONFLICT (api_id) DO NOTHING RETURNING *)
        SELECT (SELECT COUNT(*) FROM vg_tombstone) + (SELECT COUNT(*) FROM inserted)
        as "rows!""#,
        &database_ids
    )
    .fetch_one(executor)
    .await?;
    check_large_tables!(
        usize::try_from(rows)?,
        config.tombstone_warn_limit,
        "vg_tombstone"
    );
    Ok(())
}
/// logs that the dokuments with these ids have been deleted
/// # Errors
/// Can return Err(_) if
/// - the returned row count (i64) holds a larger value than usize can fit
/// - a database error occurs
pub async fn log_bulk_delete_dokument<'e, E: PgExecutor<'e>>(
    database_ids: &[i32],
    executor: E,
    config: &Configuration,
) -> Result<()> {
    let rows = sqlx::query_scalar!(
        r#"WITH inserted AS (INSERT INTO dk_tombstone (api_id, delete_time)
                SELECT api_id, now() FROM dokument where id = ANY($1::int4[])
                 ON CONFLICT (api_id) DO NOTHING RETURNING *)
        SELECT (SELECT COUNT(*) FROM dk_tombstone) + (SELECT COUNT(*) FROM inserted)
        as "rows!""#,
        &database_ids
    )
    .fetch_one(executor)
    .await?;
    check_large_tables!(
        usize::try_from(rows)?,
        config.tombstone_warn_limit,
        "dk_tombstone"
    );
    Ok(())
}
/// logs that the sitzungs with these ids have been deleted
/// # Errors
/// Can return Err(_) if
/// - the returned row count (i64) holds a larger value than usize can fit
/// - a database error occurs
pub async fn log_bulk_delete_sitzung<'e, E: PgExecutor<'e>>(
    database_ids: &[i32],
    executor: E,
    config: &Configuration,
) -> Result<()> {
    let rows = sqlx::query_scalar!(
        r#"WITH inserted AS (INSERT INTO si_tombstone (api_id, delete_time)
                SELECT api_id, now() FROM sitzung where id = ANY($1::int4[])
                 ON CONFLICT (api_id) DO NOTHING RETURNING *)
        SELECT (SELECT COUNT(*) FROM si_tombstone) + (SELECT COUNT(*) FROM inserted)
        as "rows!""#,
        &database_ids
    )
    .fetch_one(executor)
    .await?;
    check_large_tables!(
        usize::try_from(rows)?,
        config.tombstone_warn_limit,
        "si_tombstone"
    );
    Ok(())
}
