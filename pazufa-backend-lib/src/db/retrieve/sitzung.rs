use super::dokument::dokument_by_id;
use crate::api::PaginationResponsePart;
use crate::error::{PazufaError, Result};
use pazufa_models as models;
use pazufa_models::params::{DegradationState, ListOrder};
use std::str::FromStr;
use uuid::Uuid;

/// the crucial part is how to find out which vg are connected to a DRCKS
/// if there exists a station which contains a document mentioned in the top, its vorgang is connected
/// # Errors
/// Can fail due to database errors
pub async fn top_by_id(
    id: i32,
    expand: bool,
    tx: &mut sqlx::PgTransaction<'_>,
) -> Result<models::Top> {
    let scaffold = sqlx::query!("SELECT titel, nummer FROM top WHERE id = $1", id)
        .fetch_one(&mut **tx)
        .await?;
    // ds
    let dokumente = if expand {
        let doks = sqlx::query_scalar!(
            "SELECT d.id
    FROM tops_doks td 
    INNER JOIN dokument d ON td.dok_id = d.id
    WHERE td.top_id = $1
    ORDER BY d.link ASC",
            id
        )
        .fetch_all(&mut **tx)
        .await?;
        let mut final_doks = vec![];
        for d in doks {
            final_doks.push(models::DokumentOrApiId::Dokument(Box::new(
                dokument_by_id(d, &mut *tx).await?,
            )));
        }
        final_doks
    } else {
        sqlx::query!(
            "SELECT d.api_id
    FROM tops_doks td 
    INNER JOIN dokument d ON td.dok_id = d.id
    WHERE td.top_id = $1
    ORDER BY d.link ASC",
            id
        )
        .map(|r| models::DokumentOrApiId::ApiId(r.api_id))
        .fetch_all(&mut **tx)
        .await?
    };

    // vgs
    let vorgang_id = sqlx::query_scalar!(
        "SELECT DISTINCT(v.api_id) FROM station s    -- alle vorgänge von stationen,
INNER JOIN vorgang v ON v.id = s.vg_id
WHERE
EXISTS ( 									-- mit denen mindestens ein dokument assoziiert ist, dass hier auftaucht
	SELECT 1 FROM rel_station_dokument rsd 
	INNER JOIN tops_doks td ON td.dok_id = rsd.dok_id
	WHERE td.top_id = $1 AND rsd.stat_id = s.id
) OR EXISTS(			             		-- mit denen mindestens ein dokument assoziiert ist, dass hier auftaucht
	SELECT 1 FROM rel_station_stln rss
	INNER JOIN tops_doks td ON td.dok_id = rss.dok_id
	WHERE td.top_id = $1 AND rss.stat_id = s.id
)
    ORDER BY api_id ASC",
        id
    )
    .fetch_all(&mut **tx)
    .await?;

    Ok(models::Top {
        nummer: u16::try_from(scaffold.nummer)?,
        titel: scaffold.titel,
        dokumente,
        vorgang_id,
    })
}

/// Fetches database id of a session by api id
/// # Errors
/// Can fail due to database errors
pub async fn sitzung_dbid(
    api_id: Uuid,
    executor: &mut sqlx::PgTransaction<'_>,
) -> Result<Option<i32>> {
    let id = sqlx::query_scalar!("SELECT id FROM sitzung WHERE api_id = $1", api_id)
        .fetch_optional(&mut **executor)
        .await?;
    Ok(id)
}

/// Fetches Sitzung if modified after `if_modified_since`
/// # Errors
/// Can fail due to database errors
pub async fn sitzung_by_id_ims(
    id: i32,
    expand: bool,
    if_mod_since: Option<chrono::DateTime<chrono::Utc>>,
    executor: &mut sqlx::PgTransaction<'_>,
) -> Result<Option<models::Sitzung>> {
    let id: Option<i32> = sqlx::query_scalar!(
        "SELECT id FROM sitzung 
        WHERE 
        $1 = id AND 
        ($2 <= meta_last_modified OR $2 IS NULL)",
        id,
        if_mod_since
    )
    .fetch_optional(&mut **executor)
    .await?;
    if let Some(id) = id {
        Ok(Some(sitzung_by_id(id, expand, executor).await?))
    } else {
        Ok(None)
    }
}

