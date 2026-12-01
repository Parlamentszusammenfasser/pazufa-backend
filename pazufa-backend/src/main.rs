#![cfg_attr(test, deny(unsafe_code))]
#![cfg_attr(test, allow(clippy::expect_used, reason = "testing is a free-for-all"))]
#![cfg_attr(not(test), forbid(unsafe_code))]

use anyhow::{Context, Result, bail};
use axum::{extract::DefaultBodyLimit, http::Method, middleware, routing::get};
use clap::Parser;
use pazufa_backend_lib::api::PazufaServer;
use pazufa_backend_lib::utils::replay;
use pazufa_backend_lib::utils::status::Statistics;
use pazufa_backend_lib::utils::telemetry::{HttpMetrics, TelemetryProviders, record_http_metrics};
use pazufa_backend_lib::utils::{shutdown_signal, tracing::Logging};
use pazufa_backend_lib::{Configuration, ReplayMode};
use pazufa_models::auth::{APIKey, Argon2KeyGenerator, generate_salt};
use pazufa_models::tracks::Tracks;
use sqlx::{PgTransaction, SqlSafeStr};
use std::process::exit;
use std::sync::Arc;
use tokio::net::TcpListener;
use tower_governor::{
    GovernorLayer, governor::GovernorConfigBuilder, key_extractor::GlobalKeyExtractor,
};
use tower_http::{
    compression::CompressionLayer, cors, decompression::RequestDecompressionLayer, limit,
};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};
use utoipa::OpenApi;
use utoipa_axum::router::OpenApiRouter;
use utoipa_swagger_ui::SwaggerUi;

mod auth;
mod authorization;
mod autoren;
mod dokument;
mod enumeration;
mod etag;
mod gremien;
mod kalender;
mod sitzung;
#[cfg(test)]
mod testing;
mod unauthentifiziert;
mod vorgang;

#[allow(unused, reason = "only has to be instantiated lazily")]
static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../migrations");

#[allow(clippy::needless_for_each, reason = "IT IS IN A FUCKING MACRO")]
mod openapi {
    use super::auth;
    use super::autoren;
    use super::dokument;
    use super::enumeration;
    use super::etag::Docs as EtagDocs;
    use super::gremien;
    use super::kalender;
    use super::sitzung;
    use super::vorgang;
    use pazufa_backend_lib::utils::status::SPEC_VERSION;
    use pazufa_models::params::{DegradationState, ListOrder};
    use utoipa::OpenApi;
    use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
    // initialize OpenAPI
    #[derive(OpenApi)]
    #[openapi(
    info(
        title= "Pazufa API",
        version = SPEC_VERSION,
        contact(email="info@pazufa.de"),
        license(name = "GPLv3", url = "https://www.gnu.org/licenses/gpl-3.0.en.html"),
        description = "Description of the PaZuFa API. 
        All listings that are returned by the server are sorted by:\n  
        1. last modification date, descending\n  
        2. if available: alphabetically by an identifier (e.g. a title)",
    ),
    external_docs(
        description = "Pazufa Wiki",
        url= "https://wiki.pazufa.de/"
    ),
    servers(
        (url="https://staging.api.pazufa.de/"),
        (url="https://api.pazufa.de/")
    ),
    nest(
        (path = "/api/v2/auth",             api = auth::AuthApi),
        (path = "/api/v2/autoren",          api = autoren::AutorenApi),
        (path = "/api/v2/dokument",         api = dokument::DokumentApi),
        (path = "/api/v2/enumeration",      api = enumeration::EnumApi),
        (path = "/api/v2/gremien",          api = gremien::GremienApi),
        (path = "/api/v2/kalender",         api = kalender::KalenderApi),
        (path = "/api/v2/sitzung",          api = sitzung::SitzungApi),
        (path = "/api/v2/vorgang",          api = vorgang::VorgangApi),
    ),
    modifiers(&Security, &EtagDocs),
    tags((name= "Vorgang",                  description= "Endpoints related to legislative processes"),
         (name= "Sitzung",                  description= "Endpoints related to parliamentary sessions"),
         (name= "Data-Administration",      description= "Endpoints used for data administrative purposes"),
         (name= "Collector-Schnittstellen", description= "Endpoints to be used by collectors"),
         (name= "Unauthorisiert",           description= "Endpoints that do not require authentication"),
         (name= "Authentifizierung",        description= "Endpoints related to API key management"),
         (name= "Miscellaneous",            description= "Endpoints managing objects which cannot exist without a more higher-up object (Documents, Enumeration values etc)")
    ),
    components(schemas(ListOrder, DegradationState))
)]
    pub struct PazufAPI;
    struct Security;
    impl utoipa::Modify for Security {
        fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
            if let Some(components) = openapi.components.as_mut() {
                components.add_security_scheme(
                "apiKey",
                SecurityScheme::ApiKey(
                    ApiKey::Header(
                        ApiKeyValue::with_description("X-API-KEY", 
                            "
        API key of the Collector.
        - Expires based on 'expires_at' field when created (if not specified, defaults to 1 year)
        - Can be revoked at any time by Authentication Admins (=keyadder level)

        API Key Rotation Policy:
        - Keys should be rotated at least every 90 days (recommended)
        - A transition period of 1 hour is supported during rotation where both old and new keys are valid
        - When rotating keys, use the /api/v2/auth/rotate endpoint rather than creating and deleting keys separately
        - During rotation, both keys remain valid until the rotation_complete_date is reached
        - After the rotation_complete_date, the old key is automatically invalidated")
                    )
                ),
            );
            }
        }
    }
}

