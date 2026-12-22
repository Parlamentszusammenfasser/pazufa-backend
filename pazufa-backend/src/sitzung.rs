use crate::{PazufaServer, Result};
use anyhow::Context;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderName};
use axum::response::Json;
use pazufa_backend_lib::api::auth::Claims;
use pazufa_backend_lib::api::sitzung::{self as libsitz, get_sitzung_by_parameter};
use pazufa_backend_lib::api::{
    DeleteResponse, GetSingleResponse, ListingGetResponse, PutResponse, find_applicable_date_range,
};
use pazufa_backend_lib::db::retrieve;
use pazufa_models::{self as models, APIScope, params};
use std::sync::Arc;
use tracing::{debug, warn};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

#[derive(OpenApi)]
#[openapi(paths(sitzung_delete, sid_put, s_get, s_get_by_id))]
pub(super) struct SitzungApi;

pub(super) fn router() -> OpenApiRouter<Arc<PazufaServer>> {
    OpenApiRouter::new()
        .routes(routes!(sitzung_delete))
        .routes(routes!(sid_put))
        .routes(routes!(s_get))
        .routes(routes!(s_get_by_id))
}

#[utoipa::path(
    delete,
    path = "/{api_id}",
    description = "Administrative endpoint to completely remove a parliamentary session from the system. This operation cannot be undone.",
    tags = ["Sitzung", "Data-Administration"],
    security(("apiKey" = [ "admin", "keyadder"])),
    params(params::ApiIdPathParam),
    responses(DeleteResponse)
)]
#[tracing::instrument(skip_all, fields(sid=%path_params.api_id))]
async fn sitzung_delete(
    claims: Claims,
    Path(path_params): Path<params::ApiIdPathParam>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> DeleteResponse {
    // Authentication
    if !matches!(claims.0, APIScope::Admin | APIScope::KeyAdder) {
        return DeleteResponse::Unauth;
    }
    async fn run(api_impl: Arc<PazufaServer>, path_params: params::ApiIdPathParam) -> Result<()> {
        let mut tx = api_impl
            .sqlx_db
            .begin()
            .await
            .context("Transaction Begin")?;

        if let Some(dbid) =
            pazufa_backend_lib::db::retrieve::sitzung_dbid(path_params.api_id, &mut tx).await?
        {
            pazufa_backend_lib::db::delete::tombstone::log_bulk_delete_sitzung(
                &[dbid],
                &mut *tx,
                &api_impl.config,
            )
            .await
            .context("Tombstone")?;
        }
        pazufa_backend_lib::db::delete::delete_sitzung_by_api_id(path_params.api_id, &mut *tx)
            .await
            .context("Deletion")?;

        tx.commit().await.context("Transaction Commit")?;
        Ok(())
    }
    match run(api_impl, path_params).await {
        Ok(()) => DeleteResponse::Success,
        Err(e) => {
            tracing::warn!("Failed to delete Sitzung: {e}");
            DeleteResponse::Error(e.to_string())
        }
    }
}

#[tracing::instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/{api_id}",
    description = "Administrative endpoint to directly set or replace a parliamentary session without merging or matching. Replaces the entire session data if it exists, or creates a new one if it doesn't.",
    tags = ["Sitzung", "Data-Administration"],
    security(("apiKey" = [  "admin", "keyadder"])),
    params(params::ApiIdPathParam),
    request_body(content_type = "application/json", content = models::Sitzung),
    responses(PutResponse)
)]
async fn sid_put(
    claims: Claims,
    Path(path_params): Path<params::ApiIdPathParam>,
    State(api_impl): State<Arc<PazufaServer>>,
    Json(body): Json<models::Sitzung>,
) -> PutResponse {
    // Authentication
    if !matches!(claims.0, APIScope::KeyAdder | APIScope::Admin) {
        return PutResponse::Unauth;
    }

    libsitz::sid_put(api_impl.as_ref(), &claims, &path_params, &body)
        .await
        .unwrap_or_else(|e| {
            warn!("Error: {e}");
            PutResponse::Error(e.to_string())
        })
}

