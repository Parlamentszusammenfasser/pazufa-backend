use crate::{ReplayMode, Result};
use pazufa_models::tracks::Tracks;
use sqlx::PgPool;
use std::sync::Arc;
use std::sync::atomic::AtomicI64;
const CHANNEL_BUFFER: usize = 512;

#[derive(Clone)]
struct Numbers {
    part_id: i32,
    num_partitions: i32,
    count: i64,
    success: Arc<AtomicI64>,
    errors: Arc<AtomicI64>,
    fatals: Arc<AtomicI64>,
}

/// Potentially long-running function.
/// Takes all primary objects of the database and runs them through their deserialization and
/// validation checks, marking all as degraded that did not pass the check.
/// # Errors
/// Can Fail due to database errors, file System errors or fatal deserialization failures
pub async fn replay_all(mode: ReplayMode, tracks: &Tracks, pool: &PgPool) -> Result<()> {
    tokio::join!(
        vorgang::replay(mode, tracks, pool),
        sitzung::replay(mode, pool)
    )
    .1
}

mod vorgang {
    use super::{CHANNEL_BUFFER, Numbers};
    use crate::{PazufaError, ReplayMode, Result};
    use pazufa_models::tracks::Tracks;
    use sqlx::{PgPool, PgTransaction};
    use std::result::Result as SRes;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering as AOrd};
    use tokio::io::AsyncWriteExt;
    use tracing::instrument;

    const REPLAY_RECORD_NAME: &str = "vorgang_fails.jsonl";

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "only fails if vorgänge cannot be counted by i64 anyways"
    )]
    #[instrument(skip_all, fields(part=%nums.part_id, count=%nums.count))]
    async fn check_partition(
        nums: Numbers,
        tracks: &Tracks,
        tx: tokio::sync::mpsc::Sender<pazufa_models::Vorgang>,
        pool: &PgPool,
    ) -> Result<()> {
        async fn mark_degraded(api_id: uuid::Uuid, ta: &mut PgTransaction<'_>) -> Result<()> {
            sqlx::query!(
                "UPDATE vorgang SET degraded = TRUE WHERE api_id = $1",
                api_id
            )
            .execute(&mut **ta)
            .await?;
            Ok(())
        }
        async fn mark_nondegraded(api_id: uuid::Uuid, ta: &mut PgTransaction<'_>) -> Result<()> {
            sqlx::query!(
                "UPDATE vorgang SET degraded = FALSE WHERE api_id = $1",
                api_id
            )
            .execute(&mut **ta)
            .await?;
            Ok(())
        }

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
            let result: SRes<SRes<SRes<pazufa_models::Vorgang, _>, _>, _> =
                serde_json::to_string(&vg).map(|s| {
                    serde_json::from_str(&s)
                        .map(|redes_vg| tracks.validate(&redes_vg).map(|()| redes_vg))
                });

            match result {
                Err(e) => {
                    nums.fatals.fetch_add(1, AOrd::Relaxed);
                    tracing::error!(api_id = %vg.api_id, s=%nums.success.load(AOrd::Relaxed),
                    e=%nums.errors.load(AOrd::Relaxed), f=%nums.fatals.load(AOrd::Relaxed),
                    "Failed to Serialize. This indicates a bad DB state: {e}");
                }
                Ok(Err(e)) => {
                    let api_id = vg.api_id;
                    tx.send(vg).await.map_err(|e| {
                        PazufaError::other(format!("Tokio Sender is out of memory: {e}"))
                    })?;
                    mark_degraded(api_id, &mut ta).await?;

                    nums.errors.fetch_add(1, AOrd::Relaxed);
                    tracing::warn!(api_id = %api_id,       s=%nums.success.load(AOrd::Relaxed),
                        e=%nums.errors.load(AOrd::Relaxed), f=%nums.fatals.load(AOrd::Relaxed),
                        "  Re-Deserialize failed: {e}"
                    );
                }
                Ok(Ok(Err(tv_err))) => {
                    let api_id = vg.api_id;
                    tx.send(vg).await.map_err(|e| {
                        PazufaError::other(format!("Tokio Sender is out of memory: {e}"))
                    })?;
                    mark_degraded(api_id, &mut ta).await?;

                    nums.errors.fetch_add(1, AOrd::Relaxed);
                    tracing::warn!(api_id = %api_id, s=%nums.success.load(AOrd::Relaxed),
                    e=%nums.errors.load(AOrd::Relaxed), f=%nums.fatals.load(AOrd::Relaxed),
                    "Track Validation failed: {tv_err}");
                }
                Ok(Ok(Ok(_))) => {
                    nums.success.fetch_add(1, AOrd::Relaxed);
                    mark_nondegraded(vg.api_id, &mut ta).await?;
                    tracing::debug!(api_id = %vg.api_id, s=%nums.success.load(AOrd::Relaxed),
                    e=%nums.errors.load(AOrd::Relaxed), f=%nums.fatals.load(AOrd::Relaxed),
                    "Success");
                }
            }
            ta.commit().await?;
        }
        Ok(())
    }

    #[instrument(skip_all)]
    async fn recv_closure(
        mode: ReplayMode,
        mut rx: tokio::sync::mpsc::Receiver<pazufa_models::Vorgang>,
    ) -> Result<()> {
        if matches!(mode, ReplayMode::WriteOut) {
            let mut file = tokio::fs::File::create(REPLAY_RECORD_NAME).await?;
            while let Some(vg) = rx.recv().await {
                file.write_all(serde_json::to_string(&vg)?.as_bytes())
                    .await?;
                file.write_all(std::slice::from_ref(&b'\n')).await?;
                // TODO: compress as hard as you can
            }
        } else {
            while rx.recv().await.is_some() {}
        }
        Ok(())
    }

    pub(super) async fn replay(mode: ReplayMode, tracks: &Tracks, pool: &PgPool) -> Result<()> {
        let (tx, rx) = tokio::sync::mpsc::channel(CHANNEL_BUFFER);
        let count: i64 = sqlx::query_scalar!("SELECT COUNT(1) as \"count!: i64\" FROM vorgang")
            .fetch_one(pool)
            .await?;
        let nums = Numbers {
            count,
            errors: Arc::new(AtomicI64::new(0)),
            success: Arc::new(AtomicI64::new(0)),
            fatals: Arc::new(AtomicI64::new(0)),
            part_id: 0,
            num_partitions: 8,
        };
        #[rustfmt::skip]
    tokio::join!(
        check_partition(Numbers{part_id: 0, ..nums.clone()}, tracks, tx.clone(), pool),
        check_partition(Numbers{part_id: 1, ..nums.clone()}, tracks, tx.clone(), pool),
        check_partition(Numbers{part_id: 2, ..nums.clone()}, tracks, tx.clone(), pool),
        check_partition(Numbers{part_id: 3, ..nums.clone()}, tracks, tx.clone(), pool),
        check_partition(Numbers{part_id: 4, ..nums.clone()}, tracks, tx.clone(), pool),
        check_partition(Numbers{part_id: 5, ..nums.clone()}, tracks, tx.clone(), pool),
        check_partition(Numbers{part_id: 6, ..nums.clone()}, tracks, tx.clone(), pool),
        check_partition(Numbers{part_id: 7, ..nums.clone()}, tracks, tx, pool),
        recv_closure(mode, rx)
    )
    .1?;
        tracing::info!(success=%nums.success.load(AOrd::Relaxed), errors=%nums.errors.load(AOrd::Relaxed),
        fatal=%nums.fatals.load(AOrd::Relaxed), "Replay Statistics", );
        Ok(())
    }
}