async fn handle_root() -> impl axum::response::IntoResponse {
    let s = include_str!("index.html");
    (axum::http::StatusCode::OK, axum::response::Html(s))
}

async fn init_db_conn(config: &Configuration) -> Result<sqlx::PgPool> {
    let sqlx_db = sqlx::postgres::PgPoolOptions::new()
        .max_connections(config.db_connections_max)
        .min_connections(config.db_connections_min)
        .connect(&config.db_url)
        .await?;

    let mut available = false;
    for i in 0..14 {
        let r = sqlx_db.acquire().await;
        match r {
            Ok(_) => {
                available = true;
                break;
            }
            Err(sqlx::Error::PoolTimedOut) => {
                tracing::warn!("Connection to Database `{}` timed out", config.db_url);
            }
            _ => {
                let _ = r?;
            }
        }
        let milliseconds = 2i32.pow(i) as u64;
        tracing::info!("DB Unavailable, Retrying in {} ms...", milliseconds);
        tokio::time::sleep(std::time::Duration::from_millis(milliseconds)).await;
    }
    if !available {
        bail!("Server Connection failed after 10 retries");
    }
    tracing::debug!(
        "Started Database Pool (min {} / max {} connections)",
        config.db_connections_min,
        config.db_connections_max
    );
    sqlx::migrate!("../migrations/").run(&sqlx_db).await?;
    let record =
        sqlx::query!("SELECT current_database() as \"curr_db!\", current_user as \"curr_user!\"")
            .fetch_one(&sqlx_db)
            .await?;
    tracing::info!(
        "Healthy Database Connection to DB `{}` using `{}`",
        record.curr_db,
        record.curr_user
    );
    tracing::debug!("Executed Migrations");
    Ok(sqlx_db)
}

async fn initialize_master_key(key: &str, tx: &mut PgTransaction<'_>) -> Result<()> {
    let key: APIKey<Argon2KeyGenerator> = APIKey::try_from(key.to_owned())?;

    let salt = generate_salt();
    let mut salt_bytes = vec![0; salt.len()];
    let salt_bytes = salt.decode_b64(&mut salt_bytes)?;

    tracing::info!("Master key of this session has keytag {}", key.keytag());

    sqlx::query!(
        "INSERT INTO api_keys(key_hash, scope, created_by, salt, keytag, algo)
        VALUES
        ($1, 
            (SELECT id FROM api_scope WHERE value = 'keyadder' LIMIT 1), 
            (SELECT last_value FROM api_keys_id_seq), 
            $2, 
            $3,
            (SELECT id FROM hash_algorithm WHERE value = $4)
        )
        ON CONFLICT DO NOTHING;",
        key.hash(salt.as_salt())?,
        salt_bytes,
        key.keytag(),
        key.hash_algorithm().to_string()
    )
    .execute(&mut **tx)
    .await?;
    tracing::debug!("Master Key Created");
    Ok(())
}

