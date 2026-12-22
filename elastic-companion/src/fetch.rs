use crate::Config;
use anyhow::Result;
use elasticsearch::http::response::Response;
use elasticsearch::{BulkOperation, BulkOperations, BulkParts, Elasticsearch};
use pazufa_backend_lib::db::retrieve;
use pazufa_models::IntoConventional;
use serde::Serialize;
use sqlx::{PgPool, PgTransaction};
use std::sync::Arc;
use tokio::sync::mpsc::Receiver;
use tokio::sync::mpsc::Sender;
use tracing::warn;

type TSType = chrono::DateTime<chrono::Utc>;
const PER_PAGE_MAX: u32 = 10;
const CHANNEL_BUFFER_SIZE: usize = 100;

pub async fn fetch_loop<BackendCall, B: Sized + Sync + Send + 'static>(
    db_pool: Arc<PgPool>,
    tx: Sender<Vec<BulkOperation<B>>>,
    mut closure: BackendCall,
) -> Result<()>
where
    BackendCall: AsyncFnMut(u32, &mut PgTransaction<'_>) -> Result<Vec<BulkOperation<B>>>,
{
    let mut ta = db_pool.begin().await?;
    for i in 1.. {
        let objects: Vec<BulkOperation<B>> = closure(i, &mut ta).await?;
        if objects.is_empty() {
            break;
        }
        tx.send(objects).await?;
    }
    ta.commit().await?;
    Ok(())
}

async fn send_batches<B: Serialize, T: Into<BulkOperation<B>>>(
    es_client: Arc<Elasticsearch>,
    index_name: String,
    mut receiver: Receiver<Vec<T>>,
) -> Result<()> {
    let bulk_parts = BulkParts::Index(&index_name);
    while let Some(ops) = receiver.recv().await {
        let mut bulk_operations = BulkOperations::new();
        for op in ops {
            bulk_operations.push(op)?;
        }
        let response = match es_client
            .bulk(bulk_parts.clone())
            .body(vec![bulk_operations])
            .send()
            .await
            .and_then(Response::error_for_status_code)
        {
            Ok(response) => response,
            Err(e) => {
                warn!("Failed to send to elasticsearch: {e}");
                return Err(e.into());
            }
        };
        log_rejected_items(&index_name, &response.json().await?);
    }
    Ok(())
}

/// A bulk request answers 200 even when single items fail; their errors are
/// only in the body. Logged, not raised, so the rest of the batch still syncs.
fn log_rejected_items(index_name: &str, body: &serde_json::Value) {
    if body["errors"] != true {
        return;
    }
    let items = body["items"].as_array().map_or(&[][..], Vec::as_slice);
    for item in items
        .iter()
        .filter_map(|item| item.as_object()?.values().next())
    {
        let Some(error) = item.get("error") else {
            continue;
        };
        let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
        warn!(
            "Elasticsearch rejected {} in {index_name} ({}): {}: {}",
            text(&item["_id"]),
            item["status"],
            text(&error["type"]),
            text(&error["reason"])
        );
    }
}

pub async fn sync_vorgang(
    config: &Config,
    last_mod: TSType,
    es_client: Arc<Elasticsearch>,
    db_pool: Arc<PgPool>,
) -> Result<()> {
    if let Some(ref index_name) = config.index_vorgang {
        tracing::info!("Indexing Vorgang Objects");
        let (tx, rx) = tokio::sync::mpsc::channel(CHANNEL_BUFFER_SIZE);
        // vorgang fetch join handle
        let vfetchjh = tokio::spawn(fetch_loop(
            Arc::clone(&db_pool),
            tx.clone(),
            async move |page: u32, ta| {
                let (_, vector) = retrieve::vorgang_by_parameter(
                    retrieve::VGGetParameters {
                        if_mod_since: Some(last_mod),
                        ..Default::default()
                    },
                    Some(page),
                    Some(PER_PAGE_MAX),
                    true,
                    ta,
                )
                .await?;
                Ok(vector
                    .into_iter()
                    .map(|vorgang| {
                        let api_id = vorgang.api_id;
                        BulkOperation::index(vorgang.into_conventional())
                            .id(api_id)
                            .into()
                    })
                    .collect())
            },
        ));
        let vdelh = tokio::spawn(fetch_loop(
            Arc::clone(&db_pool),
            tx,
            async move |page, ta| {
                if page > 1 {
                    return Ok(vec![]);
                }
                let result =
                    retrieve::tombstone::get_deleted_vorgang_since(&mut **ta, last_mod).await?;
                Ok(result
                    .iter()
                    .map(|id| BulkOperation::delete(*id).into())
                    .collect())
            },
        ));
        // vorgang index join handle
        let vindexjh = tokio::spawn(send_batches(Arc::clone(&es_client), index_name.clone(), rx));
        tokio::join!(vfetchjh, vindexjh, vdelh).1??;
        tracing::info!("Indexing finished");
    } else {
        tracing::warn!("Vorgang was not configured for fetching, skipping...");
    }

    Ok(())
}
pub async fn sync_sitzung(
    config: &Config,
    last_mod: TSType,
    es_client: Arc<Elasticsearch>,
    db_pool: Arc<PgPool>,
) -> Result<()> {
    if let Some(ref index_name) = config.index_sitzungen {
        tracing::info!("Indexing Sitzung Objects");
        let (tx, rx) = tokio::sync::mpsc::channel(CHANNEL_BUFFER_SIZE);
        // vorgang fetch join handle
        let vfetchjh = tokio::spawn(fetch_loop(
            Arc::clone(&db_pool),
            tx.clone(),
            async move |page: u32, ta| {
                let (_, vector) = retrieve::sitzung_by_parameter(
                    &retrieve::SitzungFilterParameters {
                        since: Some(last_mod),
                        ..Default::default()
                    },
                    Some(page),
                    Some(PER_PAGE_MAX),
                    true,
                    ta,
                )
                .await?;
                Ok(vector
                    .into_iter()
                    .filter_map(|sitzung| {
                        let api_id = sitzung.api_id?;
                        Some(
                            BulkOperation::index(sitzung.into_conventional())
                                .id(api_id)
                                .into(),
                        )
                    })
                    .collect())
            },
        ));
        let vdelh = tokio::spawn(fetch_loop(
            Arc::clone(&db_pool),
            tx,
            async move |page, ta| {
                if page > 1 {
                    return Ok(vec![]);
                }
                let result =
                    retrieve::tombstone::get_deleted_sitzung_since(&mut **ta, last_mod).await?;
                Ok(result
                    .iter()
                    .map(|id| BulkOperation::delete(*id).into())
                    .collect())
            },
        ));
        // sitzung index join handle
        let vindexjh = tokio::spawn(send_batches(Arc::clone(&es_client), index_name.clone(), rx));
        tokio::join!(vfetchjh, vindexjh, vdelh).1??;
        tracing::info!("Indexing finished");
    } else {
        tracing::warn!("Sitzung was not configured for fetching, skipping...");
    }

    Ok(())
}
pub async fn sync_dokument(
    config: &Config,
    last_mod: TSType,
    es_client: Arc<Elasticsearch>,
    db_pool: Arc<PgPool>,
) -> Result<()> {
    if let Some(ref index_name) = config.index_documents {
        tracing::info!("Indexing Dokument Objects");
        let (tx, rx) = tokio::sync::mpsc::channel(CHANNEL_BUFFER_SIZE);
        // vorgang fetch join handle
        let vfetchjh = tokio::spawn(fetch_loop(
            Arc::clone(&db_pool),
            tx.clone(),
            async move |page: u32, ta| {
                let (_, vector) = retrieve::get_dokument_by_parameter(
                    retrieve::DokumentRetrivalParameters {
                        if_mod_since: Some(last_mod),
                        page: Some(page),
                        per_page: Some(PER_PAGE_MAX),
                        ..Default::default()
                    },
                    ta,
                )
                .await?;
                Ok(vector
                    .into_iter()
                    .filter_map(|dokument| {
                        let api_id = dokument.api_id?;
                        Some(
                            BulkOperation::index(dokument.into_conventional())
                                .id(api_id)
                                .into(),
                        )
                    })
                    .collect())
            },
        ));
        let vdelh = tokio::spawn(fetch_loop(
            Arc::clone(&db_pool),
            tx,
            async move |page, ta| {
                if page > 1 {
                    return Ok(vec![]);
                }
                let result =
                    retrieve::tombstone::get_deleted_dokument_since(&mut **ta, last_mod).await?;
                Ok(result
                    .iter()
                    .map(|id| BulkOperation::delete(*id).into())
                    .collect())
            },
        ));
        // vorgang index join handle
        let vindexjh = tokio::spawn(send_batches(Arc::clone(&es_client), index_name.clone(), rx));
        tokio::join!(vfetchjh, vindexjh, vdelh).1??;
        tracing::info!("Indexing finished");
    } else {
        tracing::warn!("Dokument was not configured for fetching, skipping...");
    }

    Ok(())
}
