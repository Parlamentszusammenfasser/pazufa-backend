use crate::PazufaServer;
use axum::Extension;
use axum::extract::{Path, Query, State};
use axum::response::Json;
use pazufa_backend_lib::api::auth::{self as libauth, Claims, KeytagListing};
use pazufa_backend_lib::api::{AuthListingGetResponse, DeleteResponse};
use pazufa_backend_lib::db::retrieve::auth::get_api_key_metadata;
use pazufa_models::auth::{APIKeyCreate, Argon2KeyGenerator};
use pazufa_models::params::HeaderParams;
use pazufa_models::{APIKey, APIScope, KeyTag, params};
use sqlx::PgExecutor;
use std::sync::Arc;
use tracing::{debug, warn};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

#[derive(OpenApi)]
#[openapi(
    paths(
        auth_post,
        auth_delete,
        auth_status,
        auth_rotate,
        auth_listing,
        auth_listing_keytag
    ),
    components(schemas(KeytagListing))
)]
pub(super) struct AuthApi;

pub(super) fn router() -> OpenApiRouter<Arc<PazufaServer>> {
    OpenApiRouter::new()
        .routes(routes!(auth_delete))
        .routes(routes!(auth_post))
        .routes(routes!(auth_status,))
        .routes(routes!(auth_rotate,))
        .routes(routes!(auth_listing,))
        .routes(routes!(auth_listing_keytag,))
}

/// Entry point to create a new key with a given scope
/// returns the key as plain string
#[utoipa::path(
        post,
        path = "",
        tag = "Authentifizierung",
        request_body=APIKeyCreate,
        responses(libauth::AuthPostResponse)
    )]
#[tracing::instrument(skip_all, fields(claim=%scope))]
async fn auth_post(
    Extension(Claims(scope, index)): Extension<Claims>,
    State(api_impl): State<Arc<PazufaServer>>,
    Json(body): Json<APIKeyCreate>,
) -> libauth::AuthPostResponse {
    async fn inner_with_result(
        server: &PazufaServer,
        claims: &Claims,
        body: &APIKeyCreate,
    ) -> pazufa_backend_lib::Result<String> {
        let key: APIKey<Argon2KeyGenerator> = pazufa_backend_lib::db::auth::create_apikey(
            claims.1,
            body.scope,
            body.expires_at,
            body.keytag_prefix.as_deref(),
            &server.sqlx_db,
        )
        .await?;
        Ok(key.to_string())
    }

    match inner_with_result(api_impl.as_ref(), &Claims(APIScope::KeyAdder, index), &body).await {
        Ok(key) => libauth::AuthPostResponse::KeyCreated(key),
        Err(e) => {
            debug!("Error in auth_post: {e}");
            libauth::AuthPostResponse::Error(e.to_string())
        }
    }
}

