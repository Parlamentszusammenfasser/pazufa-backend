use super::PutResponse;
use super::find_applicable_date_range;
use crate::api::{GetSingleResponse, ListingGetResponse};
use crate::db::retrieve::vorgang_dbid;
use crate::db::{delete, insert, merge, retrieve};
use crate::error::{DataValidationError, PazufaError};
use crate::{PazufaServer, Result};
use pazufa_models::{self as models, APIScope, RoundTimestamp, params};
use tracing::{debug, info, instrument};
use uuid::Uuid;

/// Inserts a single vorgang, bypassing the merge algorithm.
/// If called, the state of the request body is then the exact state of the database
/// Only available to admin level permissions
///
/// # Errors
/// Can fail due to database errors
#[instrument(skip_all, fields( vg_id=%path_params.api_id))]
pub async fn vorgang_id_put(
    server: &PazufaServer,
    creator_index: i32,
    path_params: &params::ApiIdPathParam,
    body: &models::Vorgang,
) -> Result<PutResponse> {
    let mut tx = server.sqlx_db.begin().await?;
    let api_id = path_params.api_id;
    let body = body.clone().into_rounded();
    let db_id = retrieve::vorgang_dbid(api_id, &mut *tx).await?;
    if let Some(db_id) = db_id {
        debug!("Match found: {db_id}");
        let db_cmpvg = retrieve::vorgang_by_id(db_id, false, &mut tx).await?;

        if body == db_cmpvg.into_rounded() {
            return Ok(PutResponse::NotMod);
        }
        debug!("Found to be different enough to not be exactly the same. Deleting...");
        delete::delete_vorgang_by_api_id(api_id, &mut *tx).await?;
        debug!("Delete successful, now inserting...");
    } else {
        debug!("No Match found");
    }
    match insert::insert_vorgang(&body, Uuid::nil(), creator_index, &mut tx, server).await {
        Ok(_) => {
            tx.commit().await?;
            Ok(PutResponse::Success)
        }
        Err(e) => match &e {
            PazufaError::Validation { source } => match &(**source) {
                DataValidationError::PazufaModel { source } => {
                    tx.rollback().await?;
                    Ok(PutResponse::BadReq(source.to_string()))
                }
                _ => Err(e),
            },
            _ => Err(e),
        },
    }
}

/// Main endpoint collectors call to drop off their payloads.
///
/// # Errors
/// Can fail due to:
/// - Database Errors
/// - Ambiguous merges (Conflict)
/// - Errors in the merge process
#[instrument(skip_all, fields( scraper=%header_params.0))]
pub async fn vorgang_put(
    server: &PazufaServer,
    creator_index: i32,
    header_params: &params::XScraperId,
    body: &models::Vorgang,
) -> Result<PutResponse> {
    let rval = merge::execute::run_integration(body, header_params.0, creator_index, server).await;
    match rval {
        Ok(()) => Ok(PutResponse::Success),
        Err(e) => {
            debug!("Unsuccessful Integration Attempt: {e}");
            match &e {
                PazufaError::Validation { source } => match &(**source) {
                    DataValidationError::Conflict { .. }
                    | DataValidationError::AmbiguousMatch { .. } => Ok(PutResponse::Conflict),
                    DataValidationError::MalformedVorgang { reason } => {
                        Ok(PutResponse::BadReq(reason.clone()))
                    }
                    DataValidationError::PazufaModel { source } => {
                        Ok(PutResponse::BadReq(source.to_string()))
                    }
                    error @ DataValidationError::IncompleteDataSupplied { .. } => {
                        Ok(PutResponse::BadReq(error.to_string()))
                    }
                    _ => Err(e),
                },
                PazufaError::Database { source } => match &(**source) {
                    crate::error::DatabaseError::Sqlx { source } => match &source {
                        sqlx::Error::Database(db_err)
                            if db_err.to_string().contains("constraint")
                                && db_err.to_string().contains("violates") =>
                        {
                            Ok(PutResponse::Conflict)
                        }
                        _ => Err(e),
                    },
                    _ => Err(e),
                },
                _ => Err(e),
            }
        }
    }
}

