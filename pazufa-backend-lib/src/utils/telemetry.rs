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
use opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge;
use opentelemetry_otlp::{
    ExporterBuildError, LogExporter, MetricExporter, Protocol, WithExportConfig,
};
use opentelemetry_sdk::{
    Resource,
    logs::SdkLoggerProvider,
    metrics::{PeriodicReader, SdkMeterProvider},
};
use tokio::time::{Duration, Instant};
use tracing::Subscriber;
use tracing_subscriber::{Layer, registry::LookupSpan};

pub struct TelemetryGuard {
    _meter_provider: Option<SdkMeterProvider>,
    log_provider: Option<SdkLoggerProvider>,
}

impl TelemetryGuard {
    ///
    /// # Errors
    /// `config.otel_endpoint = None` unset in config
    /// Error in Metric Builder
    pub fn new(config: &Configuration) -> Result<Self, ExporterBuildError> {
        let resource = Resource::builder()
            .with_service_name("pazufa-backend")
            .build();
        let meter_provider = if let Some(endpoint) = &config.metrics_otel_endpoint {
            let provider = TelemetryGuard::meter_provider(
                endpoint,
                config.metrics_send_interval,
                resource.clone(),
            )?;
            global::set_meter_provider(provider.clone());
            Some(provider)
        } else {
            None
        };

        let log_provider = if let Some(endpoint) = &config.logs_otel_endpoint {
            Some(TelemetryGuard::log_provider(endpoint, resource.clone())?)
        } else {
            None
        };

        Ok(TelemetryGuard {
            _meter_provider: meter_provider,
            log_provider,
        })
    }

    fn log_provider(
        endpoint: &str,
        resource: Resource,
    ) -> Result<SdkLoggerProvider, ExporterBuildError> {
        let log_exporter = LogExporter::builder()
            .with_http()
            .with_protocol(Protocol::HttpBinary) // http and httpBinary are choosen because loki accepts only that specific protocol.
            .with_endpoint(endpoint)
            .build()?;
        Ok(SdkLoggerProvider::builder()
            .with_batch_exporter(log_exporter)
            .with_resource(resource)
            .build())
    }
    fn meter_provider(
        endpoint: &str,
        metrics_interval: u64,
        resource: Resource,
    ) -> Result<SdkMeterProvider, ExporterBuildError> {
        let metric_exporter = MetricExporter::builder()
            .with_http()
            .with_protocol(Protocol::HttpBinary) // http and httpBinary are choosen because prometheus accepts only that specific protocol.
            .with_endpoint(endpoint)
            .build()?;
        let reader = PeriodicReader::builder(metric_exporter)
            .with_interval(Duration::from_secs(metrics_interval))
            .build();
        Ok(SdkMeterProvider::builder()
            .with_reader(reader)
            .with_resource(resource)
            .build())
    }

    pub fn logging_layer_bridge<S>(&self) -> Option<impl Layer<S> + Send + Sync>
    where
        S: Subscriber + for<'a> LookupSpan<'a>,
    {
        self.log_provider
            .as_ref()
            .map(OpenTelemetryTracingBridge::new)
    }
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
