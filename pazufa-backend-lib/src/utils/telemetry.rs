use crate::Configuration;
use axum::{
    extract::{MatchedPath, Request, State},
    http::{self, Method},
    middleware::Next,
    response::IntoResponse,
};
use opentelemetry::{
    KeyValue, global,
    metrics::{Counter, Histogram},
};
use opentelemetry_otlp::{ExporterBuildError, MetricExporter, WithExportConfig};
use opentelemetry_sdk::{
    Resource,
    metrics::{PeriodicReader, SdkMeterProvider},
};
use tokio::time::{Duration, Instant};

pub struct TelemetryGuard {
    pub meter_provider: SdkMeterProvider,
}

///
/// # Errors
/// `config.otel_endpoint = None` unset in config
/// Error in Metric Builder
pub fn init_telemetry(config: &Configuration) -> Result<TelemetryGuard, ExporterBuildError> {
    let Some(endpoint) = &config.otel_endpoint else {
        return Err(ExporterBuildError::InvalidConfiguration(
            "Endpoint unset".to_string(),
        ));
    };
    let resource = Resource::builder()
        .with_service_name("pazufa-backend")
        .build();
    let metric_exporter = MetricExporter::builder()
        .with_tonic()
        .with_endpoint(endpoint)
        .build()?;
    let reader = PeriodicReader::builder(metric_exporter)
        .with_interval(Duration::from_secs(config.metrics_send_interval))
        .build();
    let meter_provider = SdkMeterProvider::builder()
        .with_reader(reader)
        .with_resource(resource)
        .build();
    global::set_meter_provider(meter_provider.clone());
    Ok(TelemetryGuard { meter_provider })
}

#[derive(Clone)]
pub struct HttpMetrics {
    pub requests: Counter<u64>,
    pub duration_seconds: Histogram<f64>,
}

impl HttpMetrics {
    #[must_use]
    pub fn new() -> Self {
        let meter = global::meter("http");
        let requests = meter
            .u64_counter("http.server.requests")
            .with_description("Total HTTP requests")
            .build();
        let duration_seconds = meter
            .f64_histogram("http.server.duration_seconds")
            .with_unit("s")
            .build();
        Self {
            requests,
            duration_seconds,
        }
    }
}

impl Default for HttpMetrics {
    fn default() -> Self {
        Self::new()
    }
}

pub async fn record_http_metrics(
    State(metrics): State<HttpMetrics>,
    method: Method,
    req: Request,
    next: Next,
) -> impl IntoResponse {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map_or_else(|| "unknown".to_string(), |p| p.as_str().to_string());

    let start = Instant::now();
    let response = next.run(req).await;
    let elapsed = start.elapsed().as_secs_f64();
    let status = i64::from(response.status().as_u16());

    let attrs = [
        KeyValue::new("http.request.method", method_otel_string(&method)),
        KeyValue::new("http.route", route),
        KeyValue::new("http.response.status_code", status),
    ];

    metrics.requests.add(1, &attrs);
    metrics.duration_seconds.record(elapsed, &attrs);

    response
}

fn method_otel_string(method: &Method) -> &'static str {
    match *method {
        http::Method::CONNECT => "CONNECT",
        http::Method::DELETE => "DELETE",
        http::Method::GET => "GET",
        http::Method::HEAD => "HEAD",
        http::Method::OPTIONS => "OPTIONS",
        http::Method::PATCH => "PATCH",
        http::Method::POST => "POST",
        http::Method::PUT => "PUT",
        http::Method::QUERY => "QUERY",
        http::Method::TRACE => "TRACE",
        _ => "_OTHER",
    }
}