/// Get a Vorgang by its `api_id`
/// used extensively, because documents are usually only listed as their ids, and this endpoint is
/// meant to fetch the function
///
/// # Errors
/// Can fail due to database errors
#[instrument(skip_all, fields(vg=%path_params.api_id))]
pub async fn vorgang_get_by_id(
    server: &PazufaServer,
    header_params: &params::IfModSince,
    path_params: &params::ApiIdPathParam,
    expand: bool,
) -> Result<GetSingleResponse<models::Vorgang>> {
    // TODO: find a better way to handle admin-only info for every object
    // in the past this was done by optional authentication, but that
    // turned out not to neatly fit into the oapi spec.
    // for now this is just a disabled feature
    let claims = (APIScope::Collector, 0);

    let mut tx = server.sqlx_db.begin().await?;
    let Some(dbid) = vorgang_dbid(path_params.api_id, &mut *tx).await? else {
        info!(
            "Vorgang with API ID {} is not in the database",
            path_params.api_id
        );
        return Ok(GetSingleResponse::NotFound);
    };
    let Some(mut result) =
        retrieve::vorgang_by_id_ims(dbid, expand, header_params.if_modified_since, &mut tx).await?
    else {
        debug!(
            "Successful Retrieval, was unchanged since {:?}",
            header_params.if_modified_since
        );
        return Ok(GetSingleResponse::NotMod);
    };
    if claims.0 == APIScope::Admin || claims.0 == APIScope::KeyAdder {
        result.touched_by = sqlx::query!(
            "SELECT * FROM scraper_touched_vorgang sts
                            INNER JOIN api_keys ON api_keys.id = sts.collector_key
                            WHERE vg_id = $1",
            dbid
        )
        .map(|r| models::TouchedByInner {
            key: Some(r.key_hash),
            scraper_id: Some(r.scraper),
        })
        .fetch_all(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(GetSingleResponse::Success(Box::new(result)))
}

/// Used to get a filtered list of Vorgang objects.
/// # Errors
/// Can fail due to database errors or invalid filter constraints
#[instrument(skip_all)]
pub async fn vorgang_get(
    server: &PazufaServer,
    header_params: &params::IfModSince,
    filters: &params::VorgangQueryFilters,
    pqps: &params::PaginationQueryParams,
    expand: bool,
) -> Result<ListingGetResponse<models::Vorgang>> {
    let mut tx = server.sqlx_db.begin().await?;
    if let Some(range) =
        find_applicable_date_range(None, None, None, filters.since, filters.until, None)
    {
        let parameters = retrieve::VGGetParameters {
            if_mod_since: header_params.if_modified_since,
            inifch: filters.fach.clone(),
            iniorg: filters.org.clone(),
            inipsn: filters.person.clone(),
            lower_date: range.since,
            parlament: filters.p,
            rt: filters.rt,
            sg: filters.sg,
            upper_date: range.until,
            vgtyp: filters.vgtyp,
            wp: filters.wp.map(i32::from),
            ord: pqps.order,
            degraded: filters.degrad_state,
        };
        let result =
            retrieve::vorgang_by_parameter(parameters, pqps.page, pqps.per_page, expand, &mut tx)
                .await?;
        if result.1.is_empty() {
            tx.rollback().await?;
            if let Some(if_modified_since) = header_params.if_modified_since {
                debug!("No modification to result set since {}", if_modified_since);
                Ok(ListingGetResponse::NotMod)
            } else {
                debug!(
                    "Parameters did not yield any content: {:?}, ims=None",
                    filters
                );
                Ok(ListingGetResponse::NoContent)
            }
        } else {
            tx.commit().await?;
            let (prp, body) = result;
            debug!(len = body.len(), "matching vorgang objects");
            Ok(ListingGetResponse::Success {
                body,
                prp,
                path_prefix: "/api/v2/vorgang",
            })
        }
    } else {
        tx.rollback().await?;
        debug!(
            "Parameters were chosen such that the request is unsatisfiable: {:?}, ims={:?}",
            filters, header_params.if_modified_since
        );
        Ok(ListingGetResponse::BadReq)
    }
}

#[cfg(test)]
mod test_endpoints {
    use crate::api::{GetSingleResponse, ListingGetResponse, PutResponse};
    use crate::utils::testing::{TestSetup, generate};
    use chrono::Utc;
    use pazufa_models::{self as models, params};
    use uuid::Uuid;

    /// Collects the api ids of all pages of a `vorgang_get` call with the given order.
    async fn vorgang_ids_all_pages(
        server: &crate::PazufaServer,
        order: params::ListOrder,
        per_page: u32,
    ) -> Vec<Vec<Uuid>> {
        let mut pages = vec![];
        for page in 1.. {
            let response = super::vorgang_get(
                server,
                &params::IfModSince::default(),
                &params::VorgangQueryFilters::default(),
                &params::PaginationQueryParams {
                    page: Some(page),
                    per_page: Some(per_page),
                    order,
                },
                false,
            )
            .await
            .expect("Failed to get Vorgang listing");
            let ListingGetResponse::Success { body, prp, .. } = response else {
                panic!("Expected success on page {page}, got {response:?}");
            };
            pages.push(body.iter().map(|v| v.api_id).collect());
            if page >= prp.x_total_pages {
                break;
            }
        }
        pages
    }

    #[tokio::test]
    async fn vorgang_get_order() {
        let scenario = TestSetup::new("vorgang_get_order").await;
        let server = &scenario.server;
        let vorgaenge: Vec<_> = (1..=3).map(generate::distinct_vorgang).collect();
        for vg in &vorgaenge {
            super::vorgang_put(server, 1, &params::XScraperId(vg.api_id), vg)
                .await
                .expect("Failed to create Vorgang.");
        }
        let inserted: Vec<Uuid> = vorgaenge.iter().map(|v| v.api_id).collect();
        let reversed: Vec<Uuid> = inserted.iter().rev().copied().collect();

        // default is ascending (oldest modification first)
        let default = vorgang_ids_all_pages(server, params::ListOrder::default(), 32).await;
        assert_eq!(default, vec![inserted.clone()]);
        let asc = vorgang_ids_all_pages(server, params::ListOrder::Ascending, 32).await;
        assert_eq!(asc, vec![inserted.clone()]);
        let desc = vorgang_ids_all_pages(server, params::ListOrder::Descending, 32).await;
        assert_eq!(desc, vec![reversed.clone()]);

        // ordering applies to the whole result set, not to each page
        let asc = vorgang_ids_all_pages(server, params::ListOrder::Ascending, 2).await;
        assert_eq!(asc, vec![inserted[..2].to_vec(), inserted[2..].to_vec()]);
        let desc = vorgang_ids_all_pages(server, params::ListOrder::Descending, 2).await;
        assert_eq!(desc, vec![reversed[..2].to_vec(), reversed[2..].to_vec()]);

        scenario.teardown().await;
    }

    // Procedure (Vorgang) tests
    #[tokio::test]
    pub async fn test_vorgang_get_by_id_endpoints() {
        // Setup test server and database
        let scenario = TestSetup::new("test_vorgang_by_id_get").await;
        let server = &scenario.server;
        let test_vorgang = generate::default_vorgang();
        // First create the procedure
        super::vorgang_put(
            server,
            1,
            &params::XScraperId(test_vorgang.api_id),
            &test_vorgang,
        )
        .await
        .expect("Failed to get valid server respone when trying to push new Vorgang.");

        // Test cases for vorgang_get_by_id:
        // 1. Get existing procedure
        {
            let response = super::vorgang_get_by_id(
                server,
                &params::IfModSince::default(),
                &params::ApiIdPathParam {
                    api_id: test_vorgang.api_id,
                },
                false,
            )
            .await
            .expect(
                "Failed to get valid server respone when trying to get existing Vorgang by ID.",
            );
            match response {
                super::GetSingleResponse::Success(body) => {
                    assert_eq!(body.api_id, test_vorgang.api_id);
                    assert_eq!(body.titel, test_vorgang.titel);
                }
                super::GetSingleResponse::NotMod => panic!(
                    "Test server returned \"304: Not Modified\", even though \"if_modified_since\" was set to `None`."
                ),
                super::GetSingleResponse::NotFound => panic!(
                    "Test server returned \"404: Not Found\", even though Vorgang was just pushed with positive response code."
                ),
                _ => panic!("Unexpected response"),
            }
        }

        // 2. Get non-existent procedure
        {
            let non_existent_id = Uuid::now_v7();
            let response = super::vorgang_get_by_id(
                server,
                &params::IfModSince::default(),
                &params::ApiIdPathParam {
                    api_id: non_existent_id,
                },
                false,
            )
            .await
            .expect(
                "Failed to get valid server respone when trying to get existing Vorgang by ID.",
            );
            assert!(matches!(response, GetSingleResponse::NotFound));
        }

        // 3. Get procedure with invalid ID
        {
            let invalid_id = Uuid::nil();
            let response = super::vorgang_get_by_id(server,
                    &params::IfModSince::default(),
                    &params::ApiIdPathParam {
                        api_id: invalid_id,
                    },
                false,
                )
                .await
                .expect("Failed to get valid server respone when trying to get Vorgang by an invalid ID (nil).");
            assert!(matches!(response, GetSingleResponse::NotFound));
        }
        let response = super::vorgang_get_by_id(
            server,
                &params::IfModSince {
                    if_modified_since: Some(chrono::Utc::now()),
                },
                &params::ApiIdPathParam {
                    api_id: test_vorgang.api_id,
                },
                false,
            )
            .await
                .expect("Failed to get valid server respone when trying to get existing Vorgang by ID with update time limitations.");
        assert!(matches!(response, GetSingleResponse::NotMod));
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn vorgang_get_nocontent_on_page_overflow() {
        let scenario = TestSetup::new("vorgang_get_nocontent_page_overflow").await;
        let vorgang = generate::default_vorgang();
        super::vorgang_id_put(
            &scenario.server,
            1,
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            &vorgang,
        )
        .await
        .expect("Failed to create Vorgang.");
        let response = super::vorgang_get(
                &scenario.server,
                    &params::IfModSince::default(),
                    &params::VorgangQueryFilters::default(),
                    &params::PaginationQueryParams{
                        page: Some(500),
                        ..Default::default()
                    },
                false,
                )
                .await
                .expect("Failed to get valid server respone when trying to get existing Vorgang with invalid date range.");
        assert_eq!(response, ListingGetResponse::NoContent);
        scenario.teardown().await;
    }
    #[tokio::test]
    pub async fn test_vorgang_get_filtered_endpoints_empty() {
        let scenario = TestSetup::new("test_vorgang_get_filtered_empty").await;
        let server = &scenario.server;
        let test_vorgang = generate::default_vorgang();
        // First create the procedure
        super::vorgang_put(
            server,
            1,
            &params::XScraperId(test_vorgang.api_id),
            &test_vorgang,
        )
        .await
        .expect("Failed to get valid server respone when trying to push new Vorgang.");

        // 2. Get procedures with invalid parameters
        {
            let response = super::vorgang_get(
                server,
                    &params::IfModSince::default(),
                    &params::VorgangQueryFilters{
                        since: Some(Utc::now()),
                        until: Some(Utc::now() - chrono::Duration::days(365)), // invalid: until is before since
                       ..Default::default()
                    },
                    &params::PaginationQueryParams::default(),
                    false,
                )
                .await
                .expect("Failed to get valid server respone when trying to get existing Vorgang with invalid date range.");
            assert!(matches!(response, ListingGetResponse::BadReq));
            let response = super::vorgang_get(
                server,
                    &params::IfModSince::default(),
                    &params::VorgangQueryFilters{
                        since: Some(Utc::now() + chrono::Duration::days(365)),
                        until: Some(Utc::now() + chrono::Duration::days(366)),
                       ..Default::default()
                    },
                    &params::PaginationQueryParams::default(),
                    false,
                )
                .await
                .expect("Failed to get valid server respone when trying to get existing Vorgang with date range in the future.");
            assert!(matches!(response, ListingGetResponse::NoContent));
        }
        scenario.teardown().await;
    }

    #[tokio::test]
    pub async fn test_vorgang_get_filtered_endpoints_success() {
        let scenario = TestSetup::new("test_vorgang_get_filtered_success").await;
        let server = &scenario.server;
        let test_vorgang = models::Vorgang {
            stationen: vec![models::Station {
                gremium: models::Gremium {
                    parlament: models::Parlament::Bt,
                    ..generate::default_gremium()
                },
                ..generate::default_station()
            }],
            ..generate::default_vorgang()
        };
        {
            // First create a procedure with specific parameters
            let create_response = super::vorgang_put(
                server,
                1,
                &params::XScraperId(test_vorgang.api_id),
                &test_vorgang,
            )
            .await
            .expect("Failed to get valid server respone when trying to push new Vorgang.");
            assert!(matches!(create_response, PutResponse::Success));
        }
        {
            // Then get it with matching filters
            let response = super::vorgang_get(
                server,
                    &params::IfModSince::default(),
                    &params::VorgangQueryFilters {
                        p: Some(models::Parlament::Bt),
                        vgtyp: Some(test_vorgang.typ),
                        wp: Some(test_vorgang.wahlperiode),
                       ..Default::default()
                    },
                    &params::PaginationQueryParams{
                        page: Some(0),
                        per_page: Some(32),
                        ..Default::default()
                    },
                    false,
                )
                .await
                .expect("Failed to get valid server respone when trying to get existing Vorgang with valid filters.");
            assert!(matches!(response, ListingGetResponse::Success {body, ..} if !body.is_empty()));
        }

        // Cleanup
        scenario.teardown().await;
    }

    #[tokio::test]
    pub async fn test_vorgang_put_endpoint() {
        // Setup test server and database
        let scenario = TestSetup::new("test_vorgang_put").await;
        let server = &scenario.server;

        // Test cases for vorgang_id_put:
        // 1. Update existing procedure with valid data and admin permissions
        {
            let test_vorgang = generate::default_vorgang();
            let response = super::vorgang_id_put(
                server,
                1,
                &params::ApiIdPathParam {
                    api_id: test_vorgang.api_id,
                },
                &test_vorgang,
            )
            .await
            .expect("Failed to get valid server respone when trying to push new Vorgang.");
            assert!(matches!(response, PutResponse::Success));
        }

        // Test cases for vorgang_put:
        // 1. Create new procedure with valid data and collector permissions
        {
            let test_vorgang = generate::default_vorgang();
            let response = super::vorgang_put(
                server,
                1,
                &params::XScraperId(test_vorgang.api_id),
                &test_vorgang,
            )
            .await
            .expect("Failed to get valid server respone when trying to push new Vorgang.");
            assert!(matches!(response, PutResponse::Success));
        }

        // 2. Handle ambiguous matches (conflict)
        {
            let vg1 = generate::default_vorgang();
            let mut vg2 = vg1.clone();
            let mut vg3 = vg1.clone();
            vg2.api_id = Uuid::now_v7();
            vg2.stationen[0].api_id = Some(uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeefeeed"));
            vg3.api_id = Uuid::now_v7();
            vg3.stationen[0].api_id = Some(uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeefeeec"));

            let rsp1 = super::vorgang_id_put(
                server,
                1,
                &params::ApiIdPathParam { api_id: vg1.api_id },
                &vg1,
            )
            .await
            .expect("Failed to get valid server respone when trying to push new Vorgang.");
            assert!(matches!(rsp1, PutResponse::Success));

            let rsp2 = super::vorgang_id_put(
                server,
                1,
                &params::ApiIdPathParam { api_id: vg2.api_id },
                &vg2,
            )
            .await
            .expect("Failed to get valid server respone when trying to push new Vorgang.");
            assert!(matches!(rsp2, PutResponse::Success));

            let conflict_resp = super::vorgang_put(
                server,
                1,
                &params::XScraperId(Uuid::nil()),
                &vg3,
            )
            .await
            .expect("Failed to get valid server respone when trying to push conflicting Vorgang.");
            assert!(matches!(conflict_resp, PutResponse::Conflict));
        }

        // Cleanup
        scenario.teardown().await;
    }

    #[tokio::test]
    pub async fn test_malformed_data_vorgang() {
        // TODO test multiple conflicting stations
    }

    #[tokio::test]
    pub async fn test_malformed_data_station() {
        // TODO test multiple conflicting dokumente / stellungnahmen
    }
}

#[cfg(test)]
pub(crate) mod test_failed_irl_scenarios {
    use crate::api::{self, ListingGetResponse};
    use crate::utils::testing::{TestSetup, generate};
    use pazufa_models::enumerations::{Ressort, Sachgebiet};
    use pazufa_models::params::{self, DegradationState, IfModSince};
    use pazufa_models::{self as models, RoundTimestamp};
    use std::path::{Path, PathBuf};
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tracing_test::traced_test;
    use uuid::uuid;
    use uuid::{Timestamp, Uuid};

    pub async fn read_jsonl(path: &Path) -> Vec<models::Vorgang> {
        let file = tokio::fs::File::open(path)
            .await
            .expect("Failed to open JSON lines file.");
        let buf_reader = BufReader::new(file);
        let mut records = vec![];
        let mut lines = buf_reader.lines();
        while let Ok(Some(line)) = lines.next_line().await {
            records.push(serde_json::from_str(&line).unwrap_or_else(|e| {
                panic!("Failed to deserialize JSON line in file: {path:?} With Error {e}")
            }));
        }
        records
    }

    macro_rules! irl_scenario {
        ($path:expr, $name:ident) => {
            #[traced_test]
            #[tokio::test]
            async fn $name() {
                let path = PathBuf::from($path);
                let test_setup =
                    TestSetup::new(&concat!("scenario_test_", stringify!($name))).await;
                let objects = read_jsonl(&path).await;
                for obj in &objects {
                    tracing::trace!("next to be inserted: {obj:?}");
                    let response = super::vorgang_put(
                        &test_setup.server,
                        1,
                        &pazufa_models::params::XScraperId(Uuid::nil()),
                        obj,
                    )
                    .await
                    .expect("Expected no internal failure after put");
                    assert!(matches!(response, super::super::PutResponse::Success));
                }
                test_setup.teardown().await;
            }
        };
        ($path:expr, $name:ident, $ltzf_error_variant:path, $error_source_matches:path) => {
            #[traced_test]
            #[tokio::test]
            async fn $name() {
                let path = PathBuf::from($path);
                let test_setup =
                    TestSetup::new(&concat!("scenario_test_", stringify!($name))).await;
                let objects = read_jsonl(&path).await;
                for obj in &objects {
                    tracing::trace!("next to be inserted: {}", obj.api_id);
                    let response = super::vorgang_put(
                        &test_setup.server,
                        1,
                        &pazufa_models::params::XScraperId(Uuid::nil()),
                        obj,
                    )
                    .await
                    .expect_err("Expected a failure, got success instead");
                    assert!(matches!(
                        response,
                        $ltzf_error_variant { source }
                        if matches!(
                            *source,
                            $error_source_matches {..}
                            )
                    ));
                }
                test_setup.teardown().await;
            }
        };
    }
    irl_scenario!(
        "tests/scenarios/issue227-gg-parl-haushalt.jsonl",
        test_scenario_issue227_gg_parl_haushalt
    );
    irl_scenario!(
        "tests/scenarios/on_onflict_upd_nodouble.jsonl",
        test_scenario_on_onflict_upd_nodouble
    );
    irl_scenario!(
        "tests/scenarios/500_sqlx_query.jsonl",
        sqlx_ret_500_query_returned_no_rows
    );
    irl_scenario!(
        "tests/scenarios/500_on_rel_station_merge.jsonl",
        sqlx_500_on_rel_station_merge
    );
    irl_scenario!(
        "tests/scenarios/issue286_ambiguous_document.jsonl",
        issue286_ambiguous_document
    );
    async fn insert(scenario: &TestSetup, vorgang: &models::Vorgang) -> super::PutResponse {
        super::vorgang_put(
            &scenario.server,
            1,
            &pazufa_models::params::XScraperId(Uuid::nil()),
            vorgang,
        )
        .await
        .expect("Expected no internal failure after put")
    }

    /// This test does not assert anything, and crashes as failure case.
    /// this reproduces #110, where a null byte in the full text caused issues when retrieving it
    /// from postgres' VARCHAR.
    /// This test is meant to test whether other control chars lead to similar crashes
    #[tokio::test]
    #[allow(
        clippy::disallowed_macros,
        reason = "eprintln is meant here only to give some consumer for errors"
    )]
    async fn issue110_crash() {
        let test_setup = TestSetup::new("scenario_test_issue110_crash").await;
        let pre1 = r#"{"api_id": ""#;
        let pre2 = r#"",
  "titel": "NUL repro",
  "wahlperiode": 21,
  "verfassungsaendernd": false,
  "typ": "gg-einspruch",
  "ids": [{ "id": "20/99999", "typ": "initdrucks" }],
  "links": ["https://example.com"],
  "initiatoren": [{ "person": "Test", "organisation": "Test", "fachgebiet": "Test", "lobbyregister":
"https://www.lobbyregister.bundestag.de/suche/experte/12345" }],
  "stationen": [{
    "api_id": "88211bdc-60b9-4422-8b4f-ba78408aac4f",
    "titel": "Station",
    "zp_start": "2024-01-01T00:00:00+00:00",
    "zp_modifiziert": "2024-01-01T00:00:00+00:00",
    "gremium": { "parlament": "BT", "wahlperiode": 21, "link": "https://example.com", "name": "Ausschuss" },
    "link": "https://example.com",
    "typ": "preparl-regent",
    "dokumente": [{
      "api_id": "88211bdc-60b9-4422-8b4f-ba78408aac4f",
      "titel": "NULDOC",
      "typ": "preparl-entwurf",
      "volltext": "Vorher "#;
        let post = r#" Nachher",
      "link": "https://example.com",
      "hash": "ed9ceab0cb76eabc0ecba0ecba0e8c7ba0e8r7c6ba0e876cb",
      "zp_referenz": "2024-01-01T00:00:00+00:00",
      "zp_modifiziert": "2024-01-01T00:00:00+00:00",
      "autoren": []
    }]
  }]
}"#;
        let mut errors = vec![];
        for i in 0u16..128 {
            let uuid = Uuid::new_v7(Timestamp::from_gregorian_time(128_379_123_791_283, i));
            let vgstr = format!("{pre1}{uuid}{pre2}\\u{i:04x}{post}");
            let vg = serde_json::from_str(&vgstr);
            let vg: models::Vorgang = match vg {
                Ok(vg) => vg,
                Err(e) => {
                    errors.push((i, e));
                    continue;
                }
            };
            let _ = insert(&test_setup, &vg).await;
            let _obj = super::vorgang_get_by_id(
                &test_setup.server,
                &models::params::IfModSince::default(),
                &models::params::ApiIdPathParam { api_id: uuid },
                false,
            )
            .await;
        }
        eprintln!("{errors:#?}");
        test_setup.teardown().await;
    }
    #[tokio::test]
    async fn vorgang_get_success_new_members() {
        let scenario = TestSetup::new("test_vorgang_get_success_new_members").await;

        let api_id = uuid!("06836a6d-30e6-4200-b968-ca362af92d2e");
        let vorgang = models::Vorgang {
            api_id,
            ressort: Some(Ressort::Justiz),
            sachgebiete: vec![Sachgebiet::Normung, Sachgebiet::JagdFischerei],
            ..generate::default_vorgang()
        };
        let _insert = insert(&scenario, &vorgang).await;

        let vorgang = super::vorgang_get_by_id(
            &scenario.server,
            &params::IfModSince::default(),
            &params::ApiIdPathParam { api_id },
            false,
        )
        .await;

        assert!(matches!(vorgang,
        Ok(crate::api::GetSingleResponse::Success(v))
            if v.ressort == Some(Ressort::Justiz) &&
            v.sachgebiete.contains(&Sachgebiet::Normung) &&
            v.sachgebiete.contains(&Sachgebiet::JagdFischerei)
        ));
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn issue261_track_change_prevented() {
        let scenario = TestSetup::new("test_issue261_track_change_prevented").await;
        let api_id = uuid!("06836a6d-30e6-4200-b968-ca362af92d2e");
        let vorgang1 = models::Vorgang {
            api_id,
            typ: models::Vorgangstyp::GgLandParl,
            stationen: vec![models::Station {
                gremium: models::Gremium {
                    parlament: models::Parlament::Bw,
                    ..Default::default()
                },
                typ: models::Stationstyp::ParlInitiativ,
                ..generate::default_station()
            }],
            ..generate::default_vorgang()
        };
        let vorgang2 = models::Vorgang {
            api_id,
            typ: models::Vorgangstyp::GgLandParlHaushalt,
            ..vorgang1.clone()
        };
        let _ = insert(&scenario, &vorgang1).await;
        let response = insert(&scenario, &vorgang2).await;
        assert_eq!(response, super::PutResponse::Conflict);
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn issue184_vorgang_id_put_fails_if_vorgang_is_malformed() {
        let scenario =
            TestSetup::new("test_issue184_vorgang_id_put_fails_if_vorgang_is_malformed").await;

        let api_id = uuid!("06836a6d-30e6-4200-b968-ca362af92d2e");
        let vorgang = models::Vorgang {
            api_id,
            ..generate::default_vorgang()
        };

        let _ = insert(&scenario, &vorgang).await;
        let malformed_vorgang = models::Vorgang {
            stationen: vec![models::Station {
                typ: models::Stationstyp::ParlAblehnung,
                ..generate::default_station()
            }],
            ..vorgang.clone()
        };
        let fail = insert(&scenario, &malformed_vorgang).await;
        assert!(matches!(fail, api::PutResponse::BadReq(..)));

        let fetched_vorgang = super::vorgang_get_by_id(
            &scenario.server,
            &params::IfModSince::default(),
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            true,
        )
        .await;
        let Ok(api::GetSingleResponse::Success(fetched_vorgang)) = fetched_vorgang else {
            panic!()
        };

        assert_eq!(vorgang.into_rounded(), fetched_vorgang.into_rounded());
    }

    #[tokio::test]
    async fn station_schlagworte_are_merged_into_vorgang() {
        let scenario = TestSetup::new("test_station_schlagworte_are_merged").await;
        let api_id = uuid!("06836a6d-30e6-4200-bbbb-ca362af92d2e");

        let vorgang = models::Vorgang {
            api_id,
            schlagworte: [
                "kakaotee",
                "computervirus",
                "exploit",
                "kenspaltung",
                "dirty bomb",
            ]
            .iter()
            .map(|&x| x.to_owned())
            .collect(),
            stationen: vec![models::Station {
                schlagworte: vec!["neues schlagwort".to_owned(), "kartenspiele".to_owned()],
                ..generate::default_station()
            }],
            ..generate::default_vorgang()
        };
        let _ = insert(&scenario, &vorgang).await;

        let retr_vorgang = super::vorgang_get_by_id(
            &scenario.server,
            &params::IfModSince::default(),
            &params::ApiIdPathParam { api_id },
            false,
        )
        .await
        .expect("");
        let api::GetSingleResponse::Success(retr_vorgang) = retr_vorgang else {
            panic!("unexpected response")
        };
        let mut output_sw = retr_vorgang.schlagworte.clone();
        output_sw.sort();

        let mut expected_sw: Vec<String> = vorgang
            .schlagworte
            .iter()
            .chain(vorgang.stationen[0].schlagworte.iter())
            .cloned()
            .collect();
        expected_sw.sort_unstable();
        assert_eq!(expected_sw, output_sw);

        scenario.teardown().await;
    }

    #[tokio::test]
    async fn vorgang_schlagworte() {
        let scenario = TestSetup::new("test_vorgang_schlagworte").await;
        let api_id = uuid!("06836a6d-30e6-4200-bbbb-ca362af92d2e");
        let mut schlagworte = vec![
            "kakaotee",
            "computervirus",
            "exploit",
            "kenspaltung",
            "dirty bomb",
        ];
        schlagworte.sort_unstable();

        let vorgang = models::Vorgang {
            api_id,
            schlagworte: schlagworte.iter().map(|&x| x.to_owned()).collect(),
            stationen: vec![generate::default_station()],
            ..generate::default_vorgang()
        };
        let _ = insert(&scenario, &vorgang).await;

        let retr_vorgang = super::vorgang_get_by_id(
            &scenario.server,
            &params::IfModSince::default(),
            &params::ApiIdPathParam { api_id },
            false,
        )
        .await
        .expect("");
        let api::GetSingleResponse::Success(retr_vorgang) = retr_vorgang else {
            panic!("unexpected response")
        };
        let mut output_sw = retr_vorgang.schlagworte.clone();
        output_sw.sort();
        assert_eq!(schlagworte, output_sw);

        scenario.teardown().await;
    }
    #[tokio::test]
    async fn tvfail_is_badrequest() {
        let scenario = TestSetup::new("tvfail_is_bad_req").await;
        let time = chrono::Utc::now();
        let vorgang = models::Vorgang {
            stationen: vec![
                models::Station {
                    typ: models::Stationstyp::PostparlGsblt,
                    zp_start: time.checked_add_days(chrono::Days::new(1)).expect(""),
                    ..generate::default_station()
                },
                models::Station {
                    typ: models::Stationstyp::ParlInitiativ,
                    zp_start: time.checked_add_days(chrono::Days::new(2)).expect(""),
                    ..generate::default_station()
                },
            ],
            ..generate::default_vorgang()
        };
        let rsp = super::vorgang_put(
            &scenario.server,
            1,
            &params::XScraperId(uuid!("0ca3f98f-e18a-4549-a0ff-7616892e19e5")),
            &vorgang,
        )
        .await;
        assert!(matches!(rsp, Ok(api::PutResponse::BadReq(_))));
        let rsp_force = super::vorgang_id_put(
            &scenario.server,
            1,
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            &vorgang,
        )
        .await;
        assert!(matches!(rsp_force, Ok(api::PutResponse::BadReq(_))));

        scenario.teardown().await;
    }
    #[tokio::test]
    async fn unexpanded_docs_are_badreq() {
        let scenario = TestSetup::new("unexpanded_docs_are_badreq").await;
        let vorgang = models::Vorgang {
            stationen: vec![models::Station {
                typ: models::Stationstyp::ParlInitiativ,
                dokumente: vec![models::DokumentOrApiId::ApiId(uuid!(
                    "96b85346-007c-47c4-aab9-2ec9becc076c"
                ))],
                ..generate::default_station()
            }],
            ..generate::default_vorgang()
        };
        let rsp = super::vorgang_put(
            &scenario.server,
            1,
            &params::XScraperId(uuid!("0ca3f98f-e18a-4549-a0ff-7616892e19e5")),
            &vorgang,
        )
        .await;
        assert!(matches!(rsp, Ok(api::PutResponse::BadReq(_))));
        scenario.teardown().await;
    }

    #[tokio::test]
    async fn test_degradation_filtering() {
        let scenario = TestSetup::new("test_degradation_filtering").await;
        let default_vg = generate::default_vorgang();
        let broken_vg = models::Vorgang {
            // broken because of an empty string
            api_id: uuid!("06836a6d-30e6-4200-bbbb-ca362af92d2e"),
            titel: String::new(),
            ..Default::default()
        };
        let _ = insert(&scenario, &broken_vg).await;
        let _ = insert(&scenario, &default_vg).await;
        // mark as degraded
        let () = Box::pin(crate::utils::replay::replay_all(
            crate::ReplayMode::Standard,
            &scenario.server.tracks,
            &scenario.server.sqlx_db,
        ))
        .await
        .expect("Replay failed");
        // retrieve both with any, one each with healthy, non-healthy
        let server = &scenario.server;
        let getter = |dstate: DegradationState| async move {
            super::vorgang_get(
                server,
                &IfModSince::default(),
                &params::VorgangQueryFilters {
                    degrad_state: dstate,
                    ..Default::default()
                },
                &params::PaginationQueryParams::default(),
                false,
            )
            .await
            .expect("")
        };
        let ListingGetResponse::Success { body, prp, .. } = getter(DegradationState::Any).await
        else {
            panic!();
        };
        assert_eq!(body.len(), 2);
        assert_eq!(prp.x_total_count, 2);
        // single healthy
        let ListingGetResponse::Success { body, .. } = getter(DegradationState::Healthy).await
        else {
            panic!();
        };
        assert_eq!(body.len(), 1);
        assert_eq!(body[0].api_id, default_vg.api_id);
        // single degraded
        let ListingGetResponse::Success { body, .. } = getter(DegradationState::Degraded).await
        else {
            panic!();
        };
        assert_eq!(body.len(), 1);
        assert_eq!(body[0].api_id, broken_vg.api_id);
        scenario.teardown().await;
    }
}
