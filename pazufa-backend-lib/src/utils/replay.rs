use crate::{PazufaError, ReplayChoice, Result};
use sqlx::PgPool;
use std::sync::{Arc, RwLock};
use tokio::io::AsyncWriteExt;
use tracing::instrument;

const REPLAY_RECORD_NAME: &str = "deser_failures.jsonl";

#[derive(Clone)]
struct Numbers {
    part_id: i32,
    num_partitions: i32,
    count: i64,
    success: Arc<RwLock<i64>>,
    errors: Arc<RwLock<i64>>,
    fatals: Arc<RwLock<i64>>,
}

fn locked_ctr(ctr: &Arc<RwLock<i64>>) -> i64 {
    ctr.read().map_or(-1i64, |x| *x)
}

// follows the inclusivity convention of 0..max
#[allow(
    clippy::arithmetic_side_effects,
    reason = "only fails if vorgänge cannot be counted by i64 anyways"
)]
#[instrument(skip_all, fields(part=%nums.part_id, count=%nums.count))]
async fn check_partition(
    mode: ReplayChoice,
    nums: Numbers,
    tx: tokio::sync::mpsc::Sender<pazufa_models::Vorgang>,
    pool: &PgPool,
) -> Result<()> {
    let ids: Vec<i32> = sqlx::query_scalar!(
        "SELECT id FROM vorgang
        ORDER BY id
        LIMIT  $1::int8 / $2 + 1
        OFFSET $1::int8 / $2 * $3",
        nums.count,
        i64::from(nums.num_partitions),
        i64::from(nums.part_id),
    )
    .fetch_all(pool)
    .await?;
    tracing::info!(
        sz = %(nums.count / i64::from(nums.num_partitions) + 1i64),
        "Partition Size"
    );
    for id in ids {
        let mut ta = pool.begin().await?;
        let vg = crate::db::retrieve::vorgang::vorgang_by_id(id, true, &mut ta).await?;
        let result: std::result::Result<std::result::Result<pazufa_models::Vorgang, _>, _> =
            serde_json::to_string(&vg).map(|s| serde_json::from_str(&s));

        match result {
            Ok(Ok(_)) => {
                *nums.success.write().map_err(|e| {
                    PazufaError::other(format!("Write Locking success counter failed: {e}"))
                })? += 1;
                tracing::debug!(api_id = %vg.api_id, s=%locked_ctr(&nums.success), e=%locked_ctr(&nums.errors), f=%locked_ctr(&nums.fatals), "Success");
            }
            Ok(Err(e)) => {
                let api_id = vg.api_id;
                tx.send(vg).await.map_err(|e| PazufaError::Other {
                    message: format!("Tokio Sender is out of memory: {e}"),
                })?;

                if matches!(mode, ReplayChoice::Hard) {
                    sqlx::query!("DELETE FROM VORGANG WHERE api_id = $1", api_id)
                        .execute(&mut *ta)
                        .await?;
                }
                *nums.errors.write().map_err(|e| {
                    PazufaError::other(format!("Write Locking success counter failed: {e}"))
                })? += 1;
                tracing::warn!(
                    api_id = %api_id, s=%locked_ctr(&nums.success), e=%locked_ctr(&nums.errors), f=%locked_ctr(&nums.fatals),
                    "Vorgang Failed to re-deserialize, will be written out: {e}"
                );
            }
            Err(e) => {
                *nums.fatals.write().map_err(|e| {
                    PazufaError::other(format!("Write Locking success counter failed: {e}"))
                })? += 1;
                tracing::error!(api_id = %vg.api_id, s=%locked_ctr(&nums.success), e=%locked_ctr(&nums.errors), f=%locked_ctr(&nums.fatals),
                    "Failed to Serialize. This indicates a bad DB state: {e}");
            }
        }
        ta.commit().await?;
    }
    Ok(())
}

#[instrument(skip_all)]
async fn recv_closure(mut rx: tokio::sync::mpsc::Receiver<pazufa_models::Vorgang>) -> Result<()> {
    let mut file = tokio::fs::File::create(REPLAY_RECORD_NAME).await?;
    while let Some(vg) = rx.recv().await {
        file.write_all(serde_json::to_string(&vg)?.as_bytes())
            .await?;
        file.write_all(std::slice::from_ref(&b'\n')).await?;
    }
    Ok(())
}

/// Potentially long-running function.
/// This function replays all Vorgang objects into the database
/// # Errors
/// Can Fail due to database errors, file System errors or fatal deserialization failures
pub async fn replay_vorgang_database(mode: ReplayChoice, pool: &PgPool) -> Result<()> {
    let (tx, rx) = tokio::sync::mpsc::channel(512);
    let count: i64 = sqlx::query_scalar!("SELECT COUNT(1) as \"count!: i64\" FROM vorgang")
        .fetch_one(pool)
        .await?;
    let nums = Numbers {
        count,
        errors: Arc::new(RwLock::new(0i64)),
        success: Arc::new(RwLock::new(0i64)),
        fatals: Arc::new(RwLock::new(0i64)),
        part_id: 0,
        num_partitions: 4,
    };
    #[rustfmt::skip]
    tokio::join!(
        check_partition(mode, Numbers{part_id: 0, ..nums.clone()}, tx.clone(), pool),
        check_partition(mode, Numbers{part_id: 1, ..nums.clone()}, tx.clone(), pool),
        check_partition(mode, Numbers{part_id: 2, ..nums.clone()}, tx.clone(), pool),
        check_partition(mode, Numbers{part_id: 3, ..nums.clone()}, tx, pool),
        recv_closure(rx)
    )
    .1?;
    Ok(())
}
