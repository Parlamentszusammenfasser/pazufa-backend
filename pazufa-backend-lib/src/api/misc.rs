use super::PaginationResponsePart;
use crate::api::{GetSingleResponse, ListingGetResponse};
use crate::db::retrieve;
use crate::{PazufaError, PazufaServer, Result};
use pazufa_models as models;
use pazufa_models::enumerations::DokumentFormat;
use pazufa_models::params::{self, ListOrder, ListingQueryParams};
use sqlx::Row;
use sqlx::SqlSafeStr;
use std::collections::BTreeMap;
use std::str::FromStr;
use tracing::{debug, instrument};

/// GETs all Dokument Objects given the filtering parameters
/// # Errors
/// Can fail due to database errors or Pagination errors
pub async fn dokumente_get_by_params(
    server: &PazufaServer,
    _format: DokumentFormat,
    lp: ListingQueryParams,
    ims: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<ListingGetResponse<models::Dokument>> {
    let mut tx = server.sqlx_db.begin().await?;

    let (prp, doks) = retrieve::get_dokument_by_parameter(
        retrieve::DokumentRetrivalParameters {
            page: lp.page,
            per_page: lp.per_page,
            since: lp.since,
            until: lp.until,
            if_mod_since: ims,
            order: lp.order,
        },
        &mut tx,
    )
    .await?;

    if doks.is_empty() {
        return Ok(ListingGetResponse::NoContent);
    }
    if let Some(p) = lp.page
        && p > prp.x_page
    {
        return Ok(ListingGetResponse::NoContent);
    }

    Ok(ListingGetResponse::Success {
        body: doks,
        prp,
        path_prefix: "/api/v2/dokumente",
    })
}

/// GETs all Authors given the filtering parameters
/// # Errors
/// Can fail due to database errors or Pagination errors
#[instrument(skip_all, fields(query=?filters))]
pub async fn autoren_get(
    server: &PazufaServer,
    filters: &params::AutorenQueryFilters,
    paginate: &params::PaginationQueryParams,
) -> Result<ListingGetResponse<models::Autor>> {
    let mut tx = server.sqlx_db.begin().await?;
    let result = sqlx::query_scalar!(
        "SELECT a.id FROM autor a WHERE
            ($1::text IS NULL AND person IS NULL OR person ILIKE CONCAT('%',$1,'%')) AND
            organisation ILIKE CONCAT('%',$2::text,'%') AND
            ($3::text IS NULL AND fachgebiet IS NULL OR fachgebiet ILIKE CONCAT('%', $3, '%'))
            ORDER BY
            CASE WHEN     $4 THEN id END DESC,
            CASE WHEN NOT $4 THEN id END ASC
        ",
        filters.person,
        filters.org,
        filters.fach,
        paginate.order == ListOrder::Descending
    )
    .fetch_all(&mut *tx)
    .await?;

    let prp = PaginationResponsePart::new(
        u32::try_from(result.len())?,
        paginate.page,
        paginate.per_page,
    );
    if let Some(p) = paginate.page
        && p > prp.x_page
    {
        return Ok(ListingGetResponse::NoContent);
    }
    if result.is_empty() {
        return Ok(ListingGetResponse::NoContent);
    }
    let result = &result[prp.start()..prp.end()];
    let output = sqlx::query!(
        "SELECT * FROM autor WHERE id = ANY($1::int4[])
            ORDER BY
            CASE WHEN     $2 THEN id END DESC,
            CASE WHEN NOT $2 THEN id END ASC
        ",
        &result[..],
        paginate.order == ListOrder::Descending
    )
    .map(|r| models::Autor {
        fachgebiet: r.fachgebiet,
        lobbyregister: r.lobbyregister,
        organisation: r.organisation,
        person: r.person,
    })
    .fetch_all(&mut *tx)
    .await?;

    tx.commit().await?;

    if output.is_empty() {
        debug!("No matching Authors found");
        return Ok(ListingGetResponse::NoContent);
    }
    return Ok(ListingGetResponse::Success {
        body: output,
        prp,
        path_prefix: "/api/v2/autoren",
    });
}

/// GETs all Gremien given the filtering parameters
/// # Errors
/// Can fail due to database errors or Pagination errors
#[instrument(skip_all, fields(query=?filters))]
pub async fn gremien_get(
    server: &PazufaServer,
    filters: &params::GremienQueryFilters,
    paginate: &params::PaginationQueryParams,
) -> Result<ListingGetResponse<models::Gremium>> {
    let mut tx = server.sqlx_db.begin().await?;
    let mut result = sqlx::query_scalar!(
        "SELECT g.id FROM gremium g
            INNER JOIN parlament p ON p.id = g.parl 
            WHERE p.value = COALESCE($1, p.value) AND
            g.wp = COALESCE($2, g.wp) AND
            ($3::text IS NULL OR g.name ILIKE CONCAT('%',$3,'%'))
            ORDER BY
            CASE WHEN     $4 THEN g.id END DESC,
            CASE WHEN NOT $4 THEN g.id END ASC
            ",
        filters.p.map(|x| x.to_string()),
        filters.wp.map(i32::from),
        filters.gr,
        paginate.order == ListOrder::Descending
    )
    .fetch_all(&mut *tx)
    .await?;
    if result.is_empty() {
        debug!("No matching Gremium found");
        return Ok(ListingGetResponse::NoContent);
    }
    let prp = PaginationResponsePart::new(
        u32::try_from(result.len())?,
        paginate.page,
        paginate.per_page,
    );
    if let Some(p) = paginate.page
        && p > prp.x_page
    {
        return Ok(ListingGetResponse::NoContent);
    }
    if result.is_empty() {
        return Ok(ListingGetResponse::NoContent);
    }
    let selected_ids: Vec<i32> = result.drain(prp.start()..prp.end()).collect();
    let result = sqlx::query!(
        "SELECT g.link, g.name, g.wp, p.value as parl FROM gremium g
            INNER JOIN parlament p ON p.id = g.parl
            WHERE g.id = ANY($1::int4[])
            ORDER BY
            CASE WHEN     $2 THEN g.id END DESC,
            CASE WHEN NOT $2 THEN g.id END ASC
            ",
        &selected_ids[..],
        paginate.order == ListOrder::Descending
    )
    .fetch_all(&mut *tx)
    .await?
    .into_iter()
    .map(|r| {
        Ok(models::Gremium {
            link: r.link,
            name: r.name,
            parlament: models::Parlament::from_str(&r.parl)
                .map_err(|e| PazufaError::Other { message: e })?,
            wahlperiode: u16::try_from(r.wp)?,
        })
    })
    .collect::<Result<Vec<_>>>()?;
    Ok(ListingGetResponse::Success {
        body: result,
        prp,
        path_prefix: "/api/v2/gremien",
    })
}

/// GETs all Enumeration entries given the filtering parameters and the name of the enumeration
/// # Errors
/// Can fail due to database errors or Pagination errors
#[instrument(skip_all, fields(enum=%path_params.name, contains=?filters.contains, page=?paginate.page, per_page=?paginate.per_page))]
pub async fn enum_get(
    server: &PazufaServer,
    path_params: &params::EnumPathParams,
    filters: &params::EnumQueryFilters,
    paginate: &params::PaginationQueryParams,
) -> Result<ListingGetResponse<String>> {
    let contains = filters.contains.as_ref().map_or_else(String::new, |x| {
        if path_params.name == models::EnumerationNames::Parlamente {
            x.to_uppercase()
        } else {
            x.to_lowercase()
        }
    });
    let mut tx = server.sqlx_db.begin().await?;
    let enum_tables: BTreeMap<models::EnumerationNames, &str> = FromIterator::from_iter(
        vec![
            (models::EnumerationNames::Schlagworte, "schlagwort"),
            (models::EnumerationNames::Stationstypen, "stationstyp"),
            (models::EnumerationNames::Parlamente, "parlament"),
            (models::EnumerationNames::Vorgangstypen, "vorgangstyp"),
            (models::EnumerationNames::Dokumententypen, "dokumententyp"),
            (models::EnumerationNames::Vgidtypen, "vg_ident_typ"),
        ]
        .drain(..),
    );
    #[allow(
        clippy::disallowed_methods,
        reason = "Sqlx does not support dynamic table names for compile time checks."
    )]
    let mut filtered_ids = sqlx::query(
        sqlx::AssertSqlSafe(format!(
            "SELECT v.id FROM {} v WHERE v.value ILIKE CONCAT('%',$1::text,'%')
            ORDER BY 
            CASE WHEN     $2 THEN v.id END DESC,
            CASE WHEN NOT $2 THEN v.id END ASC
            ",
            enum_tables[&path_params.name]
        ))
        .into_sql_str(),
    )
    .bind(contains)
    .bind(ListOrder::Descending == paginate.order)
    .map(|r| r.get(0))
    .fetch_all(&mut *tx)
    .await?;

    let prp = PaginationResponsePart::new(
        u32::try_from(filtered_ids.len())?,
        paginate.page,
        paginate.per_page,
    );
    if let Some(p) = paginate.page
        && p > prp.x_page
    {
        return Ok(ListingGetResponse::NoContent);
    }
    if filtered_ids.is_empty() {
        debug!("No matching Enumeration entry found");
        return Ok(ListingGetResponse::NoContent);
    }
    let select_few: Vec<i32> = filtered_ids.drain(prp.start()..prp.end()).collect();
    #[allow(
        clippy::disallowed_methods,
        reason = "Sqlx does not support dynamic table names for compile time checks."
    )]
    let values: Vec<String> = sqlx::query(
        sqlx::AssertSqlSafe(format!(
            "SELECT v.value FROM {} v WHERE v.id = ANY($1::int4[]) 
            ORDER BY
            CASE WHEN     $2 THEN v.id END DESC,
            CASE WHEN NOT $2 THEN v.id END ASC
            ",
            enum_tables[&path_params.name],
        ))
        .into_sql_str(),
    )
    .bind::<_>(select_few)
    .bind::<_>(paginate.order == ListOrder::Descending)
    .map(|r| r.get(0))
    .fetch_all(&mut *tx)
    .await?;
    return Ok(ListingGetResponse::Success {
        body: values,
        prp,
        path_prefix: match path_params.name {
            models::EnumerationNames::Schlagworte => "/api/v2/enumeration/schlagwort",
            models::EnumerationNames::Stationstypen => "/api/v2/enumeration/stationstyp",
            models::EnumerationNames::Parlamente => "/api/v2/enumeration/parlament",
            models::EnumerationNames::Vorgangstypen => "/api/v2/enumeration/vorgangstyp",
            models::EnumerationNames::Dokumententypen => "/api/v2/enumeration/dokumententyp",
            models::EnumerationNames::Vgidtypen => "/api/v2/enumeration/vg_ident_typ",
        },
    });
}

