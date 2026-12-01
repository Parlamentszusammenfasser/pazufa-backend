use crate::Result;
use sqlx::{PgExecutor, PgTransaction, query, query_scalar};
use std::env::temp_dir;
use std::path::Path;
use tracing::info;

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

struct VorgangExportSet;
impl VorgangExportSet {
    fn new(path: &Path) -> Self {
        Self
    }
    // loop through all vorgang objects, with parallelism
    async fn export(&mut self, tx: &mut PgTransaction<'_>) -> Result<()> {
        // check for available parallelism
        // spawn x tasks and join! them, all retrieving all vorgang objects and writing them to
        // the disk
        let (min, max, count) =
            query!("SELECT MAX(id) as id_max, MIN(id) as id_min, COUNT(1) as cnt FROM vorgang")
                .map(|r| (r.id_max, r.id_min, r.cnt))
                .fetch_one(&mut **tx)
                .await?;

        todo!(
            "partition the index, check available parallelism, export via inner / private function"
        )
    }
    async fn import(&mut self, tx: &mut PgTransaction<'_>) -> Result<()> {
        todo!("insert vorgänge one-by-one, is a TX anyways")
    }
}

/// Potentially long-running function.
/// This function replays all Vorgang objects into the database
/// # Errors
/// Can Fail due to database errors, file System errors or fatal deserialization failures
pub async fn replay_vorgang_database(tx: &mut PgTransaction<'_>) -> Result<()> {
    let path = temp_dir().join("pzf-replay");
    std::fs::create_dir(&path)?;
    info!(
        "Starting replay of existing Vorgang objects, directory is: {:?}",
        path.to_str()
    );
    let mut ves = VorgangExportSet::new(&path);
    ves.export(tx).await?;
    info!("Vorgänge exported");
    query!("DELETE FROM vorgang").execute(&mut **tx).await?;
    ves.import(tx).await?;
    info!("Vorgänge reloaded");
    // delete export set
    // check integrity
    info!("Replay Finished");
    Ok(())
}
