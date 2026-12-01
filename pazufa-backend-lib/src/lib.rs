#![cfg_attr(
    test,
    allow(clippy::expect_used, reason = "all is fair in love, war and testing")
)]
#![cfg_attr(
    test,
    allow(
        clippy::arithmetic_side_effects,
        reason = "all is fair in love, war and testing"
    )
)]
#![cfg_attr(
    test,
    allow(clippy::unwrap_used, reason = "all is fair in love, war and testing")
)]
pub mod api;
pub mod db;
pub mod error;
pub mod utils;

pub use crate::api::{LTZFArc, PazufaServer};
pub use crate::error::{PazufaError, Result};
use clap::{Parser, ValueEnum};
use std::default::Default;
use std::fmt::Debug;

#[derive(Clone, Copy, Default, Debug, ValueEnum)]
pub enum ReplayMode {
    WriteOut,
    Standard,
    #[default]
    Skip,
}

#[derive(Parser, Clone, Debug, Default)]
#[command(author, version, about)]
pub struct Configuration {
    #[arg(long, env = "PAZUFA_HOST", default_value = "0.0.0.0")]
    pub host: String,
    #[arg(long, env = "PAZUFA_PORT", default_value = "80")]
    pub port: u16,
    #[arg(
        long,
        short,
        env = "DATABASE_URL",
        help = "URL to the database",
        default_value = "invalid_url"
    )]
    pub db_url: String,

    #[arg(long, env = "DATABASE_CONNECTIONS_MAX", default_value = "100")]
    pub db_connections_max: u32,
    #[arg(long, env = "DATABASE_CONNECTIONS_MIN", default_value = "5")]
    pub db_connections_min: u32,

    #[arg(long, short, env = "PUBLIC_URL")]
    pub public_url: Option<String>,

    #[arg(
        long,
        env = "PAZUFA_RO_DBPASS",
        default_value = "pazufa-ro-pass",
        help = "The password for the read-only user 'pazufa_ro'"
    )]
    pub read_only_dbpass: String,

    #[arg(
        long,
        env = "PAZUFA_KEYADDER_KEY",
        help = "The API Key that is used to add new Keys. This is saved in the database. Required to be set somehow if you want to run the backend itself"
    )]
    pub keyadder_key: Option<String>,

    #[arg(long, env = "MERGE_TITLE_SIMILARITY", default_value = "0.8")]
    pub merge_title_similarity: f32,
    #[arg(
        long,
        env = "REQUEST_LIMIT_COUNT",
        help = "Global Request Bucket Size",
        default_value = "512"
    )]
    pub req_limit_count: u32,
    #[arg(
        long,
        env = "REQUEST_LIMIT_INTERVAL",
        help = "(whole) number of milliseconds, after which the request bucket gets replenished by 1 token",
        default_value = "10"
    )]
    pub req_limit_interval: u32,
    #[arg(
        long,
        env = "PER_OBJECT_SCRAPER_LOG_SIZE",
        help = "Size of the queue keeping track of which scraper touched an object",
        default_value = "5"
    )]
    pub per_object_scraper_log_size: u32,

    #[arg(
        long,
        env = "PAZUFA_TOMBSTONE_WARN_LIMIT",
        help = "Warn when over this amount of entries are in a tombstone table",
        default_value = "1000000"
    )]
    pub tombstone_warn_limit: usize,

    #[arg(
        long,
        env = "PAZUFA_TRACKFILE",
        default_value = "tracks.toml",
        help = "The Trackfile describing which tracks are applicable. Usually hosted next to the tracks."
    )]
    pub track_path: String,
    #[arg(long, env = "PAZUFA_ERROR_LOG", default_value = "./error.log")]
    pub error_log_path: String,

    #[arg(
        long,
        env = "PAZUFA_OBJECT_LOG",
        help = "If you want to log object lifecycle operations(create/delete/merge/...), enter a path"
    )]
    pub object_log_path: Option<String>,

    #[arg(
        long,
        env = "PAZUFA_REPLAY_MODE",
        help = "Determines the Startup mode for running a re-deser check against the existing dataset",
        default_value = "skip"
    )]
    pub replay_mode: ReplayMode,

    #[arg(
        long,
        help = "If you want to check the config before executing the server, run this and 
        the server will print it's configuration considering all inputs and then exit."
    )]
    pub dump_config: bool,

    #[arg(
        long,
        help = "Prints the Openapi.json this server is configured to serve"
    )]
    pub dump_spec: bool,

    #[arg(
        long,
        help = "Generates a Key that conforms to pazufa's format, then exits with success"
    )]
    pub generate_key: bool,

    #[cfg(feature = "telemetry")]
    #[arg(
        long,
        env = "PAZUFA_METRICS_SEND_INTERVAL",
        help = "Interval in which metrics are sent via OTLP(seconds)",
        default_value = "15"
    )]
    pub metrics_send_interval: u64,

    #[cfg(feature = "telemetry")]
    #[arg(
        long,
        env = "PAZUFA_METRICS_OTEL_EXPORTER_OTLP_ENDPOINT",
        help = "Endpoint to which metrics are sent over OTLP tonic. You probably want a otel-collector here to split the different streams to their respective handler."
    )]
    pub metrics_otel_endpoint: Option<String>,
    #[cfg(feature = "telemetry")]
    #[arg(
        long,
        env = "PAZUFA_LOGS_OTEL_EXPORTER_OTLP_ENDPOINT",
        help = "Endpoint to which logs are sent over OTLP tonic. You probably want a otel-collector here to split the different streams to their respective handler."
    )]
    pub logs_otel_endpoint: Option<String>,
    #[cfg(feature = "telemetry")]
    #[arg(
        long,
        env = "PAZUFA_TRACES_OTEL_EXPORTER_OTLP_ENDPOINT",
        help = "Endpoint to which TRACES are sent over OTLP protobuf. You probably want a otel-collector here to split the different streams to their respective handler."
    )]
    pub traces_otel_endpoint: Option<String>,
}
impl Configuration {
    pub const PUBLIC_URL_DEFAULT: &str = "http://localhost:80";
}