/// Retrieves a specific Document by it's api id
/// # Errors
/// Can fail due to database errors
#[instrument(skip_all, fields(dok=%path_params.api_id))]
pub async fn dokument_get_by_id(
    server: &PazufaServer,
    header_params: &params::IfModSince,
    path_params: &params::ApiIdPathParam,
) -> Result<GetSingleResponse<models::Dokument>> {
    let mut tx = server.sqlx_db.begin().await?;
    let Some(dbid) = retrieve::dokument_dbid(path_params.api_id, &mut tx).await? else {
        debug!("Not Found");
        return Ok(GetSingleResponse::NotFound);
    };
    let Some(result) =
        retrieve::dokument_by_id_ims(dbid, header_params.if_modified_since, &mut tx).await?
    else {
        debug!("Not Modified");
        return Ok(GetSingleResponse::NotMod);
    };
    tx.commit().await?;
    return Ok(GetSingleResponse::Success(Box::new(result)));
}

#[cfg(test)]
mod test_unauthorisiert {
    use crate::PazufaServer;
    use crate::api::ListingGetResponse;
    use crate::api::vorgang as libvg;
    use crate::utils::testing::{TestSetup, generate};
    use pazufa_models as models;
    use pazufa_models::dokument::{
        DokumentHash, HashWrapper, ZusammenfassungWrapper, Zusammenfassungstupel,
    };
    use pazufa_models::enumerations::{HashStrategy, Mime};
    use pazufa_models::params;
    use uuid::uuid;