#[allow(
    clippy::disallowed_methods,
    reason = "Needs fiddling with user creation, which does not support binding arguments"
)]
async fn initialize_readonly_user(pass: String, tx: &mut PgTransaction<'_>) -> Result<()> {
    const FORBIDDEN: &str = "[\"',=<>$§()]";
    if pass.contains(FORBIDDEN) {
        bail!("Error: password String contains any of a few forbidden characters: {FORBIDDEN}");
    }
    // DROP OWNED BY has no IF EXISTS variant, and a failed statement would poison
    // the whole transaction, so check for the role first
    let role_exists = sqlx::query_scalar!("SELECT 1 FROM pg_roles WHERE rolname = 'pazufa_ro' ")
        .fetch_optional(&mut **tx)
        .await?
        .is_some();
    if role_exists {
        tracing::debug!("pazufa_ro was found in db");
        sqlx::query(
            sqlx::AssertSqlSafe(format!("ALTER ROLE pazufa_ro WITH PASSWORD '{pass}'"))
                .into_sql_str(),
        )
        .execute(&mut **tx)
        .await?;
    } else {
        sqlx::query(
            sqlx::AssertSqlSafe(format!("CREATE USER pazufa_ro WITH PASSWORD '{pass}'"))
                .into_sql_str(),
        )
        .execute(&mut **tx)
        .await?;
    }

    sqlx::query!("GRANT SELECT ON ALL TABLES IN SCHEMA public TO pazufa_ro")
        .execute(&mut **tx)
        .await?;
    tracing::debug!("pazufa_ro was set to use supplied password");
    Ok(())
}

fn initialize_router(state: &Arc<PazufaServer>) -> Result<axum::Router> {
    let (iv, cnt) = (
        u64::from(state.config.req_limit_interval),
        state.config.req_limit_count,
    );

    let governor_config = GovernorConfigBuilder::default()
        .const_per_millisecond(iv)
        .const_burst_size(cnt)
        // NOTE: If anything that maintains more keys would be used, it would have to be
        // periodically cleaned up in a separate thread using
        // governer_config.limiter().retain_recent()
        .key_extractor(GlobalKeyExtractor)
        .finish();

    let rl_config = if let Some(governor_config) = governor_config {
        Arc::new(governor_config)
    } else if iv == 0 {
        bail!("Invalid configuration. REQUEST_LIMIT_INTERVAL is zero.");
    } else if cnt == 0 {
        bail!("Invalid configuration. REQUEST_LIMIT_COUNT is zero.");
    } else {
        bail!(
            "Unexpected error. GovernorConfig did not build correctly, even though config seems valid."
        )
    };
    let http_metrics_state = HttpMetrics::new();
    let rate_limiter = GovernorLayer::new(rl_config);
    let body_size_limit = 1024 * 1024 * 512; // 512 MB
    let request_size_limit = limit::RequestBodyLimitLayer::new(body_size_limit);
    let cors_layer = cors::CorsLayer::new()
        .allow_methods(vec![Method::GET])
        .allow_origin(cors::AllowOrigin::any())
        .expose_headers(tower_http::cors::Any)
        .allow_headers(tower_http::cors::Any);

    let compression_layer = CompressionLayer::new()
        .br(true)
        .deflate(true)
        .gzip(true)
        .zstd(true);
    let decompression_layer = RequestDecompressionLayer::new()
        .br(true)
        .deflate(true)
        .gzip(true)
        .zstd(true);

    let (router, api) = api_routes()?;
    let scope_table = authorization::ScopeTable::from_policy();

    Ok(router
        .merge(SwaggerUi::new("/api/v2").url("/openapi.json", api))
        // has to come after all routes, as it does not apply to those that are added later
        .route_layer(middleware::from_fn_with_state(
            (Arc::clone(state), Arc::new(scope_table)),
            authorization::middleware,
        ))
        .with_state(Arc::clone(state))
        .layer(DefaultBodyLimit::max(body_size_limit))
        .layer(request_size_limit)
        .layer(rate_limiter)
        .layer(cors_layer)
        // the two etag layers have to enclose the compression, see the `etag` module
        .layer(etag::HashLayer)
        .layer(compression_layer)
        .layer(etag::ConditionalLayer)
        .layer(decompression_layer)
        .layer(middleware::from_fn_with_state(
            http_metrics_state,
            record_http_metrics,
        )))
}

/// All documented API routes along with the specification that is served for them
fn api_routes() -> Result<(axum::Router<Arc<PazufaServer>>, utoipa::openapi::OpenApi)> {
    use utoipa::Modify;
    let (router, mut api) = OpenApiRouter::with_openapi(openapi::PazufAPI::openapi())
        .nest("/api/v2/auth", auth::router())
        .nest("/api/v2/autoren", autoren::router())
        .nest("/api/v2/dokument", dokument::router())
        .nest("/api/v2/enumeration", enumeration::router())
        .nest("/api/v2/gremien", gremien::router())
        .nest("/api/v2/kalender", kalender::router())
        .nest("/api/v2/sitzung", sitzung::router())
        .nest("/api/v2/vorgang", vorgang::router())
        .route("/", get(handle_root))
        .merge(unauthentifiziert::router())
        .split_for_parts();
    // nesting the routers replaces the operations `PazufAPI` already modified
    etag::Docs.modify(&mut api);
    authorization::apply_endpoint_policy(&mut api)?;
    Ok((router, api))
}

