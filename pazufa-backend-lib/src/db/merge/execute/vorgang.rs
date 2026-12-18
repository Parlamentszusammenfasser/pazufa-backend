use super::super::candidates::station_merge_candidates;
use super::MatchState;
use crate::db::KeyIndex;
use crate::db::insert::{self, insert_or_retrieve_autor, update_scraper_touched_vorgang};
use crate::error::DataValidationError;
use crate::utils::notify::notify_ambiguous_match;
use crate::utils::tracing::{Action, LoggedObject, OBJLOG_TARGET};
use crate::{PazufaServer, Result};
use pazufa_models::enumerations::Sachgebiet;
use pazufa_models::{self as models, Autor, Lobbyregistereintrag, RoundTimestamp, VgIdent};
use tracing::{debug, info};
use uuid::Uuid;

async fn merge_lobbyregister(
    id: i32,
    lobbyreg: &[Lobbyregistereintrag],
    tx: &mut sqlx::PgTransaction<'_>,
) -> Result<()> {
    sqlx::query!("DELETE FROM lobbyregistereintrag WHERE vg_id = $1", id)
        .execute(&mut **tx)
        .await?;

    for l in lobbyreg {
        let aid = insert_or_retrieve_autor(&l.organisation, tx).await?;
        let lrid: i32 = sqlx::query_scalar!(
            "INSERT INTO lobbyregistereintrag(intention, interne_id, organisation, vg_id, link)
            VALUES ($1, $2, $3, $4, $5)
            RETURNING id",
            &l.intention,
            &l.interne_id,
            &aid,
            id,
            &l.link
        )
        .fetch_one(&mut **tx)
        .await?;
        sqlx::query!(
            "INSERT INTO rel_lobbyreg_drucksnr(drucksnr, lob_id) 
            SELECT x, $1 FROM UNNEST($2::text[]) as x(x)",
            lrid,
            &l.betroffene_drucksachen
        )
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}
async fn merge_identificators(
    id: i32,
    ids: &[VgIdent],
    tx: &mut sqlx::PgTransaction<'_>,
) -> Result<()> {
    let (mut ident_list, mut identtyp_list) = (vec![], vec![]);
    for id in ids {
        ident_list.push(id.id.clone());
        identtyp_list.push(id.typ.clone());
    }

    sqlx::query!(
        "INSERT INTO vg_ident_typ(value)
        SELECT * FROM UNNEST($1::text[])
        ON CONFLICT DO NOTHING",
        &identtyp_list[..]
    )
    .execute(&mut **tx)
    .await?;
    sqlx::query!(
        "INSERT INTO rel_vorgang_ident (vg_id, typ, identifikator)
        SELECT $1, vit.id, ident FROM 
        UNNEST($2::text[], $3::text[]) blub(typ_value, ident)
        INNER JOIN vg_ident_typ vit ON vit.value = typ_value
        ON CONFLICT DO NOTHING
        ",
        id,
        &identtyp_list[..],
        &ident_list[..]
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn merge_links(id: i32, links: &[String], tx: &mut sqlx::PgTransaction<'_>) -> Result<()> {
    sqlx::query!(
        "INSERT INTO rel_vorgang_links (vg_id, link)
        SELECT $1, blub FROM UNNEST($2::text[]) as blub
        ON CONFLICT DO NOTHING",
        id,
        &links[..]
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}
async fn merge_initiators(
    id: i32,
    initiatoren: &[Autor],
    tx: &mut sqlx::PgTransaction<'_>,
) -> Result<()> {
    let mut aids = vec![];
    for a in initiatoren {
        aids.push(insert_or_retrieve_autor(a, tx).await?);
    }
    sqlx::query!(
        "INSERT INTO rel_vorgang_init (vg_id, in_id)
        SELECT $1, blub FROM UNNEST($2::int4[]) as blub
        ON CONFLICT DO NOTHING",
        id,
        &aids[..]
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn merge_sachgebiete(
    id: i32,
    sachgebiete: &[Sachgebiet],
    tx: &mut sqlx::PgTransaction<'_>,
) -> Result<()> {
    let sg: Vec<_> = sachgebiete.iter().copied().map(i32::from).collect();
    sqlx::query!(
        "INSERT INTO vg_sachgebiete (vg_id, sg_id) 
        SELECT $1, id FROM sachgebiet
        WHERE value = ANY($2::int4[])
        ON CONFLICT DO NOTHING
        ",
        id,
        &sg[..]
    )
    .execute(&mut **tx)
    .await?;
    Ok(())
}

pub(crate) async fn execute_merge_vorgang(
    model: &models::Vorgang,
    candidate: i32,
    scraper_id: Uuid,
    collector_key: KeyIndex,
    tx: &mut sqlx::PgTransaction<'_>,
    srv: &PazufaServer,
) -> Result<()> {
    let db_id = candidate;
    let obj = "Vorgang";
    let vapi = model.api_id;
    let original_state = crate::db::retrieve::vorgang_by_id(candidate, true, &mut *tx).await?;
    // master insert
    sqlx::query!(
        "UPDATE vorgang SET
            titel = $1, kurztitel = $2,
            verfaend = $3, wahlperiode = $4,
            typ = (SELECT id FROM vorgangstyp WHERE value = $5),
            ressort = (SELECT id FROM ressort WHERE value = $6)
        WHERE vorgang.id = $7",
        model.titel,
        model.kurztitel,
        model.verfassungsaendernd,
        i32::from(model.wahlperiode),
        srv.guard_ts(&model.typ, vapi, obj),
        model.ressort.map(|x| x.to_string()),
        db_id
    )
    .execute(&mut **tx)
    .await?;
    // sachgebiete
    merge_sachgebiete(db_id, &model.sachgebiete, tx).await?;
    // initiatoren / initpersonen::UNION
    merge_initiators(db_id, &model.initiatoren, tx).await?;
    // links
    merge_links(db_id, &model.links, tx).await?;

    // schlagworte
    insert::vorgang::insert_schlagworte_of_vorgang(db_id, &model.schlagworte, tx).await?;

    // identifikatoren
    merge_identificators(db_id, &model.ids, tx).await?;
    // merge Zusammenfassungen as insert
    crate::db::insert::vorgang::insert_zusammenf_for_vorgang(db_id, &model.zusammenfassung, tx)
        .await?;

    // lobbyregistereinträge are just replaced as-is, no merging
    merge_lobbyregister(db_id, &model.lobbyregister, tx).await?;

    for stat in &model.stationen {
        match station_merge_candidates(stat, db_id, tx, srv).await? {
            MatchState::NoMatch => {
                insert::insert_station(stat, db_id, scraper_id, collector_key, tx, srv).await?;
            }
            MatchState::ExactlyOne(statid) => {
                debug!(api_id = ?stat.api_id, db_id = statid, "Unique Match, merging...");
                super::execute_merge_station(stat, statid, scraper_id, collector_key, tx, srv)
                    .await?;
            }
            MatchState::Ambiguous(matches) => {
                let mids = sqlx::query_scalar!(
                    "SELECT api_id FROM station WHERE id = ANY($1::int4[]);",
                    &matches[..]
                )
                .fetch_all(&mut **tx)
                .await?;
                debug!(api_id = ?stat.api_id, matches = ?matches, "Ambiguous Station Match");
                notify_ambiguous_match(&mids, stat, "exec_merge_vorgang: station matching")?;
                return Err(DataValidationError::AmbiguousMatch {
                    message: format!(
                        "Ambiguous Station match: Station with api_id {:?} had {} matches",
                        stat.api_id,
                        matches.len()
                    ),
                }
                .into());
            }
        }
    }
    update_scraper_touched_vorgang(
        db_id,
        srv.config.per_object_scraper_log_size,
        collector_key,
        scraper_id,
        tx,
    )
    .await?;

    // validation and updating
    let merged_state = crate::db::retrieve::vorgang_by_id(candidate, true, &mut *tx).await?;
    #[cfg(feature = "track-validation")]
    srv.tracks.validate(&merged_state)?;

    let merged_apiid = merged_state.api_id;
    if original_state.into_rounded() != merged_state.into_rounded() {
        debug!(input = %model.api_id,existing = %merged_apiid, "Vorgang was changed; updating meta_last_modified");
        sqlx::query!(
            "UPDATE vorgang SET meta_last_modified = NOW() WHERE id = $1",
            db_id
        )
        .execute(&mut **tx)
        .await?;
    }

    info!(
    target: OBJLOG_TARGET,
    action = %Action::Update,
    object = %LoggedObject::Vorgang,
    api_id_in = %model.api_id,
    api_id_db = %merged_apiid,
    scraper_id = %scraper_id
    );
    Ok(())
}