mod sitzung {
    use super::{CHANNEL_BUFFER, Numbers};
    use crate::{PazufaError, ReplayMode, Result};
    use sqlx::{PgPool, PgTransaction};
    use std::result::Result as SRes;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering as AOrd};
    use tokio::io::AsyncWriteExt;
    use tracing::instrument;

    const REPLAY_RECORD_NAME: &str = "sitzung_fails.jsonl";

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "only fails if vorgänge cannot be counted by i64 anyways"
    )]
    #[instrument(skip_all, fields(part=%nums.part_id, count=%nums.count))]
    async fn check_partition(
        nums: Numbers,
        tx: tokio::sync::mpsc::Sender<pazufa_models::Sitzung>,
        pool: &PgPool,
    ) -> Result<()> {
        async fn mark_degraded(api_id: uuid::Uuid, ta: &mut PgTransaction<'_>) -> Result<()> {
            sqlx::query!(
                "UPDATE sitzung SET degraded = TRUE WHERE api_id = $1",
                api_id
            )
            .execute(&mut **ta)
            .await?;
            Ok(())
        }
        async fn mark_nondegraded(api_id: uuid::Uuid, ta: &mut PgTransaction<'_>) -> Result<()> {
            sqlx::query!(
                "UPDATE sitzung SET degraded = FALSE WHERE api_id = $1",
                api_id
            )
            .execute(&mut **ta)
            .await?;
            Ok(())
        }

        let ids: Vec<i32> = sqlx::query_scalar!(
            "SELECT id FROM sitzung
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
            let sitz = crate::db::retrieve::sitzung::sitzung_by_id(id, true, &mut ta).await?;
            let result: SRes<SRes<pazufa_models::Sitzung, _>, _> =
                serde_json::to_string(&sitz).map(|s| serde_json::from_str(&s));

            match result {
                Err(e) => {
                    nums.fatals.fetch_add(1, AOrd::Relaxed);
                    tracing::error!(api_id = ?sitz.api_id, s=%nums.success.load(AOrd::Relaxed),
                    e=%nums.errors.load(AOrd::Relaxed), f=%nums.fatals.load(AOrd::Relaxed),
                    "Failed to Serialize. This indicates a bad DB state: {e}");
                }
                Ok(Err(e)) => {
                    let Some(api_id) = sitz.api_id else {
                        unreachable!("Is a Database guarantee");
                    };
                    tx.send(sitz).await.map_err(|e| {
                        PazufaError::other(format!("Tokio Sender is out of memory: {e}"))
                    })?;
                    mark_degraded(api_id, &mut ta).await?;

                    nums.errors.fetch_add(1, AOrd::Relaxed);
                    tracing::warn!(api_id = %api_id,       s=%nums.success.load(AOrd::Relaxed),
                        e=%nums.errors.load(AOrd::Relaxed), f=%nums.fatals.load(AOrd::Relaxed),
                        "  Re-Deserialize failed: {e}"
                    );
                }
                Ok(Ok(_)) => {
                    let Some(api_id) = sitz.api_id else {
                        unreachable!("Is a Database guarantee");
                    };
                    nums.success.fetch_add(1, AOrd::Relaxed);
                    mark_nondegraded(api_id, &mut ta).await?;
                    tracing::debug!(api_id = %api_id, s=%nums.success.load(AOrd::Relaxed),
                    e=%nums.errors.load(AOrd::Relaxed), f=%nums.fatals.load(AOrd::Relaxed),
                    "Success");
                }
            }
            ta.commit().await?;
        }
        Ok(())
    }

    #[instrument(skip_all)]
    async fn recv_closure(
        mode: ReplayMode,
        mut rx: tokio::sync::mpsc::Receiver<pazufa_models::Sitzung>,
    ) -> Result<()> {
        if matches!(mode, ReplayMode::WriteOut) {
            let mut file = tokio::fs::File::create(REPLAY_RECORD_NAME).await?;
            while let Some(vg) = rx.recv().await {
                file.write_all(serde_json::to_string(&vg)?.as_bytes())
                    .await?;
                file.write_all(std::slice::from_ref(&b'\n')).await?;
            }
        // TODO: compress as hard as you can
        } else {
            while rx.recv().await.is_some() {}
        }
        Ok(())
    }

    pub(super) async fn replay(mode: ReplayMode, pool: &PgPool) -> Result<()> {
        let (tx, rx) = tokio::sync::mpsc::channel(CHANNEL_BUFFER);
        let count: i64 = sqlx::query_scalar!("SELECT COUNT(1) as \"count!: i64\" FROM sitzung")
            .fetch_one(pool)
            .await?;
        let nums = Numbers {
            count,
            errors: Arc::new(AtomicI64::new(0)),
            success: Arc::new(AtomicI64::new(0)),
            fatals: Arc::new(AtomicI64::new(0)),
            part_id: 0,
            num_partitions: 8,
        };
        #[rustfmt::skip]
    tokio::join!(
        check_partition(Numbers{part_id: 0, ..nums.clone()}, tx.clone(), pool),
        check_partition(Numbers{part_id: 1, ..nums.clone()}, tx.clone(), pool),
        check_partition(Numbers{part_id: 2, ..nums.clone()}, tx.clone(), pool),
        check_partition(Numbers{part_id: 3, ..nums.clone()}, tx.clone(), pool),
        check_partition(Numbers{part_id: 4, ..nums.clone()}, tx.clone(), pool),
        check_partition(Numbers{part_id: 5, ..nums.clone()}, tx.clone(), pool),
        check_partition(Numbers{part_id: 6, ..nums.clone()}, tx.clone(), pool),
        check_partition(Numbers{part_id: 7, ..nums.clone()}, tx, pool),
        recv_closure(mode, rx)
    )
    .1?;
        tracing::info!(success=%nums.success.load(AOrd::Relaxed), errors=%nums.errors.load(AOrd::Relaxed),
        fatal=%nums.fatals.load(AOrd::Relaxed), "Replay Statistics", );
        Ok(())
    }
}