fn initialize_logging(config: &Configuration, telemetry_guard: &TelemetryProviders) -> Logging {
    let logging = Logging::new(
        config.error_log_path.clone().into(),
        config.object_log_path.as_ref().map(Into::into),
    );
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .with(logging.error_layer())
        .with(logging.object_log_layer())
        .with(telemetry_guard.tracing_layer_bridge())
        .init();
    logging
}

#[allow(clippy::disallowed_macros, reason = "Explicitly requested by user.")]
fn early_exits(config: &Configuration) -> Result<()> {
    if config.dump_config {
        println!("{config:#?}");
        exit(0);
    }
    if config.generate_key {
        let key: APIKey<Argon2KeyGenerator> = APIKey::default();
        println!("{key}");
        exit(0);
    }
    if config.dump_spec {
        let openapi = api_routes()?.1;
        println!(
            "{}",
            serde_json::to_string(&openapi)
                .unwrap_or_else(|_| panic!("Failed to parse  static struct"))
        );
        exit(0);
    }
    Ok(())
}

#[allow(
    clippy::disallowed_macros,
    reason = "Better exit error messages directly from main"
)]
#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();

    let config = Configuration::parse();
    early_exits(&config)?;

    let telemetry_guard = TelemetryProviders::new(&config)?;

    let logging = initialize_logging(&config, &telemetry_guard);
    tracing::debug!("Logging initialized");
    tracing::debug!("Configuration: {:?}", &config);

    if config.public_url.is_none() {
        tracing::warn!(
            "No public URL was specified. This is needed to create full URLs for RSS and Atom feeds. If this application runs behind a reverse proxy, provide a base URL X such that the / endpoint is reachable via X/ publicly."
        );
    }
    tracing::info!(
        "Public URL will be: {}",
        config
            .public_url
            .as_ref()
            .unwrap_or(&Configuration::PUBLIC_URL_DEFAULT.to_string())
    );

    let Some(ka_key) = &config.keyadder_key else {
        tracing::error!(
            "Unable to start service without a master key. Please provide one via `--keyadder-key` or via PAZUFA_KEYADDER_KEY"
        );
        return anyhow::Result::Err(anyhow::Error::msg(
            "Unable to start service without a master key. Please provide one via `--keyadder-key` or via PAZUFA_KEYADDER_KEY",
        ));
    };
    tracing::info!("Connecting to Database...");
    let sqlx_db = init_db_conn(&config).await?;

    tracing::info!("Parsing Tracks...");
    let tracks = Tracks::new(&config.track_path);

    tracing::info!("Checking for Version Upgrade...");
    if !matches!(config.replay_mode, ReplayMode::Skip) {
        Box::pin(replay::replay_all(config.replay_mode, &tracks, &sqlx_db)).await?;
    }

    tracing::info!("Starting the Initialisation...");
    let listener = TcpListener::bind(format!("{}:{}", config.host, config.port))
        .await
        .with_context(|| format!("Tried to bind to {}:{}", config.host, config.port))?;

    tracing::debug!("TCP Listener Started");

    // Run Key Administrative Functions

    let mut tx = sqlx_db.begin().await?;
    initialize_master_key(ka_key, &mut tx).await?;
    initialize_readonly_user(config.read_only_dbpass.clone(), &mut tx).await?;
    tx.commit().await?;
    tracing::debug!("Master Key initialized");
    tracing::debug!("DB RO User initialized");

    let statistics = Statistics::new(&config.track_path);
    let state = Arc::new(PazufaServer {
        sqlx_db,
        config,
        logging,
        statistics: Arc::new(statistics),
        #[cfg(feature = "track-validation")]
        tracks: Arc::new(tracks),
    });
    tracing::debug!("Server State Constructed");

    // Init Axum router
    let app = initialize_router(&state)?;

    tracing::debug!("Router Constructed");
    tracing::info!(
        "Starting Server on {}:{}",
        state.config.host,
        state.config.port
    );
    // Run the server with graceful shutdown
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    drop(telemetry_guard); // needs to be dropped AFTER the server has shut down. this line is only to ensure that won't be dropped accidentally beforehand
    Ok(())
}