    /// Collects the api ids of all pages of a `dokumente_get_by_params` call with the given order.
    async fn dokument_ids_all_pages(
        server: &crate::PazufaServer,
        order: params::ListOrder,
        per_page: u32,
    ) -> Vec<Vec<uuid::Uuid>> {
        let mut pages = vec![];
        for page in 1.. {
            let response = super::dokumente_get_by_params(
                server,
                models::enumerations::DokumentFormat::Pazufa,
                params::ListingQueryParams {
                    page: Some(page),
                    per_page: Some(per_page),
                    order,
                    ..Default::default()
                },
                None,
            )
            .await
            .expect("Failed to get Dokument listing");
            let ListingGetResponse::Success { body, prp, .. } = response else {
                panic!("Expected success on page {page}, got {response:?}");
            };
            pages.push(
                body.iter()
                    .map(|d| d.api_id.expect("Dokument without api_id"))
                    .collect(),
            );
            if page >= prp.x_total_pages {
                break;
            }
        }
        pages
    }
    async fn get_all_authors(srv: &PazufaServer) -> ListingGetResponse<models::Autor> {
        super::autoren_get(
            srv,
            &params::AutorenQueryFilters::default(),
            &params::PaginationQueryParams::default(),
        )
        .await
        .expect("Failed to get all Autors on Page 1")
    }
    async fn get_all_gremien(srv: &PazufaServer) -> ListingGetResponse<models::Gremium> {
        super::gremien_get(
            srv,
            &params::GremienQueryFilters::default(),
            &params::PaginationQueryParams::default(),
        )
        .await
        .expect("Failed to get all Gremien on Page 1")
    }