#[utoipa::path(
    get,
    path = "/status",
    tag = "Authentifizierung",
    description = "Get some information about your own key",
    responses(libauth::AuthStatusResponse)
)]
#[tracing::instrument(skip_all)]
async fn auth_status(
    Extension(claims): Extension<Claims>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> libauth::AuthStatusResponse {
    async fn inner<'e, E: PgExecutor<'e>>(
        key_idx: i32,
        ex: E,
    ) -> anyhow::Result<libauth::AuthStatusResponse> {
        let metadata = get_api_key_metadata(key_idx, ex).await?;
        Ok(libauth::AuthStatusResponse::Status {
            expires_at: metadata.expires_at,
            scope: metadata.scope,
            is_being_rotated: metadata.is_being_rotated(),
        })
    }
    inner(claims.1, &api_impl.sqlx_db)
        .await
        .unwrap_or_else(|error| {
            debug!("Could not retrieve Auth Status: {error}");
            libauth::AuthStatusResponse::Error(error.to_string())
        })
}

/// `AuthRotate` - POST /api/v1/auth/rotate
/// Endpoint to rotate your own key for a fresh one. The old key is valid for a certain transition
/// period after which it automatically invalidates. If called repeatedly it makes sure that only
/// ever a maximum of two (1) keys is valid, a maximum of one of which is in rotation.
/// This endpoint requires authentication.
/// # Security
/// There should always ever be at most two keys in an active rotation relationship (`rotated_for!=NULL` && `deleted_by!=NULL`)
/// And the rotation date must never be expanded, otherwise you can just prolong your old key's life indefinitely
///
/// Names: `old_key`: The key that the request has been authenticated with
/// `new_key`: the key that is created and succeeds `old_key`
/// `some_key`: Any key in the database
/// Cases:
/// 0. `old_key.rotated_for` != None  => SET `old_key.rotated_for.deleted_by=himself`, `old_key.rotated_for=new_key`,
/// 1. `some_key.rotated_for=old_key` => `some_key.deleted_by=some_key`, `old_key.rotated_for=new_key`
#[utoipa::path(
    post,
    path = "/rotate",
    tag = "Authentifizierung",
    description = "Key rotation endpoint for creating a new API key while maintaining the existing one for a transition period of one day.  The old key remains valid until the specified rotation_complete_date, after which it is automatically revoked. Rotates only the own key if it is not invalid.",
    responses(libauth::AuthRotateResponse)
)]
async fn auth_rotate(
    Extension(claims): Extension<Claims>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> libauth::AuthRotateResponse {
    libauth::auth_rotate(Arc::clone(&api_impl).as_ref(), &claims)
        .await
        .unwrap_or_else(|why| {
            debug!("Error rotating: {why}");
            libauth::AuthRotateResponse::Error(why.to_string())
        })
}

#[tracing::instrument(skip_all)]
#[utoipa::path(
    delete,
    path = "",
    tag = "Authentifizierung",
    description = "Key adder interface for removing API keys from the system. Allows administrators and key management services to revoke access by deleting an existing API key.",
    params(params::ApiKeyDelete),
    responses(DeleteResponse)
)]
async fn auth_delete(
    HeaderParams(api_key_delete): HeaderParams<params::ApiKeyDelete>,
    Extension(claims): Extension<Claims>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> DeleteResponse {
    pazufa_backend_lib::db::delete::delete_apikey_by_keytag(
        claims.1,
        &api_key_delete.0,
        &api_impl.sqlx_db,
    )
    .await
    .map_or_else(
        |e| {
            warn!("Error: unable to delete key: {e}");
            DeleteResponse::Error(e.to_string())
        },
        |()| DeleteResponse::Success,
    )
}

/// Lists keytags that exist within the database. A keyadder-only feature.
#[utoipa::path(
    get,
    path = "/keys",
    tag = "Authentifizierung",
    params(params::ListingQueryParams),
    responses(AuthListingGetResponse<KeyTag>)
)]
#[tracing::instrument(skip_all)]
async fn auth_listing(
    Query(query_params): Query<params::ListingQueryParams>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> AuthListingGetResponse<KeyTag> {
    async fn inner(
        qp: params::ListingQueryParams,
        srv: Arc<PazufaServer>,
    ) -> anyhow::Result<AuthListingGetResponse<KeyTag>> {
        let mut tx = srv.sqlx_db.begin().await?;
        let (prp, body) = pazufa_backend_lib::db::retrieve::auth::get_paginated_keytags(
            qp.page,
            qp.per_page,
            qp.order,
            &mut tx,
        )
        .await?;
        tx.commit().await?;
        Ok(AuthListingGetResponse::Success {
            body,
            prp,
            path_prefix: "/api/v2/auth/keys",
        })
    }
    inner(query_params, Arc::clone(&api_impl))
        .await
        .unwrap_or_else(|e| {
            warn!("Error during auth_listing: {e}");
            AuthListingGetResponse::Error(e.to_string())
        })
}

/// Lists which objects were touched by the supplied keytag
#[tracing::instrument(skip_all)]
#[utoipa::path(
    get,
    path = "/keys/{keytag}",
    tag = "Authentifizierung",
    params(params::AuthListingKeytagPathParams),
    responses(libauth::AuthListingKeytagResponse)
)]
async fn auth_listing_keytag(
    Path(path_params): Path<params::AuthListingKeytagPathParams>,
    State(api_impl): State<Arc<PazufaServer>>,
) -> libauth::AuthListingKeytagResponse {
    match libauth::auth_listing_keytag(api_impl.as_ref(), &path_params).await {
        Ok(body) => libauth::AuthListingKeytagResponse::KeytagListing(body),
        Err(e) => {
            warn!("Unable to list keytag's actions: {e}");
            libauth::AuthListingKeytagResponse::Error(e.to_string())
        }
    }
}

#[cfg(test)]
mod test {
    use super::auth_delete;
    use crate::testing::TestSetup;
    use pazufa_backend_lib::api::auth::{self as libauth, Claims};
    use pazufa_backend_lib::api::{AuthListingGetResponse, DeleteResponse};
    use pazufa_backend_lib::db::auth::create_apikey;
    use pazufa_models::auth::{Argon2KeyGenerator, NoopKeyGenerator};
    use pazufa_models::params::HeaderParams;
    use pazufa_models::params::{self, ListingQueryParams};
    use pazufa_models::{APIKey, APIScope};
    use sqlx::PgExecutor;
    use std::sync::Arc;

