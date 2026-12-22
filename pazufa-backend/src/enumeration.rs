use axum::extract::{Json, Path, Query, State};
use pazufa_backend_lib::PazufaServer;
use pazufa_backend_lib::api::auth::Claims;
use pazufa_backend_lib::api::{
    DeleteResponse, ListingGetResponse, PutResponse, misc as libmisc, misc_auth as libmisca,
};
use pazufa_models::{self as models, APIScope, EnumerationNames, params};
use std::sync::Arc;
use tracing::{debug, warn};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

#[derive(OpenApi)]
#[openapi(
    paths(enum_delete, enum_put, enum_get,),
    components(schemas(EnumerationNames))
)]
pub(super) struct EnumApi;

pub(super) fn router() -> OpenApiRouter<Arc<PazufaServer>> {
    OpenApiRouter::new().routes(routes!(enum_delete, enum_put, enum_get))
}

#[tracing::instrument(skip_all)]
#[utoipa::path(
    method(delete),
    path = "/{name}/{item}",
    tags = ["Miscellaneous", "Data-Administration"],
    security(("apiKey" = [  "admin", "keyadder"])),
    params(params::EnumDeletePathParams),
    responses(DeleteResponse)
)]
async fn enum_delete(
    claims: Claims,
    Path(path_params): Path<params::EnumDeletePathParams>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> DeleteResponse {
    // Authentication
    if !matches!(claims.0, APIScope::KeyAdder | APIScope::Admin) {
        debug!("Unauthorized access to enum_delete");
        return DeleteResponse::Unauth;
    }

    match libmisca::enum_delete(api_impl.as_ref(), &path_params).await {
        Ok(()) => DeleteResponse::Success,
        Err(e) => {
            warn!("Unable to delete enumeration data: {e}");
            DeleteResponse::Error(e.to_string())
        }
    }
}

#[tracing::instrument(skip_all)]
#[utoipa::path(
    put,
    path = "/{name}",
    description = "Administrative endpoint to add or update values in a specified enumeration type. Replaces the entire set of values for the enumeration.",
    tags = ["Miscellaneous", "Data-Administration"],
    security(("apiKey" = [  "admin", "keyadder"])),
    params(
        params::EnumPathParams
        ),
    request_body = models::ReplacementPutRequest<String>,
    responses(PutResponse)
)]
async fn enum_put(
    claims: Claims,
    Path(path_params): Path<params::EnumPathParams>,
    State(api_impl): State<Arc<PazufaServer>>,
    Json(body): Json<models::ReplacementPutRequest<String>>,
) -> PutResponse {
    // Authentication

    if !matches!(claims.0, APIScope::KeyAdder | APIScope::Admin) {
        debug!("Not authorized");
        return PutResponse::Unauth;
    }

    libmisca::enum_put(api_impl.as_ref(), &path_params, &body)
        .await
        .unwrap_or_else(|e| {
            warn!("{e}");
            PutResponse::Error(e.to_string())
        })
}

#[tracing::instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/{name}",
    description = "Retrieves values from a specified enumeration type. Returns a list of valid values that can be used in other API operations, optionally filtered by a substring.",
    tags = ["Miscellaneous", "Unauthorisiert"],
    params(
        params::EnumQueryFilters,
        params::PaginationQueryParams,
        params::EnumPathParams
        ),
    responses(ListingGetResponse<String>)
)]
async fn enum_get(
    Path(path_params): Path<params::EnumPathParams>,
    Query(filters): Query<params::EnumQueryFilters>,
    Query(paginate): Query<params::PaginationQueryParams>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> ListingGetResponse<String> {
    libmisc::enum_get(api_impl.as_ref(), &path_params, &filters, &paginate)
        .await
        .unwrap_or_else(|e| {
            warn!("{e}");
            ListingGetResponse::Error(e.to_string())
        })
}

#[cfg(test)]
mod test {
    use crate::testing::{
        TestClient, TestSetup, assert_filters, assert_paging_and_order, authtesting, seed_objects,
    };
    use pazufa_models::APIScope;
    use pazufa_models::{self as models, params};
    use std::sync::Arc;

    #[tokio::test]
    async fn test_enum_put() {
        let mut scenario = TestSetup::new("test_enum_put").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let call_closure = |hm, server| async {
            super::enum_put(
                hm,
                axum::extract::Path(params::EnumPathParams {
                    name: models::EnumerationNames::Vgidtypen,
                }),
                axum::extract::State(server),
                axum::Json(models::ReplacementPutRequest {
                    objects: vec![],
                    replacing: vec![],
                }),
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
    async fn test_enum_delete() {
        let mut scenario = TestSetup::new("test_enum_delete").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        let call_closure = |hm, server| async {
            super::enum_delete(
                hm,
                axum::extract::Path(params::EnumDeletePathParams {
                    name: models::EnumerationNames::Vgidtypen,
                    item: String::new(),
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
    async fn test_enum_get_paging_order_filters() {
        let mut scenario = TestSetup::new("test_enum_get_paging_order_filters").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let client = TestClient::new(Arc::clone(&server)).await;

        let words = ["testwort-apfel", "testwort-birne", "testwort-citrus"];
        let base = "/api/v2/enumeration/schlagworte";
        seed_objects(&client, &server, base, &words).await;
        let id = |w: &String| w.clone();

        // the filter isolates the seeded values from those created by the migrations
        assert_paging_and_order(&client, &format!("{base}?contains=testwort"), &words, id).await;
        assert_filters(
            &client,
            base,
            &[
                ("contains=TESTWORT-B", &["testwort-birne"][..]),
                ("contains=gibtsnicht", &[]),
            ],
            id,
        )
        .await;
        // an empty filter is ignored
        let rsp = client
            .get(&format!("{base}?contains=&per_page=256"), &[])
            .await;
        assert!(
            words
                .iter()
                .all(|w| rsp.json::<Vec<String>>().contains(&(*w).to_owned())),
            "{rsp:?}"
        );

        drop(client);
        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
}
