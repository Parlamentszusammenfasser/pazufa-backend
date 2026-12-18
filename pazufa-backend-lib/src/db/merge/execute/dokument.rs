use super::super::candidates::dokument_merge_candidates;
use super::MatchState;
use crate::db::KeyIndex;
use crate::db::insert::{self, insert_or_retrieve_autor};
use crate::error::DataValidationError;
use crate::utils::notify::notify_ambiguous_match;
use crate::utils::tracing::{Action, LoggedObject, OBJLOG_TARGET};
use crate::{PazufaServer, Result};
use pazufa_models::enumerations::{HashStrategy, Mime};
use pazufa_models::{self as models, RoundTimestamp};
use tracing::{debug, info};
use uuid::Uuid;

async fn merge_hashes_of_dok(
    db_id: i32,
    hash: &models::HashWrapper,
    tx: &mut sqlx::PgTransaction<'_>,
) -> Result<()> {
    let mut hash_values: Vec<String> = vec![];
    let mut hash_types: Vec<String> = vec![];
    let mut hash_mimes: Vec<String> = vec![];
    match hash {
        models::dokument::HashWrapper::Legacy(h) => {
            hash_values.push(h.clone());
            hash_types.push(HashStrategy::Sha256Bytes.to_string());
            hash_mimes.push(Mime::ApplicationPdf.to_string());
        }
        models::dokument::HashWrapper::Future(hashes) => {
            for ht in hashes {
                hash_values.push(ht.value.clone());
                hash_types.push(ht.strategy.to_string());
                hash_mimes.push(ht.mime.to_string());
            }
        }
    }
    sqlx::query!(
        "INSERT INTO dok_hashes(dok_id, hash_strat_id, value, mime_id)
        SELECT $1, hs.id, i.value, m.id
            FROM 
                UNNEST($2::text[], $3::text[], $4::text[]) as i(strat, value, mime), 
                hash_strategy hs,
                mime m
            WHERE 
                hs.value = i.strat AND
                m.value = i.mime
        ON CONFLICT (dok_id, hash_strat_id) 
        DO UPDATE SET 
            value=EXCLUDED.value,
            mime_id=EXCLUDED.mime_id
            ",
        db_id,
        &hash_types[..],
        &hash_values[..],
        &hash_mimes[..]
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
async fn merge_zusammenfassung_of_dok(
    db_id: i32,
    zusammenfassung: &models::ZusammenfassungWrapper,
    tx: &mut sqlx::PgTransaction<'_>,
) -> Result<()> {
    let mut zf_values: Vec<String> = vec![];
    let mut zf_types: Vec<String> = vec![];
    match &zusammenfassung {
        models::dokument::ZusammenfassungWrapper::Legacy(zf) => {
            zf_values.push(zf.clone());
            zf_types.push("full".to_string());
        }
        models::dokument::ZusammenfassungWrapper::Future(zfs) => {
            for zf in zfs {
                zf_values.push(zf.inhalt.clone());
                zf_types.push(zf.typ.clone());
            }
        }
    }
    sqlx::query!(
        "INSERT INTO zusammenf_typ (value) 
            SELECT * FROM UNNEST($1::text[]) ON CONFLICT (value) DO NOTHING",
        &zf_types[..]
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "INSERT INTO dok_zusammenfassungen(dok_id, zf_typ, value)
        SELECT $1, zft.id, i.value
            FROM UNNEST($2::text[], $3::text[]) as i(tp, value), zusammenf_typ as zft
            WHERE zft.value = i.tp
        ON CONFLICT (dok_id, zf_typ) DO UPDATE SET value=EXCLUDED.value",
        db_id,
        &zf_types[..],
        &zf_values[..]
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) async fn execute_merge_dokument(
    model: &models::Dokument,
    candidate: i32,
    scraper_id: Uuid,
    collector_key: KeyIndex,
    tx: &mut sqlx::PgTransaction<'_>,
    srv: &PazufaServer,
) -> Result<()> {
    let db_id = candidate;
    let original_state = crate::db::retrieve::dokument_by_id(db_id, tx)
        .await?
        .into_rounded();
    // master update
    sqlx::query!(
        "UPDATE dokument SET
        drucksnr = $2, titel =$3,
        kurztitel = COALESCE($4, kurztitel), vorwort=COALESCE($5, vorwort),
        volltext=COALESCE($6, volltext),
        zp_lastmod=$7, link=$8, meinung=$9
        WHERE dokument.id = $1
        ",
        db_id,
        model.drucksnr,
        model.titel,
        model.kurztitel,
        model.vorwort,
        model.volltext,
        model.zp_modifiziert,
        model.link,
        model.meinung.map(i32::from)
    )
    .execute(&mut **tx)
    .await?;
    // hashes: replace if strategy bin conflicts
    merge_hashes_of_dok(db_id, &model.hash, tx).await?;

    // zusammenfassung: replace by type
    if let Some(zusf) = &model.zusammenfassung {
        merge_zusammenfassung_of_dok(db_id, zusf, tx).await?;
    }

    // schlagworte::UNION
    insert::insert_schlagworte_of_dok(db_id, &model.schlagworte, tx).await?;
    // autoren::UNION
    let mut aids = vec![];
    for a in &model.autoren {
        aids.push(insert_or_retrieve_autor(a, tx).await?);
    }
    sqlx::query!(
        "INSERT INTO rel_dok_autor(dok_id, aut_id)
    SELECT $1, blub FROM UNNEST($2::int4[]) as blub 
    ON CONFLICT DO NOTHING",
        db_id,
        &aids[..]
    )
    .execute(&mut **tx)
    .await?;

    sqlx::query!(
        "INSERT INTO scraper_touched_dokument(dok_id, collector_key, scraper) 
    VALUES ($1, $2, $3) 
    ON CONFLICT(dok_id, scraper) DO UPDATE SET time_stamp=NOW()",
        db_id,
        collector_key,
        scraper_id
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "WITH ranked_objects AS (
        SELECT dok_id, scraper, 
        ROW_NUMBER() OVER (
            PARTITION BY dok_id
            ORDER BY time_stamp DESC
        ) AS rn 
        FROM scraper_touched_dokument
        )
        DELETE FROM scraper_touched_dokument st
        USING ranked_objects ro
        WHERE st.dok_id=ro.dok_id AND
        st.scraper=ro.scraper AND
        ro.rn > $1",
        i64::from(srv.config.per_object_scraper_log_size)
    )
    .execute(&mut **tx)
    .await?;
    let merged_state = crate::db::retrieve::dokument_by_id(db_id, tx).await?;
    let merged_state = merged_state.into_rounded();
    if original_state != merged_state {
        sqlx::query!(
            "UPDATE dokument SET meta_last_modified = NOW() WHERE id = $1",
            db_id
        )
        .execute(&mut **tx)
        .await?;
    }
    debug!(
        api_id_in = ?model.api_id,
        api_id_db = ?merged_state.api_id,
        "Merging Dokument into Database successful"
    );

    info!(
    target: OBJLOG_TARGET,
    action = %Action::Update,
    object = %LoggedObject::Dokument,
    api_id_in = ?model.api_id,
    api_id_db = ?merged_state.api_id,
    scraper_id = %scraper_id
    );
    Ok(())
}

/// if id & not in database: fail.
/// if id & in database: add to list of associated documents
/// if document: match & integrate or insert.
pub(crate) async fn insert_or_merge_dok(
    dok: &models::DokumentOrApiId,
    scraper_id: Uuid,
    collector_key: KeyIndex,
    tx: &mut sqlx::PgTransaction<'_>,
    srv: &PazufaServer,
) -> Result<i32> {
    match dok {
        models::DokumentOrApiId::ApiId(uuid) => {
            let id = sqlx::query_scalar!("SELECT id FROM dokument d WHERE d.api_id = $1", uuid)
                .fetch_optional(&mut **tx)
                .await?;
            if let Some(id) = id {
                Ok(id)
            } else {
                Err(DataValidationError::IncompleteDataSupplied {
                    input: format!("Supplied uuid `{uuid}` as document id without a body, but no such ID is in the database.") }.into())
            }
        }
        models::DokumentOrApiId::Dokument(dok) => {
            let matches = dokument_merge_candidates(dok, &mut **tx, srv).await?;
            match matches {
                MatchState::NoMatch => {
                    let did =
                        crate::db::insert::insert_dokument(dok, scraper_id, collector_key, tx, srv)
                            .await?;
                    Ok(did)
                }
                MatchState::ExactlyOne(matchmod) => {
                    debug!(api_id = ?dok.api_id, db_id = matchmod, "Found exactly one matching Dokument",);
                    execute_merge_dokument(dok, matchmod, scraper_id, collector_key, tx, srv)
                        .await?;
                    Ok(matchmod)
                }
                MatchState::Ambiguous(matches) => {
                    let api_ids = sqlx::query_scalar!(
                        "SELECT api_id FROM dokument WHERE id = ANY($1::int4[])",
                        &matches[..]
                    )
                    .fetch_all(&mut **tx)
                    .await?;
                    debug!(api_id = ?dok.api_id, matches = ?matches, "Ambiguous Dokument Match");
                    notify_ambiguous_match(&api_ids, &dok, "execute merge station.dokumente")?;
                    Err(DataValidationError::AmbiguousMatch {
                        message: format!(
                            "Ambiguous document match: Dokument with api_id {:?} had {} matches",
                            dok.api_id,
                            matches.len()
                        ),
                    }
                    .into())
                }
            }
        }
    }
}
