use crate::db::KeyIndex;
use crate::db::insert;
use crate::utils::tracing::{Action, LoggedObject, OBJLOG_TARGET};
use crate::{PazufaServer, Result};
use pazufa_models as models;
use tracing::info;
use uuid::Uuid;

pub(crate) async fn execute_merge_station(
    model: &models::Station,
    candidate: i32,
    scraper_id: Uuid,
    collector_key: KeyIndex,
    tx: &mut sqlx::PgTransaction<'_>,
    srv: &PazufaServer,
) -> Result<()> {
    let db_id = candidate;
    let sapi: uuid::Uuid = sqlx::query_scalar!("SELECT api_id FROM station WHERE id = $1", db_id)
        .fetch_one(&mut **tx)
        .await?;
    let vg_id: i32 = sqlx::query_scalar!("SELECT vg_id FROM station WHERE id = $1", db_id)
        .fetch_one(&mut **tx)
        .await?;
    // pre-master updates
    let gr_id = insert::insert_or_retrieve_gremium(&model.gremium, tx).await?;
    // master update
    sqlx::query!(
        "UPDATE station SET 
        gr_id = COALESCE($2, gr_id),
        typ = (SELECT id FROM stationstyp WHERE value = $3),
        titel = COALESCE($4, titel),
        zp_start = $5, zp_modifiziert = COALESCE($6, NOW()),
        trojanergefahr = COALESCE($7, trojanergefahr),
        link = COALESCE($8, link),
        gremium_isff = $9
        WHERE station.id = $1",
        db_id,
        gr_id,
        srv.guard_ts(&model.typ, sapi, "merge station"),
        model.titel,
        model.zp_start,
        model.zp_modifiziert,
        model.trojanergefahr.map(|x| i32::from(x)),
        model.link,
        model.gremium_federf
    )
    .execute(&mut **tx)
    .await?;

    // links::UNION
    sqlx::query!(
        "INSERT INTO rel_station_link(stat_id, link)
        SELECT $1, blub FROM UNNEST($2::text[]) as blub
        ON CONFLICT DO NOTHING",
        db_id,
        &model.additional_links[..]
    )
    .execute(&mut **tx)
    .await?;

    // schlagworte::UNION
    insert::insert_schlagworte_of_vorgang(vg_id, &model.schlagworte, tx).await?;

    // dokumente::UNION
    merge_doks_and_stln(
        db_id,
        scraper_id,
        collector_key,
        &model.dokumente,
        &model.stellungnahmen,
        tx,
        srv,
    )
    .await?;

    update_scraper_touched_station(db_id, scraper_id, collector_key, tx, srv).await?;
    info!(
    target: OBJLOG_TARGET,
    action = %Action::Update,
    object = %LoggedObject::Station,
    api_id_in = ?model.api_id,
    api_id_db = %sapi,
    scraper_id = %scraper_id
    );
    Ok(())
}

async fn merge_doks_and_stln(
    id: i32,
    scraper_id: Uuid,
    collector_key: KeyIndex,
    doks: &[models::DokumentOrApiId],
    stln: &[models::DokumentOrApiId],
    tx: &mut sqlx::PgTransaction<'_>,
    srv: &PazufaServer,
) -> Result<()> {
    let mut insert_ids = vec![];

    for dok in doks {
        // Performs a merge on documents, bc we cannot be sure that documents do not belong to more
        // than one Vorgang.
        // If a document is merged into an existing one instead of being freshly inserted, the db_id
        // of the existing one is returned. ON CONFLICT DO NOTHING below skips adding these as
        // duplicate rows
        insert_ids.push(super::insert_or_merge_dok(dok, scraper_id, collector_key, tx, srv).await?);
    }
    sqlx::query!(
        "INSERT INTO rel_station_dokument(stat_id, dok_id) 
        SELECT $1, did FROM UNNEST($2::int4[]) as did
        ON CONFLICT DO NOTHING",
        id,
        &insert_ids[..]
    )
    .execute(&mut **tx)
    .await?;

    // stellungnahmen
    let mut insert_ids = vec![];
    for stln in stln {
        // Performs a merge on documents, bc we cannot be sure that documents do not belong to more
        // than one Vorgang.
        // If a document is merged into an existing one instead of being freshly inserted, the db_id
        // of the existing one is returned. ON CONFLICT DO NOTHING below skips adding these as
        // duplicate rows
        insert_ids
            .push(super::insert_or_merge_dok(stln, scraper_id, collector_key, tx, srv).await?);
    }

    sqlx::query!(
        "INSERT INTO rel_station_stln(stat_id, dok_id) 
            SELECT $1, did FROM UNNEST($2::int4[]) as did
            ON CONFLICT DO NOTHING",
        id,
        &insert_ids[..]
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn update_scraper_touched_station(
    id: i32,
    scraper_id: Uuid,
    collector_key: KeyIndex,
    tx: &mut sqlx::PgTransaction<'_>,
    srv: &PazufaServer,
) -> Result<()> {
    sqlx::query!(
        "INSERT INTO scraper_touched_station(stat_id, collector_key, scraper) 
        VALUES ($1, $2, $3) ON CONFLICT(stat_id, scraper) DO UPDATE SET time_stamp=NOW()",
        id,
        collector_key,
        scraper_id
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "WITH ranked_objects AS (
        SELECT stat_id, scraper, 
        ROW_NUMBER() OVER (
            PARTITION BY stat_id
            ORDER BY time_stamp DESC
        ) AS rn 
        FROM scraper_touched_station
        )
        DELETE FROM scraper_touched_station st
        USING ranked_objects ro
        WHERE st.stat_id=ro.stat_id AND
        st.scraper=ro.scraper AND
        ro.rn > $1",
        i64::from(srv.config.per_object_scraper_log_size)
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
