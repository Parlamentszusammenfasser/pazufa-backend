//! This module is intended to unify authorization failures for all endpoints and as such prevent
//! them from being called incorrectly.
//! If you ever add or remove a route, this module is enforced to stay up to date with the tests
//! below. Make sure to always explicitly set the access levels that can call any HTTP endpoint
//! The anatomy of this module is:
//! - the `POLICY` table, which contains a 'static listing of which method+path can be called by which
//!   authorization scope. NOTE that endpoints without restrictions must _also_ be explicitly set
//! - the `middleware` function, which implements the rules of the table and is called for each
//!   route before the handler
//! - `apply_endpoint_policy` function which also reads the table and adds the correct scopes to
//!   the openapi Operation (=path+method). This method is called once on startup in `api_routes()`
//!   and never again.

use anyhow::{Result, bail};
use axum::{
    extract::{FromRequestParts, MatchedPath, Request, State},
    http::{Method, StatusCode},
    middleware::Next,
    response::IntoResponse,
};
use pazufa_backend_lib::{PazufaServer, api::auth::Claims};
use pazufa_models::APIScope;
use pazufa_models::params::{HeaderParams, XAPIKey};
use std::collections::HashMap;
use std::sync::Arc;
use tracing::debug;
use utoipa::openapi::{OpenApi, security::SecurityRequirement};

/// Name of the security scheme the endpoints refer to in `security(("apiKey" = [...]))`
const SECURITY_SCHEME: &str = "apiKey";

/// Who is allowed to call an endpoint
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// Callable without an API key
    Public,
    /// Callable with a key that has one of these scopes
    Restricted(&'static [APIScope]),
}

const KEY_MANAGEMENT: Access = Access::Restricted(&[APIScope::KeyAdder]);
const ADMINISTRATION: Access = Access::Restricted(&[APIScope::KeyAdder, APIScope::Admin]);
const ANY_KEY: Access =
    Access::Restricted(&[APIScope::KeyAdder, APIScope::Admin, APIScope::Collector]);

/// Describes centrally which route may be called by whom. This is the source of truth for both the
/// [`middleware`] and the security attributes in the `OpenAPI` specification.
/// Every route of the server has to be listed with its full template, others are denied.
const POLICY: &[(Method, &str, Access)] = &[
    // not part of the API specification: landing page, specification and Swagger UI
    (Method::GET, "/", Access::Public),
    (Method::GET, "/openapi.json", Access::Public),
    (Method::GET, "/api/v2", Access::Public),
    (Method::GET, "/api/v2/", Access::Public),
    (Method::GET, "/api/v2/{*rest}", Access::Public),
    // unauthentifiziert.rs
    (Method::GET, "/api/v2/ping", Access::Public),
    (Method::GET, "/api/v2/status", Access::Public),
    // auth.rs
    (Method::POST, "/api/v2/auth", KEY_MANAGEMENT),
    (Method::DELETE, "/api/v2/auth", KEY_MANAGEMENT),
    (Method::GET, "/api/v2/auth/keys", KEY_MANAGEMENT),
    (Method::GET, "/api/v2/auth/keys/{keytag}", KEY_MANAGEMENT),
    (Method::GET, "/api/v2/auth/status", ANY_KEY),
    (Method::POST, "/api/v2/auth/rotate", ANY_KEY),
    // autoren.rs
    (Method::GET, "/api/v2/autoren", Access::Public),
    (Method::PUT, "/api/v2/autoren", ADMINISTRATION),
    (Method::DELETE, "/api/v2/autoren", ADMINISTRATION),
    // dokument.rs
    (Method::GET, "/api/v2/dokument", Access::Public),
    (Method::GET, "/api/v2/dokument/{api_id}", Access::Public),
    (Method::PUT, "/api/v2/dokument/{api_id}", ADMINISTRATION),
    (Method::DELETE, "/api/v2/dokument/{api_id}", ADMINISTRATION),
    // enumeration.rs
    (Method::GET, "/api/v2/enumeration/{name}", Access::Public),
    (Method::PUT, "/api/v2/enumeration/{name}", ADMINISTRATION),
    (
        Method::DELETE,
        "/api/v2/enumeration/{name}/{item}",
        ADMINISTRATION,
    ),
    // gremien.rs
    (Method::GET, "/api/v2/gremien", Access::Public),
    (Method::PUT, "/api/v2/gremien", ADMINISTRATION),
    (Method::DELETE, "/api/v2/gremien", ADMINISTRATION),
    // kalender.rs
    (Method::GET, "/api/v2/kalender", Access::Public),
    (
        Method::GET,
        "/api/v2/kalender/{parlament}/{datum}",
        Access::Public,
    ),
    (Method::PUT, "/api/v2/kalender/{parlament}/{datum}", ANY_KEY),
    // sitzung.rs
    (Method::GET, "/api/v2/sitzung", Access::Public),
    (Method::GET, "/api/v2/sitzung/{api_id}", Access::Public),
    (Method::PUT, "/api/v2/sitzung/{api_id}", ADMINISTRATION),
    (Method::DELETE, "/api/v2/sitzung/{api_id}", ADMINISTRATION),
    // vorgang.rs
    (Method::GET, "/api/v2/vorgang", Access::Public),
    (Method::PUT, "/api/v2/vorgang", ANY_KEY),
    (Method::DELETE, "/api/v2/vorgang", ADMINISTRATION),
    (Method::GET, "/api/v2/vorgang/{api_id}", Access::Public),
    (Method::PUT, "/api/v2/vorgang/{api_id}", ADMINISTRATION),
    (Method::DELETE, "/api/v2/vorgang/{api_id}", ADMINISTRATION),
];