    #[tokio::test]
    async fn dokumente_get_order() {
        let scenario = TestSetup::new("dokumente_get_order").await;
        let server = &scenario.server;
        // one Vorgang (and thus one transaction) per Dokument, so modification times differ
        let mut inserted = vec![];
        for n in 1..=3 {
            let vg = generate::distinct_vorgang(n);
            let models::DokumentOrApiId::Dokument(dok) = &vg.stationen[0].dokumente[0] else {
                unreachable!("distinct_vorgang contains a full Dokument")
            };
            inserted.push(dok.api_id.expect("Dokument with api_id"));
            libvg::vorgang_put(server, 1, &params::XScraperId(vg.api_id), &vg)
                .await
                .expect("Failed to create Vorgang.");
        }
        let reversed: Vec<_> = inserted.iter().rev().copied().collect();

        let default = dokument_ids_all_pages(server, params::ListOrder::default(), 32).await;
        assert_eq!(default, vec![inserted.clone()]);
        let desc = dokument_ids_all_pages(server, params::ListOrder::Descending, 32).await;
        assert_eq!(desc, vec![reversed.clone()]);

        // ordering applies to the whole result set, not to each page
        let asc = dokument_ids_all_pages(server, params::ListOrder::Ascending, 2).await;
        assert_eq!(asc, vec![inserted[..2].to_vec(), inserted[2..].to_vec()]);
        let desc = dokument_ids_all_pages(server, params::ListOrder::Descending, 2).await;
        assert_eq!(desc, vec![reversed[..2].to_vec(), reversed[2..].to_vec()]);

        scenario.teardown().await;
    }

