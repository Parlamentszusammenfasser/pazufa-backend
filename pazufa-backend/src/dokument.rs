use crate::Result;
use anyhow::Context;
use axum::extract::{Json, Path, Query, State};
use axum::http::HeaderMap;
use pazufa_backend_lib::PazufaServer;
use pazufa_backend_lib::api::auth::Claims;
use pazufa_backend_lib::api::{
    DeleteResponse, GetSingleResponse, ListingGetResponse, PazufaOrFtmListingResponse, PutResponse,
    misc as libmisc, misc_auth as libmisca,
};
use pazufa_models::{
    self as models,
    enumerations::{APIScope, DokumentFormat, Mime},
    params,
};
use std::sync::Arc;
use tracing::{debug, warn};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

#[derive(OpenApi)]
#[openapi(
    paths(dokument_delete_id, dokument_put_id, dokument_get_by_id),
    components(schemas(DokumentFormat, Mime))
)]
pub(super) struct DokumentApi;

pub(super) fn router() -> OpenApiRouter<Arc<PazufaServer>> {
    OpenApiRouter::new()
        .routes(routes!(
            dokument_delete_id,
            dokument_put_id,
            dokument_get_by_id
        ))
        .routes(routes!(dokumente_get))
}

#[tracing::instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "/{api_id}",
    description = "Administrative endpoint to remove a document from the system. This operation cannot be undone and may affect other resources referencing this document.",
    tags = ["Miscellaneous", "Data-Administration"],
    security(("apiKey" = [  "admin", "keyadder"])),
    params(params::ApiIdPathParam),
    responses(DeleteResponse)
)]
async fn dokument_delete_id(
    claims: Claims,
    Path(path_params): Path<params::ApiIdPathParam>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> DeleteResponse {
    // Authentication

    if !matches!(claims.0, APIScope::KeyAdder | APIScope::Admin) {
        debug!("Not authorized");
        return DeleteResponse::Unauth;
    }
    async fn run(api_impl: Arc<PazufaServer>, path_params: params::ApiIdPathParam) -> Result<()> {
        let mut tx = api_impl
            .sqlx_db
            .begin()
            .await
            .context("Transaction Begin")?;
        if let Some(dbid) =
            pazufa_backend_lib::db::retrieve::dokument_dbid(path_params.api_id, &mut tx).await?
        {
            pazufa_backend_lib::db::delete::tombstone::log_bulk_delete_dokument(
                &[dbid],
                &mut *tx,
                &api_impl.config,
            )
            .await
            .context("Tombstone")?;
        }
        pazufa_backend_lib::db::delete::delete_dokument_by_api_id(path_params.api_id, &mut *tx)
            .await
            .context("Deletion")?;
        tx.commit().await.context("Transaction Commit")?;
        Ok(())
    }
    match run(api_impl, path_params).await {
        Ok(()) => DeleteResponse::Success,
        Err(e) => {
            warn!("Deletion of dokument failed: {e}");
            DeleteResponse::Error(e.to_string())
        }
    }
}
#[utoipa::path(
    put,
    path = "/{api_id}",
    description = "Administrative endpoint to upload or update documents for future reference. Creates a new document with the specified ID or replaces an existing one.",
    tags = ["Miscellaneous", "Data-Administration"],
    params(params::ApiIdPathParam),
    security(("apiKey" = ["admin", "keyadder"])),
    request_body = models::Dokument,
    responses(PutResponse)
)]
#[tracing::instrument(skip_all)]
async fn dokument_put_id(
    claims: Claims,
    Path(path_params): Path<params::ApiIdPathParam>,
    State(api_impl): State<Arc<PazufaServer>>,
    Json(body): Json<models::Dokument>,
) -> PutResponse {
    // Authentication
    if !matches!(claims.0, APIScope::KeyAdder | APIScope::Admin) {
        debug!("Not authorized");
        return PutResponse::Unauth;
    }

    libmisca::dokument_put_id(api_impl.as_ref(), claims.1, &path_params, &body)
        .await
        .unwrap_or_else(|e| {
            warn!("{e}");
            PutResponse::Error(e.to_string())
        })
}