/// Get Sitzung objects by filters
#[tracing::instrument(skip_all)]
#[utoipa::path(
    get,
    path = "",
    description = "Retrieves a filterable list of parliamentary sessions. Returns up to 64 sessions per request, which can be filtered by various criteria including time frame, parliament, and electoral period.",
    tags = ["Sitzung", "Unauthorisiert"],
    params(
        params::SGetQueryParams,
        params::PaginationQueryParams,
        params::IfModSince,
        params::RepresentationQueryParams,
    ),
    responses(ListingGetResponse<models::Sitzung>)
)]
async fn s_get(
    headers: HeaderMap,
    Query(filters): Query<params::SGetQueryParams>,
    Query(paginate): Query<params::PaginationQueryParams>,
    Query(repr): Query<params::RepresentationQueryParams>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> ListingGetResponse<models::Sitzung> {
    async fn inner(
        server: &PazufaServer,
        header_params: params::IfModSince,
        filters: params::SGetQueryParams,
        paginate: params::PaginationQueryParams,
        expand: bool,
    ) -> anyhow::Result<ListingGetResponse<models::Sitzung>> {
        let Some(range) =
            find_applicable_date_range(None, None, None, filters.since, filters.until, None)
        else {
            debug!(
                "Parameters were chosen such that the request is unsatisfiable: {:?}, ims={:?}",
                filters, header_params.if_modified_since
            );
            return Ok(ListingGetResponse::BadReq);
        };
        let params = retrieve::SitzungFilterParameters {
            ord: paginate.order,
            gremium_like: filters.gr,
            parlament: filters.p,
            if_mod_since: header_params.if_modified_since,
            wp: filters.wp,
            since: range.since,
            until: range.until,
            vgid: filters.vgid,
        };
        let mut tx = server.sqlx_db.begin().await?;
        Ok(get_sitzung_by_parameter(
            params,
            paginate.page,
            paginate.per_page,
            expand,
            "/api/v2/sitzung",
            &mut tx,
        )
        .await?)
    }
    // Header parameters
    let ims = match params::IfModSince::try_from(
        headers.get(HeaderName::from_static("if-modified-since")),
    ) {
        Ok(thing) => thing,
        Err(e) => {
            debug!("{e}");
            return ListingGetResponse::BadReq;
        }
    };

    inner(api_impl.as_ref(), ims, filters, paginate, repr.expand)
        .await
        .unwrap_or_else(|e| {
            warn!("{e}");
            ListingGetResponse::Error(e.to_string())
        })
}

#[tracing::instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/{api_id}",
    description = "Retrieves detailed information about a specific parliamentary session by its unique identifier. Returns complete session data including agenda items, documents, and metadata. If called by admin or higher, this returns a list of last scrapers/collectors touching the object",
    tags = ["Sitzung", "Unauthorisiert"],
    params(
        params::ApiIdPathParam,
        params::IfModSince,
        params::RepresentationQueryParams,
    ),
    responses(GetSingleResponse<models::Sitzung>)
)]
async fn s_get_by_id(
    headers: HeaderMap,
    Query(repr): Query<params::RepresentationQueryParams>,
    Path(path_params): Path<params::ApiIdPathParam>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> GetSingleResponse<models::Sitzung> {
    let ims = match params::IfModSince::try_from(
        headers.get(HeaderName::from_static("if-modified-since")),
    ) {
        Ok(thing) => thing,
        Err(e) => {
            debug!("{e}");
            return GetSingleResponse::BadReq;
        }
    };

    libsitz::s_get_by_id(api_impl.as_ref(), &ims, &path_params, repr.expand)
        .await
        .unwrap_or_else(|e| {
            warn!("{e}");
            GetSingleResponse::Error(e.to_string())
        })
}

#[cfg(test)]
mod test {
    use crate::testing::{
        TestClient, TestSetup, authtesting, rfc3339, seed_sitzungen, test_sitzung, tomorrow,
        yesterday,
    };
    use axum::extract::Path;
    use pazufa_backend_lib::api::PutResponse;
    use pazufa_backend_lib::api::auth::Claims;
    use pazufa_models::APIScope::Admin;
    use pazufa_models::params::{self, ApiIdPathParam};
    use pazufa_models::{self as models, APIScope};
    use std::sync::Arc;
    use tracing_test::traced_test;

    #[tokio::test]
    async fn test_auth_sid_put() {
        let mut scenario = TestSetup::new("test_auth_sid_put").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let call_closure = |hm, server| async {
            super::sid_put(
                hm,
                axum::extract::Path(params::ApiIdPathParam {
                    api_id: uuid::Uuid::nil(),
                }),
                axum::extract::State(server),
                axum::Json(pazufa_models::Sitzung::default()),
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
    async fn test_auth_sitzung_delete() {
        let mut scenario = TestSetup::new("test_auth_sitzung_delete").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let call_closure = |hm, server| async {
            super::sitzung_delete(
                hm,
                axum::extract::Path(params::ApiIdPathParam {
                    api_id: uuid::Uuid::nil(),
                }),
                axum::extract::State(server),
            )
            .await
        };
        authtesting(
            Arc::clone(&server),
            &[APIScope::Admin, APIScope::KeyAdder],
            call_closure,
            pazufa_backend_lib::api::DeleteResponse::Unauth,
        )
        .await;

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }

    #[tokio::test]
    async fn test_session_delete() {
        let mut scenario = TestSetup::new("test_session_delete").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let sitzung = pazufa_models::Sitzung {
            api_id: Some(uuid::uuid!("6142b111-f691-404d-aeff-521a7a530134")),
            ..pazufa_models::Sitzung::default()
        };

        // Test case: Input non-existing session
        let response = super::sid_put(
            pazufa_backend_lib::api::auth::Claims(APIScope::Admin, 1),
            axum::extract::Path(params::ApiIdPathParam {
                api_id: sitzung.api_id.expect("Failed"),
            }),
            axum::extract::State(Arc::clone(&server)),
            axum::Json(sitzung.clone()),
        )
        .await;
        assert!(matches!(response, PutResponse::Success));

        // Test cases for sitzung_delete:
        // Test case: Delete existing session with proper permissions
        let r = super::sitzung_delete(
            pazufa_backend_lib::api::auth::Claims(APIScope::Admin, 1),
            axum::extract::Path(params::ApiIdPathParam {
                api_id: sitzung.api_id.expect("Failed"),
            }),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;
        assert!(matches!(
            r,
            pazufa_backend_lib::api::DeleteResponse::Success
        ));

        // Test case: Delete non-existent session
        let r = super::sitzung_delete(
            pazufa_backend_lib::api::auth::Claims(APIScope::Admin, 1),
            axum::extract::Path(params::ApiIdPathParam {
                api_id: sitzung.api_id.expect("Failed"),
            }),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;
        assert!(matches!(
            r,
            pazufa_backend_lib::api::DeleteResponse::Success
        ));

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }

    #[tokio::test]
    #[traced_test]
    async fn test_s_get() {
        let mut scenario = TestSetup::new("test_s_get").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let client = TestClient::new(Arc::clone(&server)).await;

        let now = chrono::Utc::now();
        let sessions = [test_sitzung(now, 1), test_sitzung(now, 2)];
        seed_sitzungen(&client, &server, &sessions).await;

        // no filters
        let rsp = client.get("/api/v2/sitzung", &[]).await;
        assert_eq!(rsp.status, 200, "{rsp:?}");
        assert_eq!(rsp.header("x-total-count"), Some("2"), "{rsp:?}");
        assert!(rsp.header("link").is_some(), "{rsp:?}");
        let mut body = rsp.json::<Vec<models::Sitzung>>();
        body.sort_by_key(|s| s.nummer);
        assert_eq!(
            body.iter().map(|s| s.titel.clone()).collect::<Vec<_>>(),
            sessions.iter().map(|s| s.titel.clone()).collect::<Vec<_>>()
        );
        assert!(body.iter().all(|s| s.gremium == sessions[0].gremium));

        // expand does not change what is found
        let rsp = client.get("/api/v2/sitzung?expand=true", &[]).await;
        assert_eq!(rsp.status, 200, "{rsp:?}");
        assert_eq!(rsp.json::<Vec<models::Sitzung>>().len(), 2);

        // parliament and electoral period
        let rsp = client.get("/api/v2/sitzung?p=BT&wp=20", &[]).await;
        assert_eq!(rsp.status, 200, "{rsp:?}");
        assert_eq!(rsp.json::<Vec<models::Sitzung>>().len(), 2);
        let rsp = client.get("/api/v2/sitzung?p=BT&wp=19", &[]).await;
        assert_eq!(rsp.status, 204, "{rsp:?}");
        let rsp = client.get("/api/v2/sitzung?p=BR", &[]).await;
        assert_eq!(rsp.status, 204, "{rsp:?}");

        // committee name is matched as a case insensitive substring
        let rsp = client.get("/api/v2/sitzung?gr=tests", &[]).await;
        assert_eq!(rsp.status, 200, "{rsp:?}");
        assert_eq!(rsp.json::<Vec<models::Sitzung>>().len(), 2);
        let rsp = client.get("/api/v2/sitzung?gr=gibtsnicht", &[]).await;
        assert_eq!(rsp.status, 204, "{rsp:?}");
        // an empty committee filter is ignored
        let rsp = client.get("/api/v2/sitzung?gr=&p=BT", &[]).await;
        assert_eq!(rsp.status, 200, "{rsp:?}");
        assert_eq!(rsp.json::<Vec<models::Sitzung>>().len(), 2);

        // unknown vorgang
        let rsp = client
            .get(&format!("/api/v2/sitzung?vgid={}", uuid::Uuid::nil()), &[])
            .await;
        assert_eq!(rsp.status, 204, "{rsp:?}");

        // date range
        let since = yesterday(now);
        let until = tomorrow(now);
        let rsp = client
            .get(
                &format!(
                    "/api/v2/sitzung?since={}&until={}",
                    rfc3339(since),
                    rfc3339(until)
                ),
                &[],
            )
            .await;
        assert_eq!(rsp.status, 200, "{rsp:?}");
        let body = rsp.json::<Vec<models::Sitzung>>();
        assert_eq!(body.len(), 2);
        for s in body {
            assert!(
                s.termin >= since && s.termin <= until,
                "Found session outside requested date range: {s:?}"
            );
        }

        // since after until is unsatisfiable
        let rsp = client
            .get(
                &format!(
                    "/api/v2/sitzung?since={}&until={}",
                    rfc3339(until),
                    rfc3339(since)
                ),
                &[],
            )
            .await;
        assert_eq!(rsp.status, 400, "{rsp:?}");

        // since in the future
        let rsp = client
            .get(&format!("/api/v2/sitzung?since={}", rfc3339(until)), &[])
            .await;
        assert_eq!(rsp.status, 204, "{rsp:?}");

        drop(client);
        scenario.teardown().await;
    }

    #[tokio::test]
    #[traced_test]
    async fn test_s_get_paging_and_headers() {
        let mut scenario = TestSetup::new("test_s_get_paging_and_headers").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let client = TestClient::new(Arc::clone(&server)).await;

        let now = chrono::Utc::now();
        let sessions = [test_sitzung(now, 1), test_sitzung(now, 2)];
        seed_sitzungen(&client, &server, &sessions).await;
        let since = yesterday(now);
        let until = tomorrow(now);

        // pagination
        let rsp = client.get("/api/v2/sitzung?per_page=1", &[]).await;
        assert_eq!(rsp.status, 200, "{rsp:?}");
        assert_eq!(rsp.header("x-total-count"), Some("2"), "{rsp:?}");
        assert_eq!(rsp.header("x-per-page"), Some("1"), "{rsp:?}");
        let first = rsp.json::<Vec<models::Sitzung>>();
        assert_eq!(first.len(), 1);
        let rsp = client.get("/api/v2/sitzung?per_page=1&page=2", &[]).await;
        assert_eq!(rsp.status, 200, "{rsp:?}");
        let second = rsp.json::<Vec<models::Sitzung>>();
        assert_eq!(second.len(), 1);
        assert_ne!(first[0].nummer, second[0].nummer);

        // if-modified-since in the future
        let rsp = client
            .get("/api/v2/sitzung", &[("if-modified-since", &rfc3339(until))])
            .await;
        assert_eq!(rsp.status, 304, "{rsp:?}");

        // if-modified-since in the past
        let rsp = client
            .get("/api/v2/sitzung", &[("if-modified-since", &rfc3339(since))])
            .await;
        assert_eq!(rsp.status, 200, "{rsp:?}");
        assert_eq!(rsp.json::<Vec<models::Sitzung>>().len(), 2);

        // malformed if-modified-since
        let rsp = client
            .get("/api/v2/sitzung", &[("if-modified-since", "gestern")])
            .await;
        assert_eq!(rsp.status, 400, "{rsp:?}");

        // malformed query parameters
        let rsp = client.get("/api/v2/sitzung?p=XX", &[]).await;
        assert_eq!(rsp.status, 400, "{rsp:?}");
        let rsp = client.get("/api/v2/sitzung?vgid=keine-uuid", &[]).await;
        assert_eq!(rsp.status, 400, "{rsp:?}");

        drop(client);
        scenario.teardown().await;
    }

    /// Collects the session numbers of all pages of `url` (which must already contain a query string).
    async fn nummern_all_pages(client: &TestClient, url: &str, per_page: u32) -> Vec<Vec<u16>> {
        let mut pages = vec![];
        for page in 1.. {
            let rsp = client
                .get(&format!("{url}&per_page={per_page}&page={page}"), &[])
                .await;
            assert_eq!(rsp.status, 200, "{rsp:?}");
            let total_pages: u32 = rsp
                .header("x-total-pages")
                .and_then(|v| v.parse().ok())
                .unwrap_or_else(|| panic!("Missing x-total-pages header: {rsp:?}"));
            pages.push(
                rsp.json::<Vec<models::Sitzung>>()
                    .iter()
                    .map(|s| s.nummer)
                    .collect(),
            );
            if page >= total_pages {
                break;
            }
        }
        pages
    }

    #[tokio::test]
    #[traced_test]
    async fn test_s_get_order() {
        let mut scenario = TestSetup::new("test_s_get_order").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let client = TestClient::new(Arc::clone(&server)).await;

        let now = chrono::Utc::now();
        let sessions = [
            test_sitzung(now, 1),
            test_sitzung(now, 2),
            test_sitzung(now, 3),
        ];
        seed_sitzungen(&client, &server, &sessions).await;

        let base = "/api/v2/sitzung";
        let asc = nummern_all_pages(&client, &format!("{base}?expand=false"), 32).await;
        assert_eq!(asc, vec![vec![1, 2, 3]]);
        let asc = nummern_all_pages(&client, &format!("{base}?order=asc"), 32).await;
        assert_eq!(asc, vec![vec![1, 2, 3]]);
        let desc = nummern_all_pages(&client, &format!("{base}?order=desc"), 32).await;
        assert_eq!(desc, vec![vec![3, 2, 1]]);

        // ordering applies to the whole result set, not to each page
        let asc = nummern_all_pages(&client, &format!("{base}?order=asc"), 2).await;
        assert_eq!(asc, vec![vec![1, 2], vec![3]]);
        let desc = nummern_all_pages(&client, &format!("{base}?order=desc"), 2).await;
        assert_eq!(desc, vec![vec![3, 2], vec![1]]);

        let rsp = client.get(&format!("{base}?order=sideways"), &[]).await;
        assert_eq!(rsp.status, 400, "{rsp:?}");

        drop(client);
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn test_delete_session_logs() {
        let mut scenario = TestSetup::new("test_delete_session_logs").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let client = TestClient::new(Arc::clone(&server)).await;
        let now = chrono::Utc::now();
        let sessions = [test_sitzung(now, 1)];

        seed_sitzungen(&client, &server, &sessions).await;

        let path_params = ApiIdPathParam {
            api_id: sessions[0].api_id.expect("test session has api_id"),
        };
        super::sitzung_delete(
            Claims(Admin, 1),
            Path(path_params),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;

        let Ok(deleted) = pazufa_backend_lib::db::retrieve::tombstone::get_deleted_sitzung_since(
            &server.sqlx_db,
            chrono::DateTime::from_timestamp_secs(0).expect("start of unix"),
        )
        .await
        else {
            panic!("failed to get deleted");
        };
        assert_eq!(deleted.len(), 1);
        assert_eq!(
            *deleted.first().expect("len checked"),
            sessions[0].api_id.expect("test session has api id")
        );

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
    #[tokio::test]
    async fn test_no_delete_no_session_logs() {
        let mut scenario = TestSetup::new("test_no_delete_no_session_logs").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let client = TestClient::new(Arc::clone(&server)).await;
        let now = chrono::Utc::now();
        let sessions = [test_sitzung(now, 1)];

        seed_sitzungen(&client, &server, &sessions).await;

        let path_params = ApiIdPathParam {
            api_id: uuid::Uuid::now_v7(),
        };
        super::sitzung_delete(
            Claims(Admin, 1),
            Path(path_params),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;

        let Ok(deleted) = pazufa_backend_lib::db::retrieve::tombstone::get_deleted_sitzung_since(
            &server.sqlx_db,
            chrono::DateTime::from_timestamp_secs(0).expect("start of unix"),
        )
        .await
        else {
            panic!("failed to get deleted");
        };
        assert_eq!(deleted.len(), 0);

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
    #[tokio::test]
    #[traced_test]
    async fn test_sitzung_level_warn() {
        let mut scenario = TestSetup::new("test_sitzung_level_warn").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let client = TestClient::new(Arc::clone(&server)).await;
        for _ in 1..server.config.tombstone_warn_limit {
            let now = chrono::Utc::now();

            let mut sessions = [test_sitzung(now, 1)];
            sessions[0].api_id = Some(uuid::Uuid::now_v7());

            seed_sitzungen(&client, &server, &sessions).await;

            let path_params = ApiIdPathParam {
                api_id: sessions[0].api_id.expect("set above"),
            };
            super::sitzung_delete(
                Claims(Admin, 1),
                Path(path_params),
                axum::extract::State(Arc::clone(&server)),
            )
            .await;
            assert!(!logs_contain("Tombstone tables reached limits"));
        }
        let now = chrono::Utc::now();

        let mut sessions = [test_sitzung(now, 1)];
        sessions[0].api_id = Some(uuid::Uuid::now_v7());

        seed_sitzungen(&client, &server, &sessions).await;

        let path_params = ApiIdPathParam {
            api_id: sessions[0].api_id.expect("set above"),
        };
        super::sitzung_delete(
            Claims(Admin, 1),
            Path(path_params),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;
        assert!(logs_contain("Tombstone tables reached limits"));
        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
}