/// The [`POLICY`], indexed for lookups by route
#[derive(Debug)]
pub struct ScopeTable(HashMap<&'static str, HashMap<Method, Access>>);

impl ScopeTable {
    #[must_use]
    pub fn from_policy() -> Self {
        let mut table: HashMap<_, HashMap<_, _>> = HashMap::new();
        for (method, path, access) in POLICY {
            table
                .entry(*path)
                .or_default()
                .insert(method.clone(), *access);
        }
        Self(table)
    }

    /// Looks up an endpoint by the route template, as provided by [`MatchedPath`].
    /// `None` means that the endpoint is not part of the policy and should be denied.
    /// NOTE that axum degrades HEAD requests to GET and drops the body if nothing special is
    /// implemented, and thus we also need to check that via the get path
    #[must_use]
    pub fn get(&self, method: &Method, path: &str) -> Option<&Access> {
        let methods = self.0.get(path)?;
        methods.get(method).or_else(|| {
            if method == Method::HEAD {
                methods.get(&Method::GET)
            } else {
                None
            }
        })
    }
    #[must_use]
    pub fn contains_path(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }
}

/// extract key claims, return if unauthenticated or trivially unauthorized:
/// See [`POLICY`] for which endpoint gets which access
pub async fn middleware(
    State((server, table)): State<(Arc<PazufaServer>, Arc<ScopeTable>)>,
    method: Method,
    matched_path: MatchedPath,
    req: Request,
    next: Next,
) -> impl IntoResponse {
    let scopes = match table.get(&method, matched_path.as_str()) {
        Some(Access::Public) => return next.run(req).await,
        Some(Access::Restricted(scopes)) => scopes,
        None if table.contains_path(matched_path.as_str()) => {
            debug!(
                endpoint=%matched_path.as_str(),
                method=%method,
                "Endpoint called with disallowed method",

            );
            return StatusCode::METHOD_NOT_ALLOWED.into_response();
        }
        None => {
            debug!(
                endpoint=%matched_path.as_str(),
                method=%method,
                "Unknown endpoint called but not marked in any way",
            );
            return StatusCode::FORBIDDEN.into_response();
        }
    };
    let (mut parts, body) = req.into_parts();
    let Ok(HeaderParams(key)) =
        HeaderParams::<XAPIKey>::from_request_parts(&mut parts, &server).await
    else {
        return (StatusCode::UNAUTHORIZED, "Missing X-API-Key header.").into_response();
    };
    let claims = match Claims::extract(&server, key).await {
        Ok(claims) => claims,
        Err(err) => return (StatusCode::UNAUTHORIZED, format!("{err}")).into_response(),
    };
    if !scopes.contains(&claims.0) {
        debug!(req = ?scopes, got =?claims.0, 
            endpoint=%matched_path.as_str(),
            method=%method,
            "Endpoint called with insufficient permission");
        return StatusCode::UNAUTHORIZED.into_response();
    }
    parts.extensions.insert(claims);
    next.run(Request::from_parts(parts, body)).await
}

/// This function runs at startup and goes through the openapi routing/method handler
/// list and adds a security policy to it based on the [`POLICY`]
/// # Errors
/// Fails if a documented endpoint is not part of the policy
pub fn apply_endpoint_policy(api: &mut OpenApi) -> Result<()> {
    let table = ScopeTable::from_policy();
    // item is the super-object over the get: post: delete: objects
    for (path, item) in &mut api.paths.paths {
        let operations = [
            (Method::HEAD, &mut item.head),
            (Method::GET, &mut item.get),
            (Method::PUT, &mut item.put),
            (Method::POST, &mut item.post),
            (Method::DELETE, &mut item.delete),
            (Method::PATCH, &mut item.patch),
            (Method::OPTIONS, &mut item.options),
            (Method::TRACE, &mut item.trace),
        ];
        // for all paths that exist (=contain some object)
        // if the operation (=path + method) exists
        // set the security scheme
        for (method, op) in operations {
            let Some(op) = op else { continue };
            op.security = match table.get(&method, path) {
                Some(Access::Public) => None,
                Some(Access::Restricted(scopes)) => Some(vec![SecurityRequirement::new(
                    SECURITY_SCHEME,
                    scopes.iter().map(ToString::to_string),
                )]),
                None => bail!(
                    "This Path/Method Combination is not Found in our Endpoint Access Policy Table: {method} {path}. This can happen when new handlers or routes of the axum router are added or removed. Please add a policy to the table in the crate::authorization module regarding who is allowed to access the module, or delete the corresponding policy."
                ),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod test {
    use super::{Access, POLICY};
    use crate::testing::{TestSetup, gen_all_keylevels};
    use axum::{
        body::Body,
        http::{Method, Request, StatusCode, header},
        response::Response,
    };
    use pazufa_backend_lib::{
        Configuration, PazufaServer,
        utils::{status::Statistics, tracing::Logging},
    };
    use pazufa_models::{APIScope, tracks::Tracks};
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use tower::ServiceExt;

    /// Every documented endpoint is part of the `POLICY`, and the `POLICY` contains nothing else
    /// but the explicitly undocumented routes.
    #[test]
    fn policy_covers_exactly_the_served_routes() {
        // routes that are served, but not part of the API specification
        let undocumented = [
            "GET /",
            "GET /openapi.json",
            "GET /api/v2",
            "GET /api/v2/",
            "GET /api/v2/{*rest}",
        ];

        let (_, api) = crate::api_routes().expect(
            "every endpoint with a corresponding axum handler has to have an access policy (=who can call the endpoint) assigned to it in the policy table on top of this file"
        );
        let api = serde_json::to_value(&api).expect("the specification is serializable");
        let mut served: BTreeSet<_> = undocumented.map(ToOwned::to_owned).into();
        for (path, item) in api["paths"].as_object().expect("there are paths") {
            for method in [
                "get", "head", "post", "put", "patch", "delete", "options", "trace",
            ] {
                if item.get(method).is_some() {
                    served.insert(format!("{} {path}", method.to_uppercase()));
                }
            }
        }

        let policy: BTreeSet<_> = POLICY
            .iter()
            .map(|(method, path, _)| format!("{method} {path}"))
            .collect();
        assert_eq!(policy.len(), POLICY.len(), "an endpoint is listed twice");
        assert_eq!(policy, served, "policy (left) and served routes (right)");
    }

    /// The router as used in production. The pool only connects when it is used, so requests that
    /// do not get as far as the database can be tested without one.
    fn production_router() -> axum::Router {
        let server = Arc::new(PazufaServer {
            sqlx_db: sqlx::PgPool::connect_lazy("postgres://localhost/unused").expect("valid url"),
            config: Configuration {
                req_limit_interval: 1,
                req_limit_count: 100,
                track_path: "tracks.toml".to_owned(),
                ..Default::default()
            },
            logging: Logging::new("testing_error.log".into(), None),
            tracks: Tracks::new("tracks.toml").into(),
            statistics: Statistics::new("tracks.toml").into(),
        });
        crate::initialize_router(&server).expect("the router is valid")
    }

    async fn call(router: &axum::Router, method: Method, uri: &str) -> Response {
        call_with_key(router, method, uri, None).await
    }

    async fn call_with_key(
        router: &axum::Router,
        method: Method,
        uri: &str,
        key: Option<&str>,
    ) -> Response {
        let mut request = Request::builder().method(method).uri(uri);
        if let Some(key) = key {
            request = request.header("x-api-key", key);
        }
        let request = request.body(Body::empty()).expect("valid request");
        let Ok(response) = router.clone().oneshot(request).await;
        response
    }

    /// These routes are registered by the Swagger UI and by hand, so nothing but this test notices
    /// if their templates do not match the policy anymore.
    #[tokio::test]
    async fn undocumented_routes_are_covered_by_policy() {
        let router = production_router();
        for (uri, status) in [
            ("/", StatusCode::OK),
            ("/openapi.json", StatusCode::OK),
            ("/api/v2", StatusCode::SEE_OTHER),
            ("/api/v2/", StatusCode::OK),
            ("/api/v2/swagger-ui.css", StatusCode::OK),
        ] {
            assert_eq!(
                call(&router, Method::GET, uri).await.status(),
                status,
                "{uri}"
            );
        }
    }

    /// Goes through the production router, as the 405 depends on how the middleware is layered.
    #[tokio::test]
    async fn wrong_method_is_not_allowed() {
        let router = production_router();

        // no API key is sent: the method is rejected before the credentials are looked at
        for (method, uri, allowed) in [
            // has public and restricted methods
            (Method::PATCH, "/api/v2/autoren", "GET,HEAD,PUT,DELETE"),
            // has restricted methods only
            (Method::GET, "/api/v2/auth", "POST,DELETE"),
            // the path is matched by its template
            (
                Method::POST,
                "/api/v2/dokument/some-id",
                "GET,HEAD,PUT,DELETE",
            ),
            // handlers of one module on different paths do not leak into each other
            (
                Method::DELETE,
                "/api/v2/enumeration/schlagworte",
                "GET,HEAD,PUT",
            ),
            (
                Method::GET,
                "/api/v2/enumeration/schlagworte/some-item",
                "DELETE",
            ),
        ] {
            let response = call(&router, method.clone(), uri).await;
            assert_eq!(
                response.status(),
                StatusCode::METHOD_NOT_ALLOWED,
                "{method} {uri}"
            );
            let allow = response.headers()[header::ALLOW]
                .to_str()
                .expect("the header is a string");
            assert_eq!(
                allow.split(',').collect::<BTreeSet<_>>(),
                allowed.split(',').collect::<BTreeSet<_>>(),
                "{method} {uri}"
            );
        }

        // the neighbouring cases keep their own status
        assert_eq!(
            call(&router, Method::POST, "/api/v2/auth").await.status(),
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            call(&router, Method::PATCH, "/does/not/exist")
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }

    /// Calls every endpoint of the `POLICY` through the production router, without a key and with a
    /// key of each scope. The requests have no body, no filters and refer to objects that do not
    /// exist, so the permitted ones may fail, but not because of missing authorization.
    /// NOTE that 403 is a valid answer for them: handlers use it to refuse empty filters.
    #[tokio::test]
    async fn scopes_are_enforced() {
        let mut scenario = TestSetup::new("test_scopes_are_enforced").await;
        let server = Arc::new(scenario.server.take().expect("Expected a server value"));
        let router = crate::initialize_router(&server).expect("the router is valid");
        let (collector, admin, keyadder) = gen_all_keylevels(&server)
            .await
            .expect("Failed to generate api keys");

        let callers = [
            (None, None),
            (Some(APIScope::Collector), Some(collector.as_str())),
            (Some(APIScope::Admin), Some(admin.as_str())),
            (Some(APIScope::KeyAdder), Some(keyadder.as_str())),
        ];

        for (method, path, access) in POLICY {
            let uri = path
                .replace("{api_id}", &uuid::Uuid::nil().to_string())
                .replace("{keytag}", "does-not-exist")
                .replace("{name}", "schlagworte")
                .replace("{item}", "does-not-exist")
                .replace("{parlament}", "BT")
                .replace("{datum}", "2020-01-01")
                .replace("{*rest}", "swagger-ui.css");
            assert!(!uri.contains('{'), "{uri} has an unknown path parameter");

            // HEAD is served by the GET handlers and has to be treated the same
            let methods = if method == Method::GET {
                vec![Method::GET, Method::HEAD]
            } else {
                vec![method.clone()]
            };
            for method in methods {
                for (scope, key) in callers {
                    let permitted = match access {
                        Access::Public => true,
                        Access::Restricted(scopes) => scope.is_some_and(|s| scopes.contains(&s)),
                    };
                    let status = call_with_key(&router, method.clone(), &uri, key)
                        .await
                        .status();
                    if permitted {
                        assert!(
                            ![
                                StatusCode::UNAUTHORIZED,
                                StatusCode::METHOD_NOT_ALLOWED,
                                StatusCode::TOO_MANY_REQUESTS,
                            ]
                            .contains(&status),
                            "{method} {path} has to be callable as {scope:?}, but returned {status}"
                        );
                    } else {
                        assert_eq!(
                            status,
                            StatusCode::UNAUTHORIZED,
                            "{method} {path} as {scope:?}"
                        );
                    }
                }
            }
        }
        scenario.teardown().await;
    }
}
