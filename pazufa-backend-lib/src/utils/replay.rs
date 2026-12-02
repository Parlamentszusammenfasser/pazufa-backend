use crate::{PazufaError, Result};
use sqlx::{PgExecutor, PgPool, PgTransaction, query, query_scalar};
use std::env::temp_dir;
use std::path::{Path, PathBuf};
use tokio::io::AsyncWriteExt;
use tracing::{info, instrument};

// do 4 in parallel for now. 4
const PARALLELISM: usize = 4;
const REPLAY_RECORD_NAME: &str = "replay-record-";

/// Returns whether the version passed in is lexicographically bigger than the one
/// # Errors
/// can fail due to database errors
pub async fn is_version_upgrade(
    version: &str,
    exe: impl PgExecutor<'_>,
) -> Result<std::cmp::Ordering> {
    let db_version: String =
        query_scalar!("SELECT value as \"String!\" FROM metadata WHERE field = 'backend_version'")
            .fetch_one(exe)
            .await?;
    Ok(version.cmp(&db_version))
}

struct VorgangExportSet {
    temp_path: PathBuf,
}
impl VorgangExportSet {
    fn new(temp_path: &Path) -> Self {
        Self {
            temp_path: temp_path.into(),
        }
    }
    // loop through all vorgang objects, with parallelism
    #[instrument(skip_all)]
    async fn export(&mut self, pool: &PgPool) -> Result<()> {
        // follows the inclusivity convention of 0..max
        #[instrument(skip_all, fields(part=%partition_id))]
        async fn partitioned_fetch(
            partition_id: i32,
            lower: i32,
            upper: i32,
            temp_path: &Path,
            mut ta: PgTransaction<'_>,
        ) -> Result<()> {
            #[instrument(skip_all, fields(id_count=%ids.len()))]
            async fn send_closure(
                ids: Vec<i32>,
                tx: tokio::sync::mpsc::Sender<pazufa_models::Vorgang>,
                ta: &mut PgTransaction<'_>,
            ) -> Result<()> {
                for id in ids {
                    let vg = crate::db::retrieve::vorgang::vorgang_by_id(id, true, ta).await?;
                    tx.send(vg).await.map_err(|e| PazufaError::Other {
                        message: format!("Tokio Sender is out of memory: {e}"),
                    })?;
                }
                Ok(())
            }
            #[instrument(skip_all, fields(part=%partition_id, temp_path=?temp_path))]
            async fn recv_closure(
                partition_id: i32,
                temp_path: &Path,
                mut rx: tokio::sync::mpsc::Receiver<pazufa_models::Vorgang>,
            ) -> Result<()> {
                let filename = format!("{REPLAY_RECORD_NAME}-{partition_id}.jsonl");
                let file_path = temp_path.join(&filename);
                let mut file = tokio::fs::File::create(file_path).await?;
                while let Some(vg) = rx.recv().await {
                    file.write_all(&serde_json::to_string(&vg)?.into_bytes())
                        .await?;
                    file.write_all(std::slice::from_ref(&b'\n')).await?;
                }
                Ok(())
            }
            let ids = sqlx::query_scalar!(
                "SELECT id FROM vorgang WHERE id >= $1 AND id < $2",
                lower,
                upper
            )
            .fetch_all(&mut *ta)
            .await?;
            let (tx, rx) = tokio::sync::mpsc::channel(512);
            tokio::join!(
                send_closure(ids, tx, &mut ta),
                recv_closure(partition_id, temp_path, rx)
            )
            .1?;

            Ok(())
        }

        // check for available parallelism
        // spawn x tasks and join! them, all retrieving all vorgang objects and writing them to
        // the disk
        let ids = query_scalar!("SELECT id FROM vorgang ORDER BY ID ASC")
            .fetch_all(pool)
            .await?;
        if ids.is_empty() {
            tracing::info!("There are no Vorgänge to be replayed - finishing run");
            return Ok(());
        }
        tracing::debug!(count=%ids.len(), "found");
        let count = ids.len();
        #[allow(
            clippy::arithmetic_side_effects,
            reason = "just 4 numbers, easy checking"
        )]
        tokio::join!(
            partitioned_fetch(
                0,
                ids[0],
                ids[count / PARALLELISM],
                &self.temp_path,
                pool.begin().await?
            ),
            partitioned_fetch(
                1,
                ids[count / PARALLELISM],
                ids[count / PARALLELISM * 2],
                &self.temp_path,
                pool.begin().await?
            ),
            partitioned_fetch(
                2,
                ids[count / PARALLELISM * 2],
                ids[count / PARALLELISM * 3],
                &self.temp_path,
                pool.begin().await?
            ),
            partitioned_fetch(
                3,
                ids[count / PARALLELISM * 3],
                ids[count - 1] + 1,
                &self.temp_path,
                pool.begin().await?
            ),
        )
        .1?;
        Ok(())
    }
    async fn import(&mut self, tx: &mut PgTransaction<'_>) -> Result<()> {
        // TODO: Currently a No-Op
        Ok(())
    }
}

/// Potentially long-running function.
/// This function replays all Vorgang objects into the database
/// # Errors
/// Can Fail due to database errors, file System errors or fatal deserialization failures
pub async fn replay_vorgang_database(pool: &PgPool) -> Result<()> {
    let path = temp_dir().join("pzf-replay");
    if path.exists() {
        std::fs::remove_dir_all(&path)?;
    }
    std::fs::create_dir(&path)?;
    info!(
        "Starting replay of existing Vorgang objects, directory is: {:?}",
        path.to_str()
    );
    let mut ves = VorgangExportSet::new(&path);

    Box::pin(ves.export(pool)).await?;
    info!("Vorgänge exported");
    query!("DELETE FROM vorgang").execute(pool).await?;
    ves.import(&mut pool.begin().await?).await?;
    info!("Vorgänge reloaded");
    // delete export set
    // check integrity
    info!("Replay Finished");
    Ok(())
}
