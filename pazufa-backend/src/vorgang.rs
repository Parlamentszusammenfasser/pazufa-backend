use crate::Result;
use anyhow::Context;
use axum::extract::{Json, Path, Query, State};
use axum::http::HeaderMap;
use pazufa_backend_lib::PazufaServer;
use pazufa_backend_lib::api::auth::Claims;
use pazufa_backend_lib::api::{
    DeleteResponse, GetSingleResponse, ListingGetResponse, PutResponse, vorgang as libvg,
};
use pazufa_models::params::{HeaderParams, IfModSince, ListOrder, VorgangQueryFilters, XScraperId};
use pazufa_models::{self as models, APIScope, params};
use std::sync::Arc;
use tracing::{debug, warn};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

#[derive(OpenApi)]
#[openapi(paths(
    vorgang_put,
    vorgang_get,
    vorgang_get_by_id,
    vorgang_delete,
    vorgang_bulk_delete,
    vorgang_id_put
))]
pub(super) struct VorgangApi;

pub(super) fn router() -> OpenApiRouter<Arc<PazufaServer>> {
    OpenApiRouter::new()
        .routes(routes!(vorgang_put, vorgang_get))
        .routes(routes!(vorgang_bulk_delete))
        .routes(routes!(vorgang_get_by_id, vorgang_id_put, vorgang_delete))
}

#[tracing::instrument(skip_all)]
#[utoipa::path(
    method(put),
    path = "",
    tags = ["Vorgang", "Collector-Schnittstellen"],
    description = "Collector interface for inserting a new legislative process. Processes are automatically deduplicated against existing data and merged if necessary. Used by data collection services to add new legislative processes to the system.",
    security(("apiKey" = [ "collector", "admin", "keyadder"])),
    params(params::XScraperId),
    request_body = models::Vorgang,
    responses(PutResponse)
)]
async fn vorgang_put(
    claims: Claims,
    HeaderParams(scraper_id): HeaderParams<XScraperId>,
    State(api_impl): State<Arc<PazufaServer>>,
    Json(body): Json<models::Vorgang>,
) -> PutResponse {
    // Authentication
    if !matches!(
        claims.0,
        APIScope::Collector | APIScope::KeyAdder | APIScope::Admin
    ) {
        debug!("Not authorized");
        return PutResponse::Unauth;
    }

    libvg::vorgang_put(api_impl.as_ref(), claims.1, &scraper_id, &body)
        .await
        .unwrap_or_else(|e| {
            warn!("{e}");
            PutResponse::Error(e.to_string())
        })
}