#[utoipa::path(
    get,
    path = "",
    description = "Retrieves a Paginated list of documents from the Backend. Ordered by zp_modifiziert",
    tags = ["Miscellaneous", "Unauthorisiert"],
    params(
        params::IfModSince,
        params::ListingQueryParams,
        params::DocumentFormatParams,
        ),
    responses(
        PazufaOrFtmListingResponse
    )
)]
async fn dokumente_get(
    headers: HeaderMap,
    Query(format_param): Query<params::DocumentFormatParams>,
    Query(listing_params): Query<params::ListingQueryParams>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> PazufaOrFtmListingResponse {
    let fmt = format_param.format.unwrap_or(DokumentFormat::Pazufa);
    if fmt == DokumentFormat::FTM {
        return PazufaOrFtmListingResponse::NotImpl;
    }
    let ims = match params::IfModSince::try_from(headers.get(axum::http::header::IF_MODIFIED_SINCE))
    {
        Ok(thing) => thing,
        Err(e) => {
            debug!("{e}");
            return PazufaOrFtmListingResponse::BadReq;
        }
    };
    libmisc::dokumente_get_by_params(
        api_impl.as_ref(),
        fmt,
        listing_params,
        ims.if_modified_since,
    )
    .await
    .map_or_else(
        |e| {
            warn!("{e}");
            PazufaOrFtmListingResponse::Error(e.to_string())
        },
        |thing| match thing {
            ListingGetResponse::NotMod => PazufaOrFtmListingResponse::NotMod,
            ListingGetResponse::BadReq => PazufaOrFtmListingResponse::BadReq,
            ListingGetResponse::NoContent => PazufaOrFtmListingResponse::NoContent,
            ListingGetResponse::Error(e) => PazufaOrFtmListingResponse::Error(e),
            ListingGetResponse::Success {
                body,
                prp,
                path_prefix,
            } => PazufaOrFtmListingResponse::Pazufa {
                body,
                prp,
                path_prefix,
            },
        },
    )
}
#[utoipa::path(
    get,
    path = "/{api_id}",
    description =  "Retrieves a specific document by its unique identifier. Returns complete document data including title, full text, metadata, and author information. If called by admin or higher, this returns a list of last scrapers/collectors touching the object",
    tags = ["Miscellaneous", "Unauthorisiert"],
    params(
        params::IfModSince,
        params::ApiIdPathParam,
        params::DocumentFormatParams,
        ),
    responses(GetSingleResponse<models::Dokument>)
)]
#[tracing::instrument(skip_all)]
async fn dokument_get_by_id(
    headers: HeaderMap,
    Path(path_params): Path<params::ApiIdPathParam>,
    Query(q_params): Query<params::DocumentFormatParams>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> GetSingleResponse<models::Dokument> {
    if let Some(fmt) = q_params.format
        && fmt == DokumentFormat::FTM
    {
        return GetSingleResponse::NotImpl;
    }
    let ims = match params::IfModSince::try_from(headers.get(axum::http::header::IF_MODIFIED_SINCE))
    {
        Ok(thing) => thing,
        Err(e) => {
            debug!("{e}");
            return GetSingleResponse::BadReq;
        }
    };
    libmisc::dokument_get_by_id(api_impl.as_ref(), &ims, &path_params)
        .await
        .unwrap_or_else(|e| {
            warn!("{e}");
            GetSingleResponse::Error(e.to_string())
        })
}

#[cfg(test)]
mod test {
    use crate::testing::{TestSetup, authtesting};
    use axum::extract::{Path, Query, State};
    use axum::http::Uri;
    use chrono::{DateTime, Utc};
    use pazufa_backend_lib::api::auth::Claims;
    use pazufa_backend_lib::api::{DeleteResponse, PutResponse};
    use pazufa_models::enumerations::DokumentFormat;
    use pazufa_models::params::ApiIdPathParam;
    use pazufa_models::{self as models, params};
    use pazufa_models::{APIScope, Dokument};
    use std::sync::Arc;
    use tracing_test::traced_test;
    use uuid::Uuid;

    #[test]
    fn test_dokument_format_params_query_deserialization() {
        let uri: Uri = "http://example.com/dokument/id?format=ftm"
            .parse()
            .expect("static string");
        let result =
            Query::<params::DocumentFormatParams>::try_from_uri(&uri).expect("static string");
        assert_eq!(result.0.format, Some(DokumentFormat::FTM));

        let uri: Uri = "http://example.com/dokument/id?format=pazufa"
            .parse()
            .expect("static string");
        let result =
            Query::<params::DocumentFormatParams>::try_from_uri(&uri).expect("static string");
        assert_eq!(result.0.format, Some(DokumentFormat::Pazufa));

        let uri: Uri = "http://example.com/dokument/id"
            .parse()
            .expect("static string");
        let result =
            Query::<params::DocumentFormatParams>::try_from_uri(&uri).expect("static string");
        assert_eq!(result.0.format, None);

        let uri: Uri = "http://example.com/dokument/id?format=invalid"
            .parse()
            .expect("static string");
        assert!(
            Query::<params::DocumentFormatParams>::try_from_uri(&uri).is_err(),
            "unknown `format` value should fail to deserialize"
        );
    }

    #[tokio::test]
    async fn test_dokument_put() {
        let mut scenario = TestSetup::new("test_dok_put_id_auth").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let call_closure = |hm, server| async {
            super::dokument_put_id(
                hm,
                axum::extract::Path(params::ApiIdPathParam {
                    api_id: uuid::Uuid::nil(),
                }),
                axum::extract::State(server),
                axum::Json(models::Dokument::default()),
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
    async fn test_dokument_delete() {
        let mut scenario = TestSetup::new("test_dok_delete_auth").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let call_closure = |hm, server| async {
            super::dokument_delete_id(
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
            &[APIScope::KeyAdder, APIScope::Admin],
            call_closure,
            pazufa_backend_lib::api::DeleteResponse::Unauth,
        )
        .await;

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
    fn test_dokument(id: Uuid) -> Dokument {
        Dokument {
            api_id: Some(id),
            touched_by: vec![],
            drucksnr: None,
            typ: pazufa_models::Doktyp::Antwort,
            titel: "macht nichts".to_owned(),
            kurztitel: None,
            vorwort: None,
            volltext: "textvoll".to_owned(),
            zusammenfassung: None,
            zp_modifiziert: DateTime::from_timestamp_secs(0).expect("start of unix time exists"),
            zp_referenz: DateTime::from_timestamp_secs(0).expect("start of unix time exists"),
            zp_erstellt: None,
            link: "https://example.com".to_owned(),
            hash: pazufa_models::HashWrapper::Future(vec![]),
            meinung: None,
            schlagworte: vec![],
            autoren: vec![],
            subdoc_id: None,
        }
    }
    #[tokio::test]
    async fn test_single_dokument_deletion_logged() {
        let mut scenario = TestSetup::new("test_vorgang_delete_tombstone_logging").await;
        let server = Arc::new(scenario.server.take().expect("expected a server value"));
        let new_dok = test_dokument(uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeef0021"));

        let claim = APIScope::Admin;
        let path_params = ApiIdPathParam {
            api_id: new_dok.api_id.expect("test_dokument should set api id "),
        };
        let put_response = super::dokument_put_id(
            Claims(claim, 1),
            Path(path_params),
            State(Arc::clone(&server)),
            axum::Json(new_dok.clone()),
        )
        .await;
        assert_eq!(put_response, PutResponse::Success);
        let path_params = ApiIdPathParam {
            api_id: new_dok.api_id.expect("test_dokument should set api id "),
        };
        assert_eq!(
            super::dokument_delete_id(
                Claims(claim, 1),
                Path(path_params),
                State(Arc::clone(&server)),
            )
            .await,
            DeleteResponse::Success,
            "failed to delete"
        );

        let deleted = match pazufa_backend_lib::db::retrieve::tombstone::get_deleted_dokument_since(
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
            *deleted.first().expect("length checked"),
            new_dok.api_id.expect("test_dokument should set api id")
        );

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }

    #[tokio::test]
    async fn test_single_dokument_no_deletion_not_logged() {
        let mut scenario = TestSetup::new("test_vorgang_no_delete_tombstone_not_logging").await;
        let server = Arc::new(scenario.server.take().expect("expected a server value"));
        let new_dok = test_dokument(uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeef0021"));

        let claim = APIScope::Admin;
        let path_params = ApiIdPathParam {
            api_id: new_dok.api_id.expect("test_dokument should set api id "),
        };
        let put_response = super::dokument_put_id(
            Claims(claim, 1),
            Path(path_params),
            State(Arc::clone(&server)),
            axum::Json(new_dok.clone()),
        )
        .await;
        assert_eq!(put_response, PutResponse::Success);
        let path_params = ApiIdPathParam {
            api_id: uuid::uuid!("b18bde64-c0ff-eeee-ff0c-deadbeef0022"),
        };
        assert_eq!(
            super::dokument_delete_id(
                Claims(claim, 1),
                Path(path_params),
                State(Arc::clone(&server)),
            )
            .await,
            DeleteResponse::Success,
            "failed to delete"
        );

        let deleted = match pazufa_backend_lib::db::retrieve::tombstone::get_deleted_dokument_since(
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
    async fn test_dokument_level_warn() {
        let mut scenario = TestSetup::new("test_dokument_level_warn").await;
        let server = Arc::new(scenario.server.take().expect("expected a server value"));
        for _ in 1..server.config.tombstone_warn_limit {
            let new_dok = test_dokument(uuid::Uuid::now_v7());

            let claim = APIScope::Admin;
            let path_params = ApiIdPathParam {
                api_id: new_dok.api_id.expect("api id set above"),
            };
            let put_response = super::dokument_put_id(
                Claims(claim, 1),
                Path(path_params.clone()),
                State(Arc::clone(&server)),
                axum::Json(new_dok.clone()),
            )
            .await;
            assert_eq!(put_response, PutResponse::Success);
            assert_eq!(
                super::dokument_delete_id(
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
        let new_dok = test_dokument(uuid::Uuid::now_v7());

        let claim = APIScope::Admin;
        let path_params = ApiIdPathParam {
            api_id: new_dok.api_id.expect("api id set above"),
        };
        let put_response = super::dokument_put_id(
            Claims(claim, 1),
            Path(path_params.clone()),
            State(Arc::clone(&server)),
            axum::Json(new_dok.clone()),
        )
        .await;
        assert_eq!(put_response, PutResponse::Success);
        assert_eq!(
            super::dokument_delete_id(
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