/// Fetches Sitzung by its database id
/// # Errors
/// Can fail due to database errors
pub async fn sitzung_by_id(
    id: i32,
    expand: bool,
    tx: &mut sqlx::PgTransaction<'_>,
) -> Result<models::Sitzung> {
    let scaffold = sqlx::query!(
        "SELECT a.api_id, a.public, a.termin, p.value as plm, a.link as as_link, a.titel, a.nummer,
        g.name as grname, g.wp, g.link as gr_link FROM sitzung a
        INNER JOIN gremium g ON g.id = a.gr_id
        INNER JOIN parlament p ON p.id = g.parl 
        WHERE a.id = $1",
        id
    )
    .fetch_one(&mut **tx)
    .await?;
    // tops
    let topids = sqlx::query_scalar!(
        "SELECT t.id FROM top t WHERE t.sid = $1 ORDER BY titel ASC",
        id
    )
    .fetch_all(&mut **tx)
    .await?;
    let mut tops = vec![];
    for top in &topids {
        tops.push(top_by_id(*top, expand, tx).await?);
    }
    // experten
    let experten = sqlx::query!(
        "SELECT a.* FROM rel_sitzung_experten rae 
        INNER JOIN autor a ON rae.eid = a.id
		WHERE rae.sid = $1
        ORDER BY a.organisation ASC, a.person ASC",
        id
    )
    .map(|r| models::Autor {
        fachgebiet: r.fachgebiet,
        lobbyregister: r.lobbyregister,
        organisation: r.organisation,
        person: r.person,
    })
    .fetch_all(&mut **tx)
    .await?;

    let dokumente = if expand {
        let doks = sqlx::query_scalar!(
            "SELECT d.id FROM rel_sitzung_doks rsd
	        INNER JOIN dokument d ON d.id = rsd.did
	        WHERE rsd.sid = $1
	        ORDER BY d.id ASC",
            id
        )
        .fetch_all(&mut **tx)
        .await?;
        let mut final_doks = vec![];
        for d in doks {
            final_doks.push(models::DokumentOrApiId::Dokument(Box::new(
                dokument_by_id(d, &mut *tx).await?,
            )));
        }
        final_doks
    } else {
        sqlx::query!(
            "SELECT d.api_id FROM rel_sitzung_doks rsd
	        INNER JOIN dokument d ON d.id = rsd.did
	        WHERE rsd.sid = $1
	        ORDER BY d.id ASC",
            id
        )
        .map(|r| models::DokumentOrApiId::ApiId(r.api_id))
        .fetch_all(&mut **tx)
        .await?
    };

    Ok(models::Sitzung {
        api_id: Some(scaffold.api_id),
        touched_by: vec![],
        nummer: u16::try_from(scaffold.nummer)?,
        titel: scaffold.titel,
        public: scaffold.public,
        termin: scaffold.termin,
        gremium: models::Gremium {
            name: scaffold.grname,
            link: scaffold.gr_link,
            wahlperiode: u16::try_from(scaffold.wp)?,
            parlament: models::Parlament::from_str(&scaffold.plm).map_err(|_e| {
                PazufaError::Other {
                    message: format!("Invalid parliament in database: {}", scaffold.plm),
                }
            })?,
        },
        tops,
        link: scaffold.as_link,
        experten,
        dokumente,
    })
}

#[derive(Debug, Default)]
pub struct SitzungFilterParameters {
    pub since: Option<chrono::DateTime<chrono::Utc>>,
    pub until: Option<chrono::DateTime<chrono::Utc>>,
    pub if_mod_since: Option<chrono::DateTime<chrono::Utc>>,
    pub parlament: Option<models::Parlament>,
    pub wp: Option<u16>,
    pub vgid: Option<Uuid>,
    pub gremium_like: Option<String>,
    pub ord: ListOrder,
    pub degraded: DegradationState,
}