#[utoipa::path(
    method(get),
    path = "",
    tags = ["Vorgang", "Unauthorisiert"],
    description = "Retrieves a filterable list of legislative processes. Returns up to 64 processes per request, which can be filtered by various criteria including time range, parliament, and electoral period.",
    params(
        params::VorgangQueryFilters,
        params::PaginationQueryParams,
        params::IfModSince,
        params::RepresentationQueryParams
        ),
    responses(ListingGetResponse<models::Vorgang>)
)]
#[tracing::instrument(skip_all)]
async fn vorgang_get(
    headers: HeaderMap,
    Query(filters): Query<params::VorgangQueryFilters>,
    Query(pqps): Query<params::PaginationQueryParams>,
    Query(repr): Query<params::RepresentationQueryParams>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> ListingGetResponse<models::Vorgang> {
    // Header parameters
    let ims = match IfModSince::try_from(headers.get(axum::http::header::IF_MODIFIED_SINCE)) {
        Ok(thing) => thing,
        Err(e) => {
            debug!("{e}");
            return ListingGetResponse::BadReq;
        }
    };

    libvg::vorgang_get(api_impl.as_ref(), &ims, &filters, &pqps, repr.expand)
        .await
        .unwrap_or_else(|e| {
            warn!("{e}");
            ListingGetResponse::Error(e.to_string())
        })
}

#[utoipa::path(
    method(get),
    path = "/{api_id}",
    tags = ["Vorgang", "Unauthorisiert"],
    description = "Retrieves a specific legislative process by its unique identifier. Returns comprehensive details about the process including all its stations, associated documents, and metadata. If called by admin or higher, this returns a list of last scrapers/collectors touching the object",
    params(
        params::ApiIdPathParam,
        params::IfModSince,
        params::RepresentationQueryParams,
        ),
    responses(GetSingleResponse<models::Vorgang>)
)]
#[tracing::instrument(skip_all)]
async fn vorgang_get_by_id(
    headers: HeaderMap,
    Path(path_params): Path<params::ApiIdPathParam>,
    Query(repr): Query<params::RepresentationQueryParams>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> GetSingleResponse<models::Vorgang> {
    // Header parameters
    let ims = match IfModSince::try_from(headers.get(axum::http::header::IF_MODIFIED_SINCE)) {
        Ok(thing) => thing,
        Err(e) => {
            debug!("{e}");
            return GetSingleResponse::BadReq;
        }
    };

    libvg::vorgang_get_by_id(api_impl.as_ref(), &ims, &path_params, repr.expand)
        .await
        .unwrap_or_else(|e| {
            warn!("{e}");
            GetSingleResponse::Error(e.to_string())
        })
}

#[utoipa::path(
    method(delete),
    path = "",
    tags = ["Vorgang", "Data-Administration"],
    description = "Administrative endpoint to delete Vorgang objects from the system by filter parmeters. This operation cannot be undone. With Empty Filters, this is a NOOP",
    params( params::VorgangQueryFilters),
    security(("apiKey" = [ "admin", "keyadder"])),
    responses(DeleteResponse)
)]
#[tracing::instrument(skip_all)]
async fn vorgang_bulk_delete(
    claims: Claims,
    Query(filters): Query<VorgangQueryFilters>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> DeleteResponse {
    use pazufa_backend_lib::db;
    if !matches!(claims.0, APIScope::Admin | APIScope::KeyAdder) {
        debug!("Not authorized");
        return DeleteResponse::Unauth;
    }

    if filters == VorgangQueryFilters::default() {
        debug!("Bulk delete endpoint called without filters; This is a NO-OP to prevent accidents");
        return DeleteResponse::Success;
    }
    async fn run(api_impl: Arc<PazufaServer>, filters: VorgangQueryFilters) -> Result<()> {
        let mut tx = api_impl
            .sqlx_db
            .begin()
            .await
            .context("Transaction Begin")?;

        // filter for api_ids
        let delete_set = db::retrieve::vorgang::vorgang_fetch_dbids(
            db::retrieve::VGGetParameters {
                ord: ListOrder::default(),
                if_mod_since: None,
                inifch: filters.fach,
                iniorg: filters.org,
                inipsn: filters.person,
                lower_date: filters.since,
                parlament: filters.p,
                rt: filters.rt,
                sg: filters.sg,
                upper_date: filters.until,
                vgtyp: filters.vgtyp,
                wp: filters.wp.map(i32::from),
            },
            &mut *tx,
        )
        .await
        .context("Fetch db Ids")?;
        db::delete::tombstone::log_bulk_delete_vorgang(&delete_set, &mut *tx, &api_impl.config)
            .await
            .context("Tombstone")?;
        // bulk delete these api ids
        db::delete::bulk_delete_vorgang(&delete_set, &mut *tx)
            .await
            .context("Delete")?;
        tx.commit().await.context("Transaction Commit")?;
        Ok(())
    }
    match run(api_impl, filters).await {
        Ok(()) => DeleteResponse::Success,
        Err(e) => {
            warn!("Bulk Vorgang Delete Error: {e}");
            DeleteResponse::Error(e.to_string())
        }
    }
}

#[utoipa::path(
    method(delete),
    path = "/{api_id}",
    tags = ["Vorgang", "Data-Administration"],
    description = "Administrative endpoint to completely remove a legislative process from the system. This operation cannot be undone.",
    params(params::ApiIdPathParam),
    security(("apiKey" = [ "admin", "keyadder"])),
    responses(DeleteResponse)
)]
#[tracing::instrument(skip_all, fields( vg_id=%path_params.api_id))]
async fn vorgang_delete(
    claims: Claims,
    Path(path_params): Path<params::ApiIdPathParam>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> DeleteResponse {
    // Authentication
    if !matches!(claims.0, APIScope::Admin | APIScope::KeyAdder) {
        debug!("Not authorized");
        return DeleteResponse::Unauth;
    }
    async fn run(api_impl: Arc<PazufaServer>, path_params: params::ApiIdPathParam) -> Result<()> {
        let mut transaction = api_impl
            .sqlx_db
            .begin()
            .await
            .context("Transaction Begin")?;
        if let Some(dbid) =
            pazufa_backend_lib::db::retrieve::vorgang_dbid(path_params.api_id, &mut *transaction)
                .await?
        {
            pazufa_backend_lib::db::delete::tombstone::log_bulk_delete_vorgang(
                &[dbid],
                &mut *transaction,
                &api_impl.config,
            )
            .await
            .context("Tombstone")?;
        }
        pazufa_backend_lib::db::delete::delete_vorgang_by_api_id(
            path_params.api_id,
            &mut *transaction,
        )
        .await
        .context("Delete")?;
        transaction.commit().await.context("Transaction Commit")?;
        Ok(())
    }
    match run(api_impl, path_params).await {
        Ok(()) => DeleteResponse::Success,
        Err(e) => {
            warn!("Deletion of Vorgang failed: {e}");
            DeleteResponse::Error(e.to_string())
        }
    }
}

#[utoipa::path(
    put,
    path = "/{api_id}",
    tags = ["Vorgang", "Data-Administration"],
    description = "Administrative endpoint to directly set or replace a legislative process without merging or matching. Replaces the entire process data if it exists, or creates a new one if it doesn't.",
    params(params::ApiIdPathParam),
    security(("apiKey" = [ "admin", "keyadder"])),
    responses(PutResponse)
)]
#[tracing::instrument(skip_all)]
async fn vorgang_id_put(
    claims: Claims,
    Path(path_params): Path<params::ApiIdPathParam>,
    State(api_impl): State<Arc<PazufaServer>>,
    Json(body): Json<models::Vorgang>,
) -> PutResponse {
    // Authentication
    if !matches!(claims.0, APIScope::Admin | APIScope::KeyAdder) {
        debug!("Not authorized");
        return PutResponse::Unauth;
    }

    libvg::vorgang_id_put(api_impl.as_ref(), claims.1, &path_params, &body)
        .await
        .unwrap_or_else(|e| {
            warn!("{e}");
            PutResponse::Error(e.to_string())
        })
}
#[cfg(test)]
mod test {
    use crate::testing::{TestSetup, authtesting};
    use axum::extract::{Path, State};
    use chrono::Utc;
    use pazufa_backend_lib::api::auth::Claims;
    use pazufa_backend_lib::api::{
        DeleteResponse, GetSingleResponse, PutResponse, vorgang as libvg,
    };
    use pazufa_backend_lib::{PazufaServer, db};
    use pazufa_models::params::{self, ApiIdPathParam, HeaderParams, XScraperId};
    use pazufa_models::{self as models, APIScope};
    use std::sync::Arc;
    use tracing_test::traced_test;

