#![allow(
    clippy::expect_used,
    reason = "All code runs at server startup, so cannot cause runtime failure."
)]
#![allow(
    clippy::disallowed_macros,
    reason = "info! is not picked up because tracing is set up here"
)]

use std::path::PathBuf;

pub const OBJLOG_TARGET: &str = "obj";
use strum_macros::IntoStaticStr;
use tracing::info;
use tracing_subscriber::{Layer, registry::LookupSpan};

#[derive(Clone, Copy, Debug, IntoStaticStr)]
pub enum Action {
    Delete,
    Update,
    Create,
}
impl std::fmt::Display for Action {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                Self::Delete => "delete",
                Self::Update => "update",
                Self::Create => "create",
            }
        )
    }
}
#[derive(Clone, Copy, Debug, IntoStaticStr)]
pub enum LoggedObject {
    Vorgang,
    Station,
    Dokument,
    Sitzung,
}
impl std::fmt::Display for LoggedObject {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            match self {
                Self::Sitzung => "sitzung",
                Self::Station => "station",
                Self::Vorgang => "vorgang",
                Self::Dokument => "dokument",
            }
        )
    }
}

#[derive(Clone)]
pub struct Logging {
    error_log: PathBuf,
    object_log: Option<PathBuf>,
}

impl Logging {
    #[must_use]
    pub fn new(error: PathBuf, object: Option<PathBuf>) -> Self {
        Self {
            error_log: error,
            object_log: object,
        }
    }

    /// Error logging layer of the tracing subscriber
    /// # Panics
    /// Can panic if the log files cannot be created due to permission issues, full disks or other
    /// IO Errors
    #[must_use]
    pub fn error_layer<S>(&self) -> Box<dyn Layer<S> + Send + Sync + 'static>
    where
        S: tracing::subscriber::Subscriber,
        for<'a> S: LookupSpan<'a>,
    {
        use std::fs;
        let fmt = tracing_subscriber::fmt::layer()
            .with_ansi(false)
            .with_level(true)
            .with_file(true)
            .with_line_number(true);
        if let Some(parent) = self.error_log.parent()
            && !parent.exists()
        {
            println!(
                "Log Directory {} does not exist, creating...",
                parent.display()
            );
            if let Err(e) = std::fs::create_dir_all(parent) {
                panic!(
                    "Unable to create error log directory at {}: {e}",
                    parent.display()
                );
            }
        }

        let file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&self.error_log)
            .unwrap_or_else(|_| {
                panic!(
                    "Expected to be able to open this file: {}",
                    self.error_log.display()
                )
            });

        fmt.with_writer(file)
            .with_filter(tracing::level_filters::LevelFilter::WARN)
            .boxed()
    }

    /// Object logging layer of the tracing subscriber
    /// # Panics
    /// Can panic if the log files cannot be created due to permission issues, full disks or other
    /// IO Errors
    #[must_use]
    pub fn object_log_layer<S>(&self) -> Box<dyn Layer<S> + Send + Sync + 'static>
    where
        S: tracing::subscriber::Subscriber,
        for<'a> S: LookupSpan<'a>,
    {
        use std::fs;
        if let Some(object_log) = &self.object_log {
            let fmt = tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_level(true)
                .with_file(true)
                .with_line_number(true);
            if let Some(parent) = object_log.parent()
                && !parent.exists()
            {
                println!(
                    "Log Directory {} does not exist, creating...",
                    parent.display()
                );
                if let Err(e) = std::fs::create_dir_all(parent) {
                    panic!(
                        "Unable to create object log directory at {}: {e}",
                        parent.display()
                    );
                }
            }

            let file = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .open(object_log)
                .expect("Object Log Should Create or Append");

            fmt.with_writer(file)
                .with_filter(tracing_subscriber::filter::filter_fn(|meta| {
                    meta.target() == OBJLOG_TARGET && meta.is_event()
                }))
                .boxed()
        } else {
            Box::new(tracing_subscriber::layer::Identity::new())
        }
    }
}

pub enum LogObjectLifecycleOptionalKeys<'a> {
    ActionKey(&'a Action),
    MatchStateKey(&'static str),
    ApiIdDb(uuid::Uuid),
    ScraperId(uuid::Uuid),
}

pub fn log_object_lifecycle(
    object: &LoggedObject,
    api_id: uuid::Uuid,
    optional_keys: Vec<LogObjectLifecycleOptionalKeys>,
) {
    let mut action = None;
    let mut match_state = None;
    let mut api_id_db = None;
    let mut scraper_id = None;
    for optional in optional_keys {
        match optional {
            LogObjectLifecycleOptionalKeys::ActionKey(inner_action) => action = Some(inner_action),
            LogObjectLifecycleOptionalKeys::MatchStateKey(description) => {
                match_state = Some(description);
            }
            LogObjectLifecycleOptionalKeys::ApiIdDb(uuid) => api_id_db = Some(uuid),
            LogObjectLifecycleOptionalKeys::ScraperId(uuid) => scraper_id = Some(uuid),
        }
    }
    info!(
    target: "obj",
    object = %object,
    action = %&action.map_or("none",std::convert::Into::into),
    match_state = %&match_state.unwrap_or("none"),
    api_id_in = %api_id,
    api_id_db = %api_id_db.unwrap_or_default(),
    scraper_id = %scraper_id.unwrap_or_default()
    );
    #[cfg(feature = "telemetry")]
    {
        use crate::utils::telemetry::object_lifecycle_counter;
        use opentelemetry::KeyValue;

        fn key_value_from_into_string<T: Into<&'static str>>(key: &'static str, o: T) -> KeyValue {
            KeyValue::new(key, o.into())
        }
        let mut attributes_list = vec![key_value_from_into_string("object", object)];
        attributes_list.extend(action.map(|a| key_value_from_into_string("action", a)));
        attributes_list.extend(match_state.map(|a| key_value_from_into_string("match_state", a)));

        object_lifecycle_counter().add(1, &attributes_list);
    }
}