/// Fetches Sitzung by a set of parameters
/// # Errors
/// Can fail due to database errors
pub async fn sitzung_by_parameter(
    params: &SitzungFilterParameters,
    page: Option<u32>,
    per_page: Option<u32>,
    expand: bool,
    tx: &mut sqlx::PgTransaction<'_>,
) -> Result<(PaginationResponsePart, Vec<models::Sitzung>)> {
    let deg = match params.degraded {
        DegradationState::Any => None,
        DegradationState::Healthy => Some(false),
        DegradationState::Degraded => Some(true),
    };
    let mut as_list : Vec<i32>= sqlx::query_scalar!(
        "WITH pre_table AS (
        SELECT a.id, meta_last_modified as lastmod, a.termin 
        FROM sitzung a
		INNER JOIN gremium g ON g.id = a.gr_id
		INNER JOIN parlament p ON p.id = g.parl
		WHERE p.value = COALESCE($1, p.value)
		AND g.wp      = COALESCE($2, g.wp)
        AND ($6::text IS NULL OR g.name ILIKE CONCAT('%', $6, '%'))
        AND ($8::boolean IS NULL OR $8 = a.degraded)
        ORDER BY meta_last_modified 
        ),
	vgref AS   (
		SELECT p.id, v.api_id FROM pre_table p
		INNER JOIN top on top.sid = p.id
		INNER JOIN tops_doks ON tops_doks.top_id = top.id
		LEFT JOIN rel_station_dokument rsd ON rsd.dok_id = tops_doks.dok_id
		LEFT JOIN rel_station_stln rss ON rss.dok_id = tops_doks.dok_id
		INNER JOIN station s ON s.id = rsd.stat_id OR s.id = rss.stat_id
		INNER JOIN vorgang v ON s.vg_id = v.id
	)

SELECT id FROM pre_table 
WHERE

($3::timestamptz is NULL OR $3 <= lastmod) AND
($4::timestamptz IS NULL OR $4 <= termin)  AND
($5::timestamptz IS NULL OR $5 >= termin)  AND
($7::uuid IS NULL OR EXISTS (SELECT 1 FROM vgref WHERE pre_table.id = vgref.id AND vgref.api_id = COALESCE($7, vgref.api_id)))

ORDER BY
    pre_table.lastmod ASC, pre_table.id ASC
",
        params.parlament.map(|p| p.to_string()),
        params.wp.map(i32::from),
        params.if_mod_since,
        params.since,
        params.until,
        params.gremium_like,
        params.vgid,
        deg
    )
    .fetch_all(&mut **tx)
    .await?;

    if params.ord == ListOrder::Descending {
        as_list.reverse();
    }
    let prp = PaginationResponsePart::new(u32::try_from(as_list.len())?, page, per_page);
    if let Some(p) = page
        && p > prp.x_page
    {
        return Ok((prp, vec![]));
    }
    if as_list.is_empty() {
        return Ok((prp, vec![]));
    }

    let as_list = as_list.drain(prp.start()..prp.end());
    let mut vector = Vec::with_capacity(as_list.len());
    for id in as_list {
        vector.push(sitzung_by_id(id, expand, tx).await?);
    }

    Ok((prp, vector))
}

#[cfg(test)]
mod test {
    use crate::utils::testing::{TestSetup, generate};

    #[tokio::test]
    async fn sitzung_by_id_respects_expand() -> crate::Result<()> {
        let scenario = TestSetup::new("sitzung_by_id_respects_expand").await;
        let sitzung = generate::default_sitzung();
        let mut tx = scenario.server.sqlx_db.begin().await?;
        let s_id = crate::db::insert::insert_sitzung(
            &sitzung,
            uuid::Uuid::nil(),
            1,
            &mut tx,
            &scenario.server,
        )
        .await?;

        let sitz = super::sitzung_by_id(s_id, false, &mut tx).await?;
        assert!(
            sitz.dokumente
                .iter()
                .all(|d| matches!(*d, pazufa_models::DokumentOrApiId::ApiId(_)))
        );

        assert!(
            sitz.tops
                .iter()
                .flat_map(|top| top.dokumente.iter())
                .all(|d| matches!(*d, pazufa_models::DokumentOrApiId::ApiId(_)))
        );
        let sitz = super::sitzung_by_id(s_id, true, &mut tx).await?;
        assert!(
            sitz.dokumente
                .iter()
                .all(|d| matches!(*d, pazufa_models::DokumentOrApiId::Dokument(_)))
        );
        assert!(
            sitz.tops
                .iter()
                .flat_map(|top| top.dokumente.iter())
                .all(|d| matches!(*d, pazufa_models::DokumentOrApiId::Dokument(_)))
        );

        scenario.teardown().await;
        Ok(())
    }
}