    #[tokio::test]
    async fn autoren_get_nocontent_on_page_overflow() {
        let scenario = TestSetup::new("autoren_get_nocontent_page_overflow").await;
        let vorgang = generate::default_vorgang();
        libvg::vorgang_id_put(
            &scenario.server,
            1,
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            &vorgang,
        )
        .await
        .expect("Failed to create Vorgang.");
        let result = super::autoren_get(
            &scenario.server,
            &params::AutorenQueryFilters::default(),
            &params::PaginationQueryParams {
                page: Some(500),
                ..Default::default()
            },
        )
        .await
        .expect("Failed to get Data");
        assert!(
            matches!(result, ListingGetResponse::NoContent),
            "Expected to find no entries"
        );
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn autor_get_nocontent() {
        let scenario = TestSetup::new("autor_get_nocontent").await;
        let r = get_all_authors(&scenario.server).await;
        assert!(matches!(r, ListingGetResponse::NoContent));
        scenario.teardown().await;
    }

    #[tokio::test]
    async fn autor_get_success() {
        let scenario = TestSetup::new("autor_get_success").await;

        let vorgang = generate::default_vorgang();
        libvg::vorgang_id_put(
            &scenario.server,
            1,
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            &vorgang,
        )
        .await
        .expect("Failed to create Autor.");

        let r = get_all_authors(&scenario.server).await;
        assert!(
            matches!( &r,
                ListingGetResponse::Success { body, .. } if !body.is_empty()),
            "Body is empty, expected some object"
        );
        scenario.teardown().await;
    }

    #[tokio::test]
    async fn gremien_get_nocontent_on_page_overflow() {
        let scenario = TestSetup::new("gremien_get_nocontent_page_overflow").await;
        let vorgang = generate::default_vorgang();
        libvg::vorgang_id_put(
            &scenario.server,
            1,
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            &vorgang,
        )
        .await
        .expect("Failed to create Vorgang.");
        let result = super::gremien_get(
            &scenario.server,
            &params::GremienQueryFilters::default(),
            &params::PaginationQueryParams {
                page: Some(500),
                ..Default::default()
            },
        )
        .await
        .expect("Failed to get Data");
        assert!(
            matches!(result, ListingGetResponse::NoContent),
            "Expected to find no entries"
        );
        scenario.teardown().await;
    }

    #[tokio::test]
    async fn gremien_get_nocontent() {
        let scenario = TestSetup::new("test_gremien_get_nocontent").await;
        let r = get_all_gremien(&scenario.server).await;
        assert!(
            matches!(r, ListingGetResponse::NoContent),
            "Expected to find no entries"
        );
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn gremium_get_success() {
        let scenario = TestSetup::new("test_gremium_get_success").await;
        let vorgang = generate::default_vorgang();
        let dft_gremium = generate::default_gremium();
        libvg::vorgang_id_put(
            &scenario.server,
            1,
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            &vorgang,
        )
        .await
        .expect("Failed to create Vorgang.");

        let result = get_all_gremien(&scenario.server).await;

        assert!(
            matches!(&result, ListingGetResponse::Success { body, prp,  .. }
                if body.len() == 1 && body.contains(&generate::default_gremium())
                    && prp.x_page == 1 && prp.x_total_count == 1 && prp.x_total_pages == 1)
        );

        let result = super::gremien_get(
            &scenario.server,
            &params::GremienQueryFilters {
                gr: Some("Inneres".to_string()),
                ..Default::default()
            },
            &params::PaginationQueryParams::default(),
        )
        .await;
        assert!(
            matches!(&result, Ok(ListingGetResponse::Success { body, prp,  .. })
                if body.len() == 1 && body.contains(&generate::default_gremium())
                    && prp.x_page == 1 && prp.x_total_count == 1 && prp.x_total_pages == 1)
        );

        let result = super::gremien_get(
            &scenario.server,
            &params::GremienQueryFilters {
                p: Some(dft_gremium.parlament),
                ..Default::default()
            },
            &params::PaginationQueryParams::default(),
        )
        .await;
        assert!(
            matches!(&result, Ok(ListingGetResponse::Success { body, prp,  .. })
                if body.len() == 1 && body.contains(&generate::default_gremium())
                    && prp.x_page == 1 && prp.x_total_count == 1 && prp.x_total_pages == 1)
        );

        let result = super::gremien_get(
            &scenario.server,
            &params::GremienQueryFilters {
                wp: Some(20),
                ..Default::default()
            },
            &params::PaginationQueryParams::default(),
        )
        .await;
        assert!(
            matches!(&result, Ok(ListingGetResponse::Success { body, prp,  .. })
                if body.len() == 1 && body.contains(&generate::default_gremium())
                    && prp.x_page == 1 && prp.x_total_count == 1 && prp.x_total_pages == 1)
        );

        let result = super::gremien_get(
            &scenario.server,
            &params::GremienQueryFilters {
                p: Some(models::Parlament::Be),
                ..Default::default()
            },
            &params::PaginationQueryParams::default(),
        )
        .await;
        assert!(
            matches!(&result, Ok(ListingGetResponse::NoContent)),
            "Expected to find no entries"
        );
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn enums_get_nocontent_on_page_overflow() {
        let scenario = TestSetup::new("enums_get_nocontent_page_overflow").await;
        let vorgang = generate::default_vorgang();
        libvg::vorgang_id_put(
            &scenario.server,
            1,
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            &vorgang,
        )
        .await
        .expect("Failed to create Vorgang.");
        let result = super::enum_get(
            &scenario.server,
            &params::EnumPathParams {
                name: models::EnumerationNames::Parlamente,
            },
            &params::EnumQueryFilters::default(),
            &params::PaginationQueryParams {
                page: Some(500),
                ..Default::default()
            },
        )
        .await
        .expect("Failed to get Data");
        assert!(
            matches!(result, ListingGetResponse::NoContent),
            "Expected to find no entries"
        );
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn enum_get_nocontent() {
        let scenario = TestSetup::new("test_enum_get_nocontent").await;
        let test_parameters = vec![
            models::EnumerationNames::Parlamente,
            models::EnumerationNames::Dokumententypen,
            models::EnumerationNames::Vgidtypen,
            models::EnumerationNames::Vorgangstypen,
            models::EnumerationNames::Stationstypen,
            models::EnumerationNames::Schlagworte,
        ];
        for tp in test_parameters {
            let result = super::enum_get(
                &scenario.server,
                &params::EnumPathParams { name: tp },
                &params::EnumQueryFilters {
                    contains: Some("apfelsaftcocktail".to_string()), // hoffentlich kommt niemand auf die depperte idee apfelsaftcocktail-Gesetzgebung zu machen
                },
                &params::PaginationQueryParams::default(),
            )
            .await;
            assert!(
                matches!(&result, Ok(ListingGetResponse::NoContent)),
                "Expected to find no entries, got {result:?} instead"
            );
        }
        scenario.teardown().await;
    }

    #[tokio::test]
    async fn enum_get_success() {
        let scenario = TestSetup::new("test_enum_get_success").await;
        let test_cases_one = vec![
            (models::EnumerationNames::Vorgangstypen, "einspruch"),
            (models::EnumerationNames::Vgidtypen, "initdrucks"),
            (models::EnumerationNames::Dokumententypen, "entwurf"),
            (models::EnumerationNames::Stationstypen, "blt"),
            (models::EnumerationNames::Schlagworte, "schuppe"),
            (models::EnumerationNames::Parlamente, "B"),
        ];
        let vorgang = generate::default_vorgang();
        libvg::vorgang_id_put(
            &scenario.server,
            1,
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            &vorgang,
        )
        .await
        .expect("Failed to create Vorgang.");

        for (name, mtch) in test_cases_one {
            let result = super::enum_get(
                &scenario.server,
                &params::EnumPathParams { name },
                &params::EnumQueryFilters {
                    contains: Some(mtch.to_string()),
                },
                &params::PaginationQueryParams::default(),
            )
            .await;
            assert!(
                matches!(&result, Ok(ListingGetResponse::Success { body, .. }) if !body.is_empty() ),
                "Expected to get success, got {result:?} instead with test case `{name}` / `{mtch}`"
            );
        }
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn dokumente_get_success_new_members() {
        let scenario = TestSetup::new("test_dokumente_get_success_new_members").await;
        let api_id = uuid!("06836a6d-30e6-4200-b968-ca362af92d2e");
        let vorgang = models::Vorgang {
            stationen: vec![models::Station {
                dokumente: vec![models::DokumentOrApiId::Dokument(Box::new(
                    models::Dokument {
                        api_id: Some(api_id),
                        hash: HashWrapper::Future(vec![
                            DokumentHash {
                                mime: Mime::ApplicationPdf,
                                value: "469527345692734698276459726439587234857284756".to_owned(),
                                strategy: HashStrategy::Sha1Bytes,
                            },
                            DokumentHash {
                                mime: Mime::TextHtml,
                                value: "4695273456927346982764597264395872348572847ffe".to_owned(),
                                strategy: HashStrategy::Sha256Text,
                            },
                            DokumentHash {
                                mime: Mime::ApplicationPdf,
                                value: "4695273456927346912764597264395872348572847ffe".to_owned(),
                                strategy: HashStrategy::Sha256Bytes,
                            },
                        ]),
                        zusammenfassung: Some(ZusammenfassungWrapper::Future(vec![
                            Zusammenfassungstupel {
                                typ: "full".to_owned(),
                                inhalt: "something something content creation".to_owned(),
                            },
                        ])),
                        ..generate::default_dokument()
                    },
                ))],
                ..generate::default_station()
            }],
            ..generate::default_vorgang()
        };
        let _insert = libvg::vorgang_id_put(
            &scenario.server,
            1,
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            &vorgang,
        )
        .await
        .expect("Failed to create Vorgang.");
        let dokument = super::dokument_get_by_id(
            &scenario.server,
            &params::IfModSince::default(),
            &params::ApiIdPathParam { api_id },
        )
        .await;

        let dokument2 = super::dokument_get_by_id(
            &scenario.server,
            &params::IfModSince::default(),
            &params::ApiIdPathParam { api_id },
        )
        .await;
        assert!(
            matches!(dokument,
            Ok(crate::api::GetSingleResponse::Success(d))
                if
                matches!(d.hash, HashWrapper::Future(ref hv)
                    if hv.len() == 3 && hv.contains(&DokumentHash {
                            mime: Mime::ApplicationPdf,
                            value: "469527345692734698276459726439587234857284756".to_owned(),
                            strategy: HashStrategy::Sha1Bytes,
                        }) &&
                    hv.contains(&DokumentHash {
                                    mime: Mime::TextHtml,
                                    value: "4695273456927346982764597264395872348572847ffe".to_owned(),
                                    strategy: HashStrategy::Sha256Text,
                                }) &&
                    hv.contains(&DokumentHash {
                                    mime: Mime::ApplicationPdf,
                                    value: "4695273456927346912764597264395872348572847ffe".to_owned(),
                                    strategy: HashStrategy::Sha256Bytes,
                                })
                    ) &&
                matches!(d.zusammenfassung, Some(ZusammenfassungWrapper::Legacy(_)))
            ),
            "{dokument2:?}"
        );
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn dokument_get_success() {
        let scenario = TestSetup::new("test_dokument_get_success").await;
        let vorgang = generate::default_vorgang();
        libvg::vorgang_id_put(
            &scenario.server,
            1,
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            &vorgang,
        )
        .await
        .expect("Failed to create Vorgang.");

        let result = super::dokumente_get_by_params(
            &scenario.server,
            models::enumerations::DokumentFormat::Pazufa,
            params::ListingQueryParams::default(),
            None,
        )
        .await;

        assert!(
            matches!(&result, Ok(ListingGetResponse::Success { body, prp,  .. }) if body.len() == 2),
            "{result:?}"
        );
        assert!(
            matches!(&result, Ok(ListingGetResponse::Success { body, prp,  .. }) if body.contains(&generate::default_stellungnahme()))
        );
        assert!(
            matches!(&result, Ok(ListingGetResponse::Success { body, prp,  .. }) if body.contains(&generate::default_dokument()))
        );
        assert!(
            matches!(&result, Ok(ListingGetResponse::Success { body, prp,  .. }) if prp.x_page == 1)
        );
        assert!(
            matches!(&result, Ok(ListingGetResponse::Success { body, prp,  .. }) if prp.x_total_count == 2)
        );
        assert!(
            matches!(&result, Ok(ListingGetResponse::Success { body, prp,  .. }) if prp.x_total_pages == 1)
        );

        let result = super::dokumente_get_by_params(
            &scenario.server,
            models::enumerations::DokumentFormat::Pazufa,
            params::ListingQueryParams {
                since: Some(
                    chrono::DateTime::parse_from_rfc3339("2200-01-01T01:01:01Z")
                        .expect("static str")
                        .to_utc(),
                ),
                ..Default::default()
            },
            None,
        )
        .await;

        assert!(matches!(&result, Ok(ListingGetResponse::NoContent)));
        scenario.teardown().await;
    }
}