    #[tokio::test]
    async fn test_auth_vorgang_id_put() {
        let mut scenario = TestSetup::new("test_auth_vorgang_id_put").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let call_closure = |hm, server| async {
            super::vorgang_id_put(
                hm,
                axum::extract::Path(params::ApiIdPathParam {
                    api_id: uuid::Uuid::nil(),
                }),
                axum::extract::State(server),
                axum::Json(models::Vorgang::default()),
            )
            .await
        };
        authtesting(
            Arc::clone(&server),
            &[APIScope::KeyAdder, APIScope::Admin],
            call_closure,
            pazufa_backend_lib::api::PutResponse::Unauth,
        )
        .await;

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn test_auth_vorgang_delete() {
        let mut scenario = TestSetup::new("test_auth_vorgang_delete").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let call_closure = |api_key, server| async {
            super::vorgang_delete(
                api_key,
                axum::extract::Path(params::ApiIdPathParam {
                    api_id: uuid::Uuid::nil(),
                }),
                axum::extract::State(server),
            )
            .await
        };
        authtesting(
            Arc::clone(&server),
            &[APIScope::KeyAdder, APIScope::Admin],
            call_closure,
            pazufa_backend_lib::api::DeleteResponse::Unauth,
        )
        .await;

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn test_auth_vorgang_put() {
        let mut scenario = TestSetup::new("test_auth_vorgang_put").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let call_closure = |api_key, server| async {
            super::vorgang_put(
                api_key,
                HeaderParams(XScraperId(uuid::Uuid::nil())),
                axum::extract::State(server),
                axum::Json(models::Vorgang::default()),
            )
            .await
        };
        authtesting(
            Arc::clone(&server),
            &[APIScope::KeyAdder, APIScope::Admin, APIScope::Collector],
            call_closure,
            pazufa_backend_lib::api::PutResponse::Unauth,
        )
        .await;

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
    /// Minimal, track-valid Vorgang: exactly one `parl-initiativ` station in the given parliament.
    fn test_vorgang(
        api_id: uuid::Uuid,
        typ: models::Vorgangstyp,
        parlament: models::Parlament,
        wahlperiode: u16,
    ) -> models::Vorgang {
        models::Vorgang {
            api_id,
            titel: format!("Testvorgang {api_id}"),
            typ,
            wahlperiode,
            initiatoren: vec![models::Autor {
                person: None,
                organisation: format!("Fraktion {parlament}"),
                fachgebiet: None,
                lobbyregister: None,
            }],
            stationen: vec![models::Station {
                api_id: Some(uuid::Uuid::new_v5(
                    &uuid::Uuid::NAMESPACE_OID,
                    api_id.as_bytes(),
                )),
                typ: models::Stationstyp::ParlInitiativ,
                zp_start: chrono::DateTime::parse_from_rfc3339("2024-01-01T12:00:00+00:00")
                    .expect("Failed to parse static datetime. Test broken.")
                    .to_utc(),
                zp_modifiziert: None,
                gremium: models::Gremium {
                    parlament,
                    wahlperiode,
                    link: None,
                    name: format!("Plenum {parlament}"),
                },
                gremium_federf: None,
                link: None,
                titel: None,
                trojanergefahr: None,
                schlagworte: vec![],
                touched_by: vec![],
                dokumente: vec![],
                stellungnahmen: vec![],
                additional_links: vec![],
                meta_tiebreaker: None,
            }],
            ..models::Vorgang::default()
        }
    }

    async fn put_vorgang(server: &PazufaServer, vorgang: &models::Vorgang) {
        let response = libvg::vorgang_id_put(
            server,
            1,
            &params::ApiIdPathParam {
                api_id: vorgang.api_id,
            },
            vorgang,
        )
        .await
        .expect("Failed to get valid server response when trying to push a test Vorgang.");
        assert_eq!(response, PutResponse::Success);
    }

    async fn vorgang_exists(server: &PazufaServer, api_id: uuid::Uuid) -> bool {
        let response = libvg::vorgang_get_by_id(
            server,
            &params::IfModSince::default(),
            &params::ApiIdPathParam { api_id },
            false,
        )
        .await
        .expect("Failed to get valid server response when trying to get Vorgang by ID.");
        matches!(
            response,
            GetSingleResponse::NotMod | GetSingleResponse::Success(..)
        )
    }

    async fn bulk_delete(
        server: &Arc<PazufaServer>,
        scope: APIScope,
        qparams: params::VorgangQueryFilters,
    ) -> DeleteResponse {
        super::vorgang_bulk_delete(
            Claims(scope, 1),
            axum::extract::Query(qparams),
            axum::extract::State(Arc::clone(server)),
        )
        .await
    }

    #[tokio::test]
    async fn test_auth_vorgang_bulk_delete() {
        let mut scenario = TestSetup::new("test_auth_vorgang_bulk_delete").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let call_closure = |api_key, server| async {
            super::vorgang_bulk_delete(
                api_key,
                axum::extract::Query(params::VorgangQueryFilters::default()),
                axum::extract::State(server),
            )
            .await
        };
        authtesting(
            Arc::clone(&server),
            &[APIScope::KeyAdder, APIScope::Admin],
            call_closure,
            pazufa_backend_lib::api::DeleteResponse::Unauth,
        )
        .await;

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }

    /// Without filters the endpoint must not touch anything, however much data there is.
    #[tokio::test]
    async fn test_vorgang_bulk_delete_empty_filters_are_noop() {
        let mut scenario = TestSetup::new("test_vorgang_bulk_delete_noop").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let vorgang = test_vorgang(
            uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeef0001"),
            models::Vorgangstyp::BuZustimmungInibreg,
            models::Parlament::Bt,
            20,
        );
        put_vorgang(&server, &vorgang).await;

        let response = bulk_delete(
            &server,
            APIScope::Admin,
            params::VorgangQueryFilters::default(),
        )
        .await;
        assert!(matches!(response, DeleteResponse::Success));
        assert!(
            vorgang_exists(&server, vorgang.api_id).await,
            "Bulk delete without filters must be a NO-OP, but the Vorgang is gone."
        );

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }

    /// Only the Vorgang objects matching the query parameters may be deleted.
    #[tokio::test]
    async fn test_vorgang_bulk_delete_deletes_only_matches() {
        let mut scenario = TestSetup::new("test_vorgang_bulk_delete_filtered").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let bundestag_old_wp = test_vorgang(
            uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeef0020"),
            models::Vorgangstyp::BuZustimmungInibreg,
            models::Parlament::Bt,
            20,
        );
        let bundestag_new_wp = test_vorgang(
            uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeef0021"),
            models::Vorgangstyp::BuZustimmungInibreg,
            models::Parlament::Bt,
            21,
        );
        let bayern_landtag = test_vorgang(
            uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeef0019"),
            models::Vorgangstyp::GgLandParl,
            models::Parlament::By,
            19,
        );
        for vorgang in [&bundestag_old_wp, &bundestag_new_wp, &bayern_landtag] {
            put_vorgang(&server, vorgang).await;
        }

        // 1. filters that match nothing leave everything alone
        let response = bulk_delete(
            &server,
            APIScope::KeyAdder,
            params::VorgangQueryFilters {
                wp: Some(99),
                ..Default::default()
            },
        )
        .await;
        assert_eq!(response, DeleteResponse::Success);
        for vorgang in [&bundestag_old_wp, &bundestag_new_wp, &bayern_landtag] {
            assert!(
                vorgang_exists(&server, vorgang.api_id).await,
                "A filter matching no Vorgang deleted {}.",
                vorgang.api_id
            );
        }

        // 2. delete by electoral period
        let response = bulk_delete(
            &server,
            APIScope::Admin,
            params::VorgangQueryFilters {
                wp: Some(20),
                ..Default::default()
            },
        )
        .await;
        assert_eq!(response, DeleteResponse::Success);
        assert!(
            !vorgang_exists(&server, bundestag_old_wp.api_id).await,
            "The Vorgang of the filtered electoral period was not deleted."
        );
        for vorgang in [&bundestag_new_wp, &bayern_landtag] {
            assert!(
                vorgang_exists(&server, vorgang.api_id).await,
                "Deletion by electoral period also removed the unrelated Vorgang {}.",
                vorgang.api_id
            );
        }

        // 3. delete by parliament, which is a property of the stations, not of the Vorgang itself
        let response = bulk_delete(
            &server,
            APIScope::Admin,
            params::VorgangQueryFilters {
                p: Some(models::Parlament::By),
                ..Default::default()
            },
        )
        .await;
        assert_eq!(response, DeleteResponse::Success);
        assert!(
            !vorgang_exists(&server, bayern_landtag.api_id).await,
            "The Vorgang of the filtered parliament was not deleted."
        );
        assert!(
            vorgang_exists(&server, bundestag_new_wp.api_id).await,
            "Deletion by parliament also removed the Vorgang of another parliament."
        );

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }

    #[tokio::test]
    async fn test_vorgang_get_order_param_parsing() {
        let mut scenario = TestSetup::new("test_vorgang_get_order_param_parsing").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let client = crate::testing::TestClient::new(Arc::clone(&server)).await;

        for order in ["asc", "desc"] {
            let rsp = client
                .get(&format!("/api/v2/vorgang?order={order}"), &[])
                .await;
            assert_eq!(rsp.status, 204, "order={order}: {rsp:?}");
        }
        for order in ["sideways", "ASC", "Descending", ""] {
            let rsp = client
                .get(&format!("/api/v2/vorgang?order={order}"), &[])
                .await;
            assert_eq!(rsp.status, 400, "order={order}: {rsp:?}");
        }

        drop(client);
        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn test_vorgang_get_paging_order_filters() {
        use crate::testing::{TestClient, assert_filters, assert_paging_and_order};
        use models::enumerations::{Ressort, Sachgebiet};
        use models::{Parlament, Vorgangstyp};
        let mut scenario = TestSetup::new("test_vorgang_get_paging_order_filters").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let vg = |n: u128, typ, p, wp| test_vorgang(uuid::Uuid::from_u128(n), typ, p, wp);
        let v1 = models::Vorgang {
            initiatoren: vec![models::Autor {
                person: Some("Anna Alpha".to_owned()),
                organisation: "Fraktion Eins".to_owned(),
                fachgebiet: Some("Ofenbau".to_owned()),
                lobbyregister: None,
            }],
            ressort: Some(Ressort::Arbeit),
            ..vg(1, Vorgangstyp::BuZustimmungInibreg, Parlament::Bt, 20)
        };
        let v2 = vg(2, Vorgangstyp::BuZustimmungInibreg, Parlament::Bt, 21);
        let v3 = vg(3, Vorgangstyp::GgLandParl, Parlament::By, 20);
        let v4 = models::Vorgang {
            sachgebiete: vec![Sachgebiet::Wahlen],
            ..vg(4, Vorgangstyp::BuZustimmungInibreg, Parlament::Bt, 20)
        };
        // one transaction each, so their modification timestamps (= list order) are distinct
        for v in [&v1, &v2, &v3, &v4] {
            put_vorgang(&server, v).await;
        }
        let client = TestClient::new(Arc::clone(&server)).await;
        let id = |v: &models::Vorgang| v.api_id;
        let (v1, v2, v3, v4) = (v1.api_id, v2.api_id, v3.api_id, v4.api_id);

        assert_paging_and_order(
            &client,
            "/api/v2/vorgang?p=BT&expand=true",
            &[v1, v2, v4],
            id,
        )
        .await;
        assert_filters(
            &client,
            "/api/v2/vorgang",
            &[
                ("wp=21", &[v2][..]),
                ("vgtyp=gg-land-parl", &[v3]),
                ("person=ALPHA&org=eins&fach=ofen", &[v1]),
                ("rt=Arbeit", &[v1]),
                ("sg=1080", &[v4]),
                (
                    "since=2023-01-01T00:00:00Z&until=2025-01-01T00:00:00Z&p=BY",
                    &[v3],
                ),
                ("since=2025-01-01T00:00:00Z", &[]),
                ("person=&org=&fach=&wp=20", &[v1, v3, v4]),
            ],
            id,
        )
        .await;

        drop(client);
        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn test_single_vorgang_deletion_logged() {
        let mut scenario = TestSetup::new("test_vorgang_delete_tombstone_logging").await;
        let server = Arc::new(scenario.server.take().expect("expected a server value"));
        let claim = APIScope::Admin;
        let bundestag_new_wp = test_vorgang(
            uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeef0021"),
            models::Vorgangstyp::BuZustimmungInibreg,
            models::Parlament::Bt,
            21,
        );
        put_vorgang(&server, &bundestag_new_wp).await;
        let path_params = ApiIdPathParam {
            api_id: bundestag_new_wp.api_id,
        };
        assert_eq!(
            super::vorgang_delete(
                Claims(claim, 1),
                Path(path_params),
                State(Arc::clone(&server)),
            )
            .await,
            DeleteResponse::Success,
            "failed to delete"
        );

        let deleted = match db::retrieve::tombstone::get_deleted_vorgang_since(
            &server.sqlx_db,
            chrono::DateTime::<Utc>::from_timestamp_secs(0).expect("start of time should exist"),
        )
        .await
        {
            Ok(deleted) => deleted,
            Err(e) => {
                panic!("failed to get deleted {e}");
            }
        };
        assert_eq!(deleted.len(), 1);
        assert_eq!(
            *deleted.first().expect("len is checked"),
            bundestag_new_wp.api_id
        );

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn test_single_vorgang_no_deletion_not_logged() {
        let mut scenario = TestSetup::new("test_vorgang_no_delete_tombstone_not_logging").await;
        let server = Arc::new(scenario.server.take().expect("expected a server value"));
        let claim = APIScope::Admin;
        let bundestag_new_wp = test_vorgang(
            uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeef0021"),
            models::Vorgangstyp::BuZustimmungInibreg,
            models::Parlament::Bt,
            21,
        );
        put_vorgang(&server, &bundestag_new_wp).await;
        let path_params = ApiIdPathParam {
            api_id: uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeef0022"),
        };
        assert_eq!(
            super::vorgang_delete(
                Claims(claim, 1),
                Path(path_params),
                State(Arc::clone(&server)),
            )
            .await,
            DeleteResponse::Success,
            "failed to delete"
        );

        let deleted = match db::retrieve::tombstone::get_deleted_vorgang_since(
            &server.sqlx_db,
            chrono::DateTime::<Utc>::from_timestamp_secs(0).expect("start of time should exist"),
        )
        .await
        {
            Ok(deleted) => deleted,
            Err(e) => {
                panic!("failed to get deleted {e}");
            }
        };
        assert_eq!(deleted.len(), 0);

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
    #[tokio::test]
    #[traced_test]
    async fn test_vorgang_level_warn() {
        let mut scenario = TestSetup::new("test_vorgang_level_warn").await;
        let server = Arc::new(scenario.server.take().expect("expected a server value"));
        let claim = APIScope::Admin;

        for _ in 1..server.config.tombstone_warn_limit {
            let bundestag_new_wp = test_vorgang(
                uuid::Uuid::now_v7(),
                models::Vorgangstyp::BuZustimmungInibreg,
                models::Parlament::Bt,
                21,
            );
            put_vorgang(&server, &bundestag_new_wp).await;
            let path_params = ApiIdPathParam {
                api_id: bundestag_new_wp.api_id,
            };
            assert_eq!(
                super::vorgang_delete(
                    Claims(claim, 1),
                    Path(path_params),
                    State(Arc::clone(&server)),
                )
                .await,
                DeleteResponse::Success,
                "failed to delete"
            );
            assert!(!logs_contain("Tombstone tables reached limits"));
        }
        let bundestag_new_wp = test_vorgang(
            uuid::Uuid::now_v7(),
            models::Vorgangstyp::BuZustimmungInibreg,
            models::Parlament::Bt,
            21,
        );
        put_vorgang(&server, &bundestag_new_wp).await;
        let path_params = ApiIdPathParam {
            api_id: bundestag_new_wp.api_id,
        };
        assert_eq!(
            super::vorgang_delete(
                Claims(claim, 1),
                Path(path_params),
                State(Arc::clone(&server)),
            )
            .await,
            DeleteResponse::Success,
            "failed to delete"
        );
        assert!(logs_contain("Tombstone tables reached limits"));

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
}
