pub mod dokument;
pub mod sitzung;
pub mod vorgang;

use super::KeyIndex;
use crate::Result;
use pazufa_models as models;
use sqlx::PgTransaction;

pub use dokument::{insert_dokument, insert_schlagworte_of_dok};
pub use sitzung::insert_sitzung;
pub use vorgang::{
    insert as insert_vorgang, insert_schlagworte_of_vorgang, insert_station,
    update_scraper_touched_vorgang,
};

pub(crate) async fn insert_or_retrieve_gremium(
    gr: &models::Gremium,
    tx: &mut PgTransaction<'_>,
) -> Result<i32> {
    let gid: Option<i32> = sqlx::query_scalar!(
        "SELECT g.id FROM gremium g, parlament p WHERE
        g.name = $1 AND 
        p.id = g.parl AND p.value = $2
        AND g.wp = $3",
        gr.name,
        gr.parlament.to_string(),
        i32::from(gr.wahlperiode),
    )
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(ogid) = gid {
        return Ok(ogid);
    }

    let id = sqlx::query_scalar!(
        "INSERT INTO gremium(name, parl, wp, link) VALUES 
        ($1, (SELECT id FROM parlament p WHERE p.value = $2), $3, $4) 
        RETURNING gremium.id",
        gr.name,
        gr.parlament.to_string(),
        i32::from(gr.wahlperiode),
        gr.link
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}

pub(crate) async fn insert_or_retrieve_autor(
    at: &models::Autor,
    tx: &mut PgTransaction<'_>,
) -> Result<i32> {
    tracing::trace!("ior_autor: {at:?}");
    let eid = sqlx::query_scalar!(
        "SELECT a.id FROM autor a WHERE
        ((a.person IS NULL          AND $1::text IS NULL) OR a.person = $1) AND
        ((a.organisation IS NULL    AND $2::text IS NULL) OR a.organisation = $2)",
        at.person,
        at.organisation
    )
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(eid) = eid {
        tracing::trace!("Autor found with db id: {eid}");
        return Ok(eid);
    }
    tracing::trace!("Autor not found");

    let id = sqlx::query_scalar!(
        "INSERT INTO autor(person, organisation, lobbyregister, fachgebiet) 
        VALUES ($1, $2, $3, $4) RETURNING autor.id",
        at.person,
        at.organisation,
        at.lobbyregister,
        at.fachgebiet,
    )
    .fetch_one(&mut **tx)
    .await?;
    Ok(id)
}