    #[allow(unused, reason = "We want to model structs close to database model")]
    #[derive(sqlx::Type)]
    struct KeyRow {
        id: i32,
        created_by: i32,
        deleted_by: Option<i32>,
        key_hash: String,
        created_at: chrono::DateTime<chrono::Utc>,
        expires_at: chrono::DateTime<chrono::Utc>,
        last_used: Option<chrono::DateTime<chrono::Utc>>,
        scope: i32,
        algo: i32,
        rotated_for: Option<i32>,
        salt: Vec<u8>,
        keytag: String,
    }

    async fn fetch_key_row<'e, E: PgExecutor<'e>>(keytag: &str, ex: E) -> KeyRow {
        sqlx::query_as!(KeyRow, "SELECT * FROM api_keys WHERE keytag = $1", keytag)
            .fetch_one(ex)
            .await
            .expect("Failed to get key row.")
    }
    // DELETE /auth
    #[tokio::test]
    async fn test_revoke_key() {
        let mut scenario = TestSetup::new("test_revoke_key").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let key: APIKey<Argon2KeyGenerator> = pazufa_backend_lib::db::auth::create_apikey(
            1,
            APIScope::KeyAdder,
            None,
            None,
            &server.sqlx_db,
        )
        .await
        .expect("");
        let tag = key.keytag();
        let row = fetch_key_row(tag, &server.sqlx_db).await;
        assert_eq!(row.deleted_by, None);

        // delete successfully
        let rsp = auth_delete(
            HeaderParams(params::ApiKeyDelete(tag.to_owned())),
            axum::Extension(Claims(APIScope::KeyAdder, 1)),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;
        assert!(matches!(rsp, DeleteResponse::Success));
        let row = fetch_key_row(tag, &server.sqlx_db).await;
        assert_eq!(row.deleted_by, Some(1));

        // delete already deleted key
        auth_delete(
            HeaderParams(params::ApiKeyDelete(tag.to_owned())),
            axum::Extension(Claims(APIScope::KeyAdder, 1)),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;
        assert!(matches!(rsp, DeleteResponse::Success));
        let row = fetch_key_row(tag, &server.sqlx_db).await;
        assert_eq!(row.deleted_by, Some(1));

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }

    // GET /auth/status
    #[tokio::test]
    async fn test_auth_status_behaviour() {
        let mut scenario = TestSetup::new("test_auth_status_behaviour").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let expiry_date = chrono::Utc::now() + chrono::Duration::days(2);
        let original_key: APIKey<Argon2KeyGenerator> = pazufa_backend_lib::db::auth::create_apikey(
            1,
            APIScope::KeyAdder,
            Some(expiry_date),
            None,
            &server.sqlx_db,
        )
        .await
        .expect("");

        let original_key_idx = fetch_key_row(original_key.keytag(), &server.sqlx_db)
            .await
            .id;

        let resp = super::auth_status(
            axum::Extension(Claims(APIScope::KeyAdder, original_key_idx)),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;

        assert!(
            matches!(&resp, libauth::AuthStatusResponse::Status{scope, expires_at, is_being_rotated}
            if *expires_at - expiry_date < chrono::Duration::milliseconds(1) && *scope == APIScope::KeyAdder && !is_being_rotated),
            "Expected Successful response, got {resp:?}"
        );

        let fresh_key = super::auth_rotate(
            axum::Extension(Claims(APIScope::KeyAdder, original_key_idx)),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;
        let libauth::AuthRotateResponse::Created { new_api_key, .. } = fresh_key else {
            panic!()
        };

        let new_api_key: APIKey<NoopKeyGenerator> = APIKey::try_from(new_api_key).expect("");
        let fresh_key_index = fetch_key_row(new_api_key.keytag(), &server.sqlx_db)
            .await
            .id;
        let fresh_key_status = super::auth_status(
            axum::Extension(Claims(APIScope::KeyAdder, fresh_key_index)),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;
        assert!(
            matches!(fresh_key_status, libauth::AuthStatusResponse::Status { scope, is_being_rotated , ..} if !is_being_rotated && scope == APIScope::KeyAdder)
        );

        let key_status_rot = super::auth_status(
            axum::Extension(Claims(APIScope::KeyAdder, original_key_idx)),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;
        assert!(
            matches!(&key_status_rot, libauth::AuthStatusResponse::Status{scope, is_being_rotated, expires_at}
                if (*expires_at - chrono::Utc::now()) - chrono::Duration::days(1) < chrono::Duration::seconds(1) && *scope == APIScope::KeyAdder && *is_being_rotated),
            "Expected Successful response, got {key_status_rot:?}"
        );

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }

    // GET /auth/keys
    #[tokio::test]
    async fn test_list_keys() {
        let mut scenario = TestSetup::new("test_list_keys").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let mut keys = vec![];

        let kkey1: APIKey<Argon2KeyGenerator> =
            create_apikey(1, APIScope::KeyAdder, None, None, &server.sqlx_db)
                .await
                .expect("");
        let ckey: APIKey<Argon2KeyGenerator> =
            create_apikey(1, APIScope::Collector, None, None, &server.sqlx_db)
                .await
                .expect("");
        let kkey2: APIKey<Argon2KeyGenerator> =
            create_apikey(1, APIScope::KeyAdder, None, None, &server.sqlx_db)
                .await
                .expect("");

        let akey: APIKey<Argon2KeyGenerator> =
            create_apikey(1, APIScope::Admin, None, None, &server.sqlx_db)
                .await
                .expect("");

        keys.push(kkey1);
        keys.push(ckey);
        keys.push(kkey2);
        keys.push(akey);
        // ------------------------------------------------------------------------------------------------------------
        let response = super::auth_listing(
            axum::extract::Query(ListingQueryParams::default()),
            axum::extract::State(Arc::clone(&server)),
        )
        .await;
        match response {
            AuthListingGetResponse::Success { body, .. } => {
                let mut bodykeys: Vec<_> = body
                    .iter()
                    .map(|x| {
                        x.as_str()
                            .strip_prefix("\"")
                            .unwrap_or(x.as_str())
                            .strip_suffix("\"")
                            .unwrap_or(x.as_str())
                    })
                    .collect();
                bodykeys.sort_unstable();
                let mut keys = keys
                    .iter()
                    .map(|x| x.keytag().to_owned())
                    .chain(vec!["total-nutzlos".to_string()].drain(..))
                    .collect::<Vec<_>>();
                keys.sort();
                assert_eq!(keys, bodykeys);
            }
            _ => unreachable!("unreachable"),
        }

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }

    // GET /auth/keys?order=...
    #[tokio::test]
    async fn test_list_keys_order() {
        let mut scenario = TestSetup::new("test_list_keys_order").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));

        // created in reverse expiry order, so creation order and expiry order disagree
        let now = chrono::Utc::now();
        let mut by_expiry = vec![];
        for days in [30u64, 20, 10] {
            let key: APIKey<Argon2KeyGenerator> = create_apikey(
                1,
                APIScope::Collector,
                now.checked_add_days(chrono::Days::new(days)),
                None,
                &server.sqlx_db,
            )
            .await
            .expect("Failed to create key");
            by_expiry.insert(0, key.keytag().to_owned());
        }

        let list = |order: params::ListOrder, per_page: u32| {
            let server = Arc::clone(&server);
            async move {
                let mut pages: Vec<Vec<String>> = vec![];
                for page in 1.. {
                    let response = super::auth_listing(
                        axum::extract::Query(ListingQueryParams {
                            page: Some(page),
                            per_page: Some(per_page),
                            order,
                            ..Default::default()
                        }),
                        axum::extract::State(Arc::clone(&server)),
                    )
                    .await;
                    let AuthListingGetResponse::Success { body, prp, .. } = response else {
                        panic!("Expected success on page {page}, got {response:?}");
                    };
                    pages.push(
                        body.iter()
                            .map(|x| x.as_str().trim_matches('"').to_owned())
                            .collect(),
                    );
                    if page >= prp.x_total_pages {
                        break;
                    }
                }
                pages
            }
        };

        // ascending: soonest expiry first
        let asc = list(params::ListOrder::Ascending, 256).await;
        assert_eq!(asc.len(), 1);
        let asc = asc.concat();
        let mine: Vec<_> = asc
            .iter()
            .filter(|k| by_expiry.contains(k))
            .cloned()
            .collect();
        assert_eq!(mine, by_expiry);
        assert_eq!(list(params::ListOrder::default(), 256).await.concat(), asc);

        let desc = list(params::ListOrder::Descending, 256).await.concat();
        let reversed: Vec<_> = asc.iter().rev().cloned().collect();
        assert_eq!(desc, reversed);

        // ordering applies to the whole result set, not to each page
        assert_eq!(list(params::ListOrder::Ascending, 2).await.concat(), asc);
        assert_eq!(
            list(params::ListOrder::Descending, 2).await.concat(),
            reversed
        );

        let mut server = Arc::into_inner(server);
        scenario.server = server.take();
        scenario.teardown().await;
    }
}
