use crate as models;
use crate::enumerations::{Ressort, Sachgebiet};
use axum::http::{HeaderValue, StatusCode, request::Parts};
use axum::{
    extract::FromRequestParts,
    response::{IntoResponse as _, Response},
};
use chrono;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid;

fn de_empty_as_none<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let v: Option<String> = Deserialize::deserialize(d)?;
    if let Some(ref st) = v
        && st.is_empty()
    {
        Ok(None)
    } else {
        Ok(v)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema, Default)]
pub enum ListOrder {
    #[default]
    #[serde(rename = "asc")]
    Ascending,
    #[serde(rename = "desc")]
    Descending,
}

#[derive(Debug, Clone, PartialEq, Deserialize, ToSchema, IntoParams)]
#[into_params(names("X-API-Key"), parameter_in = Header)]
pub struct XAPIKey(pub String);
impl DeserializeFromHeaderName for XAPIKey {
    fn header_name() -> &'static str {
        "x-api-key"
    }
}
impl TryFrom<HeaderValue> for XAPIKey {
    type Error = String;
    fn try_from(value: HeaderValue) -> Result<Self, Self::Error> {
        Ok(Self(value.to_str().map_err(|e| e.to_string())?.to_owned()))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams)]
#[into_params(names("x-scraper-id"), parameter_in = Header)]
pub struct XScraperId(pub uuid::Uuid);
impl DeserializeFromHeaderName for XScraperId {
    fn header_name() -> &'static str {
        "x-scraper-id"
    }
}
impl TryFrom<HeaderValue> for XScraperId {
    type Error = String;
    fn try_from(value: HeaderValue) -> Result<Self, Self::Error> {
        Ok(Self(
            uuid::Uuid::parse_str(value.to_str().map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?,
        ))
    }
}

/// The Keytag of the key that you are trying to delete
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams)]
#[into_params(names("api-key-delete"), parameter_in = Header)]
pub struct ApiKeyDelete(pub String);

impl DeserializeFromHeaderName for ApiKeyDelete {
    fn header_name() -> &'static str {
        "api-key-delete"
    }
}
impl TryFrom<HeaderValue> for ApiKeyDelete {
    type Error = String;
    fn try_from(value: HeaderValue) -> Result<Self, Self::Error> {
        Ok(Self(value.to_str().map_err(|e| e.to_string())?.to_owned()))
    }
}

#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams)]
#[into_params(parameter_in = Header)]
pub struct IfModSince {
    #[serde(rename = "if-modified-since")]
    pub if_modified_since: Option<chrono::DateTime<chrono::Utc>>,
}
impl TryFrom<Option<&HeaderValue>> for IfModSince {
    type Error = String;
    fn try_from(value: Option<&HeaderValue>) -> Result<Self, Self::Error> {
        let Some(Ok(dt_str)) = value.map(|x| x.to_str()) else {
            return Ok(Self {
                if_modified_since: None,
            });
        };

        match chrono::DateTime::parse_from_rfc3339(dt_str) {
            Ok(if_modified_since) => Ok(Self {
                if_modified_since: Some(if_modified_since.to_utc()),
            }),
            Err(e3339) => match chrono::DateTime::parse_from_rfc2822(dt_str) {
                Ok(ims) => Ok(Self {
                    if_modified_since: Some(ims.to_utc()),
                }),
                Err(e2282) => Err(format!(
                    "Parsing of If Modified Since header failed as rfc3339/rfc2822: `{e3339}`/`{e2282}`"
                )),
            },
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct AuthListingKeytagPathParams {
    pub keytag: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, IntoParams, ToSchema, Default)]
#[into_params(parameter_in = Query)]
pub struct ListingQueryParams {
    /// Filter results to include only items updated on or after this timestamp (inclusive lower bound)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<chrono::DateTime<chrono::Utc>>,
    /// Filter results to include only items updated on or before this timestamp (inclusive upper bound)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<chrono::DateTime<chrono::Utc>>,
    /// Page number for paginated results. Starts at 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// Number of items to return per page. Maximum value is capped at server-defined limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per_page: Option<u32>,
    /// The order the returned list will appear in. Can be ascending or descending
    #[serde(default)]
    pub order: ListOrder,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, IntoParams, ToSchema)]
#[into_params(parameter_in = Path)]
pub struct EnumDeletePathParams {
    /// The exact value to remove from the enumeration (case-sensitive)
    pub item: String,
    /// Name of the enumeration type to remove a value from
    pub name: models::EnumerationNames,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct KalDatePutPathParams {
    /// Code of the parliament to add sessions for (e.g., 'BT' for Bundestag)
    pub parlament: models::Parlament,
    /// Date to add sessions for, in ISO 8601 format (YYYY-MM-DD)
    pub datum: chrono::naive::NaiveDate,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct ApiIdPathParam {
    /// Unique identifier (UUID) of the object to identify
    pub api_id: uuid::Uuid,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams, Default)]
#[into_params(parameter_in = Query)]
pub struct AutorenQueryFilters {
    /// Filter by author name substring. Returns items where an author's name contains this string (case-insensitive).
    #[serde(default)]
    #[serde(deserialize_with = "de_empty_as_none")]
    pub person: Option<String>,
    /// Filter by author's professional field. Returns items where an author has the specified professional expertise.
    #[serde(default)]
    #[serde(deserialize_with = "de_empty_as_none")]
    pub fach: Option<String>,
    /// Filter by author organization. Returns items where an author belongs to the specified organization.
    #[serde(default)]
    #[serde(deserialize_with = "de_empty_as_none")]
    pub org: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct EnumPathParams {
    /// Name of the enumeration type to update values for
    pub name: models::EnumerationNames,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams, Default)]
#[into_params(parameter_in = Query)]
pub struct EnumQueryFilters {
    /// Filter by substring match. Returns items containing this string (case-insensitive).
    #[serde(default)]
    #[serde(deserialize_with = "de_empty_as_none")]
    pub contains: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams, Default)]
#[into_params(parameter_in = Query)]
pub struct GremienQueryFilters {
    /// Filter by committee name substring. Returns committees whose names contain this string (case-insensitive). Used in conjunction with parlament parameter.
    #[serde(default)]
    #[serde(deserialize_with = "de_empty_as_none")]
    pub gr: Option<String>,
    /// Filter by parliament code. Returns only items related to the specified parliament (e.g., 'BT' for Bundestag).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub p: Option<models::Parlament>,
    /// Filter by electoral period number. Returns only items from the specified electoral period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wp: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams)]
#[into_params(parameter_in = Path)]
pub struct KalDateGetPathParams {
    /// Code of the parliament to query sessions for (e.g., 'BT' for Bundestag)
    pub parlament: models::Parlament,
    /// Date to retrieve sessions for, in ISO 8601 format (YYYY-MM-DD)
    pub datum: chrono::naive::NaiveDate,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams, Default)]
#[into_params(parameter_in = Query)]
#[serde(remote = "Self")]
pub struct KalGetQueryParams {
    /// Filter results to include only items updated on or after this timestamp (inclusive lower bound)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<chrono::DateTime<chrono::Utc>>,
    /// Filter results to include only items updated on or before this timestamp (inclusive upper bound)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<chrono::DateTime<chrono::Utc>>,
    /// Filter by parliament code. Returns only items related to the specified parliament (e.g., 'BT' for Bundestag).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub p: Option<models::Parlament>,
    /// Filter by electoral period number. Returns only items from the specified electoral period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wp: Option<u16>,
    /// Filter by committee name substring. Returns committees whose names contain this string (case-insensitive). Used in conjunction with parlament parameter.
    #[serde(default)]
    #[serde(deserialize_with = "de_empty_as_none")]
    pub gr: Option<String>,
    /// The year to filter results by (1945 or later)
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 1945)]
    pub y: Option<i32>,
    /// The month to filter results by (1-12)
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 1, maximum = 12)]
    pub m: Option<u32>,
    /// The day of month to filter results by (1-31)
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(minimum = 1, maximum = 31)]
    pub dom: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams, Default)]
#[into_params(parameter_in = Query)]
pub struct SGetQueryParams {
    /// Filter results to include only items updated on or after this timestamp (inclusive lower bound)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<chrono::DateTime<chrono::Utc>>,
    /// Filter results to include only items updated on or before this timestamp (inclusive upper bound)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<chrono::DateTime<chrono::Utc>>,
    /// Filter by parliament code. Returns only items related to the specified parliament (e.g., 'BT' for Bundestag).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub p: Option<models::Parlament>,
    /// Filter by electoral period number. Returns only items from the specified electoral period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wp: Option<u16>,
    /// Filter by committee name substring. Returns committees whose names contain this string (case-insensitive). Used in conjunction with parlament parameter.
    #[serde(default)]
    #[serde(deserialize_with = "de_empty_as_none")]
    pub gr: Option<String>,
    /// Filter by associated legislative process ID. Returns only items related to the specified process.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vgid: Option<uuid::Uuid>,
    /// Filter by legislative process type. Returns only items of the specified process type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vgtyp: Option<models::Vorgangstyp>,

    /// Allows filtering for data that is in a degraded state, i.e. was found to be faulty during
    /// the startup data check
    #[serde(default)]
    pub degrad_state: DegradationState,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams, Default)]
#[into_params(parameter_in = Query)]
pub struct RepresentationQueryParams {
    /// if `true`, deliver documents as full, expanded objects instead of just their api id
    #[serde(default)]
    pub expand: bool,
}

/// Allows filtering for data that is in a degraded state, i.e. was found to be faulty during
/// the startup data check
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, ToSchema, Default)]
pub enum DegradationState {
    #[default]
    #[serde(rename = "any")]
    Any,
    #[serde(rename = "healthy")]
    Healthy,
    #[serde(rename = "degraded")]
    Degraded,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams, Default)]
#[into_params(parameter_in = Query)]
pub struct VorgangQueryFilters {
    /// Filter results to include only items updated on or after this timestamp (inclusive lower bound)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub since: Option<chrono::DateTime<chrono::Utc>>,
    /// Filter results to include only items updated on or before this timestamp (inclusive upper bound)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<chrono::DateTime<chrono::Utc>>,

    /// Sachgebiete Filter. Enter the number.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sg: Option<Sachgebiet>,

    /// Ressort Filter: Use the variants as serialized in the enumeration
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rt: Option<Ressort>,

    /// Filter by parliament code. Returns only items related to the specified parliament (e.g., 'BT' for Bundestag).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub p: Option<models::Parlament>,
    /// Filter by electoral period number. Returns only items from the specified electoral period.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wp: Option<u16>,
    /// Filter by author name substring. Returns items where an author's name contains this string (case-insensitive).
    #[serde(default)]
    #[serde(deserialize_with = "de_empty_as_none")]
    pub person: Option<String>,
    /// Filter by author's professional field. Returns items where an author has the specified professional expertise.
    #[serde(default)]
    #[serde(deserialize_with = "de_empty_as_none")]
    pub fach: Option<String>,
    /// Filter by author organization. Returns items where an author belongs to the specified organization.
    #[serde(default)]
    #[serde(deserialize_with = "de_empty_as_none")]
    pub org: Option<String>,
    /// Filter by legislative process type. Returns only items of the specified process type.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vgtyp: Option<models::Vorgangstyp>,

    /// Allows filtering for data that is in a degraded state, i.e. was found to be faulty during
    /// the startup data check
    #[serde(default)]
    pub degrad_state: DegradationState,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams, Default)]
#[into_params(parameter_in = Query)]
pub struct PaginationQueryParams {
    /// Page number for paginated results. Starts at 1.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// Number of items to return per page. Maximum value is capped at server-defined limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub per_page: Option<u32>,
    /// The order the returned list will appear in. Can be ascending or descending
    /// NOTE that this does not guarantee by which criterion the list is sorted, only that the
    /// order is reversible
    #[serde(default)]
    pub order: ListOrder,
}

/// Format of return of the documents. Defaults to pazufa
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema, IntoParams, Default)]
#[into_params(parameter_in = Query)]
pub struct DocumentFormatParams {
    pub format: Option<models::enumerations::DokumentFormat>,
}

pub trait DeserializeFromHeaderName {
    fn header_name() -> &'static str;
}

#[derive(Debug)]
pub struct HeaderParams<T: DeserializeFromHeaderName + DeserializeOwned + TryFrom<HeaderValue>>(
    pub T,
);

impl<S, T> FromRequestParts<S> for HeaderParams<T>
where
    S: Send + Sync,
    T: DeserializeOwned + DeserializeFromHeaderName + TryFrom<HeaderValue>,
    <T as TryFrom<headers::HeaderValue>>::Error: axum::response::IntoResponse,
{
    type Rejection = Response;

    #[allow(
        clippy::unused_async_trait_impl,
        reason = "would make the code unnecessarily unreadable"
    )]
    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let inner = parts.headers.remove(T::header_name());
        let inner = inner.ok_or(
            (
                StatusCode::BAD_REQUEST,
                format!("Header Not found: {}", T::header_name()),
            )
                .into_response(),
        )?;
        Ok(HeaderParams(inner.try_into().map_err(|s| {
            (StatusCode::BAD_REQUEST, s).into_response()
        })?))
    }
}

#[cfg(test)]
mod test {
    use super::{FromRequestParts, HeaderParams};
    use crate::params::{XAPIKey, XScraperId};
    use axum::extract::Request;
    use axum::http::HeaderValue;
    use uuid::uuid;

    /// Parses `q` the same way the axum `Query` extractor does in the handlers.
    fn parse_query<T: serde::de::DeserializeOwned>(q: &str) -> Result<T, String> {
        let uri: axum::http::Uri = format!("https://bughunt.lol/x?{q}")
            .parse()
            .map_err(|e| format!("invalid uri: {e}"))?;
        axum::extract::Query::<T>::try_from_uri(&uri)
            .map(|axum::extract::Query(x)| x)
            .map_err(|e| e.body_text())
    }

    /// Checks a query parameter struct:
    /// - each query in `singles` (`key=value`) sets exactly the field `key`, all others stay default
    /// - each query in `empty` yields the default (empty strings are "not given")
    /// - each query in `invalid` is rejected
    /// - parameters of the sibling structs, which share the same query string, are ignored
    fn check_params<T>(singles: &[&str], empty: &[&str], invalid: &[&str])
    where
        T: serde::de::DeserializeOwned + serde::Serialize + Default + PartialEq + std::fmt::Debug,
    {
        let fields = |t: &T| match serde_json::to_value(t).expect("serializable") {
            serde_json::Value::Object(m) => m,
            v => panic!("expected an object, got {v}"),
        };
        let default = fields(&T::default());
        assert_eq!(parse_query::<T>(""), Ok(T::default()));
        for q in singles {
            let parsed = parse_query::<T>(q).unwrap_or_else(|e| panic!("`{q}`: {e}"));
            let changed: Vec<_> = fields(&parsed)
                .into_iter()
                .filter(|(k, v)| default.get(k).unwrap_or(&serde_json::Value::Null) != v)
                .map(|(k, _)| k)
                .collect();
            let key = q.split('=').next().unwrap_or_default();
            assert_eq!(changed, [key], "`{q}` must set exactly `{key}`");
        }
        for q in empty {
            assert_eq!(parse_query::<T>(q), Ok(T::default()), "`{q}`");
        }
        for q in invalid {
            assert!(parse_query::<T>(q).is_err(), "`{q}` must be rejected");
        }
        let all = "page=3&per_page=7&order=desc&expand=true&p=BT&wp=20&gr=x&person=x&fach=x&org=x&contains=x&vgid=00000000-0000-0000-0000-000000000000&vgtyp=sonstig&sg=1000&rt=Arbeit&since=2024-01-01T00:00:00Z&until=2025-01-01T00:00:00Z&y=2024&m=1&dom=1";
        assert!(
            parse_query::<T>(all).is_ok(),
            "foreign params must be ignored"
        );
    }

    #[test]
    fn query_params_single() {
        use super::*;
        const SINCE: &str = "since=2024-01-01T00:00:00Z";
        const UNTIL: &str = "until=2025-01-01T00:00:00Z";
        check_params::<PaginationQueryParams>(
            &["page=2", "per_page=5", "order=desc"],
            &["order=asc"],
            &["page=-1", "per_page=1.5", "order=up"],
        );
        check_params::<RepresentationQueryParams>(&["expand=true"], &[], &["expand=vielleicht"]);
        check_params::<AutorenQueryFilters>(
            &[
                "person=Karl",
                "fach=Ofenbau",
                "org=Ministerium%20der%20Magie",
            ],
            &["person=&fach=&org="],
            &[],
        );
        check_params::<EnumQueryFilters>(&["contains=gesetz"], &["contains="], &[]);
        check_params::<GremienQueryFilters>(
            &["gr=Inneres", "p=BY", "wp=20"],
            &["gr="],
            &["p=XX", "wp=-1"],
        );
        check_params::<KalGetQueryParams>(
            &[
                SINCE,
                UNTIL,
                "p=BT",
                "wp=20",
                "gr=Inneres",
                "y=2024",
                "m=12",
                "dom=31",
            ],
            &["gr="],
            &["y=1944", "m=0", "m=13", "dom=0", "dom=32"],
        );
        check_params::<SGetQueryParams>(
            &[
                SINCE,
                UNTIL,
                "p=BR",
                "wp=19",
                "gr=Inneres",
                "vgtyp=sonstig",
                "vgid=64475b2e-7442-4bd9-a477-27ce1baba21c",
            ],
            &["gr="],
            &["vgid=keine-uuid", "since=gestern"],
        );
        check_params::<VorgangQueryFilters>(
            &[
                SINCE,
                UNTIL,
                "sg=1000",
                "rt=Arbeit",
                "p=BY",
                "wp=20",
                "person=Karl",
                "fach=Ofenbau",
                "org=Fraktion",
                "vgtyp=sonstig",
            ],
            &["person=&fach=&org="],
            &["sg=1", "rt=Zauberei", "vgtyp=quatsch"],
        );
    }

    #[test]
    fn list_order_query_param() {
        use super::{ListOrder, ListingQueryParams, PaginationQueryParams};
        use axum::extract::Query;
        use axum::http::Uri;

        fn parse<T: serde::de::DeserializeOwned>(q: &str) -> Option<T> {
            let uri: Uri = format!("https://bughunt.lol/x?{q}")
                .parse()
                .expect("valid uri");
            Query::<T>::try_from_uri(&uri).ok().map(|Query(x)| x)
        }

        let cases = [
            ("", Some(ListOrder::Ascending)),
            ("page=2", Some(ListOrder::Ascending)),
            ("order=asc", Some(ListOrder::Ascending)),
            ("order=desc", Some(ListOrder::Descending)),
            ("order=desc&page=2", Some(ListOrder::Descending)),
            ("order=DESC", None),
            ("order=Descending", None),
            ("order=", None),
            ("order=sideways", None),
        ];
        for (q, expected) in cases {
            assert_eq!(
                parse::<ListingQueryParams>(q).map(|p| p.order),
                expected,
                "{q}"
            );
            assert_eq!(
                parse::<PaginationQueryParams>(q).map(|p| p.order),
                expected,
                "{q}"
            );
        }
        assert_eq!(ListOrder::default(), ListOrder::Ascending);
    }

    #[test]
    fn ims_from_header_value() {
        let rfc2822_datestring = HeaderValue::from_static("Wed, 18 Feb 2015 23:16:09 GMT");
        let rfc3339_datestring = HeaderValue::from_static("2015-02-18T23:16:09Z");
        let ims_2822 = super::IfModSince::try_from(Some(&rfc2822_datestring));
        let ims_3339 = super::IfModSince::try_from(Some(&rfc3339_datestring));
        assert_eq!(
            ims_2822.expect("successful parsing").if_modified_since,
            ims_3339.expect("successful parsing").if_modified_since
        );
    }

    #[tokio::test]
    async fn test_xapikey() {
        let possible_values = [
            "x-api-key",
            "x-aPi-Key",
            "X-API-KEY",
            "x-API-KeY",
            "X-aPi-KeY",
        ];
        let rejected_values = ["X_API_KEY", "x-scraper-id"];
        for v in possible_values {
            let request: Request<()> = Request::builder()
                .uri("https://bughunt.lol")
                .header(v, "pjotr kaminski")
                .method(axum::http::method::Method::PUT)
                .body(())
                .expect("Expected no problems building a request");

            let mut parts = request.into_parts().0;
            let result = <HeaderParams<XAPIKey>>::from_request_parts(&mut parts, &()).await;
            assert!(
                matches!(&result, Ok(HeaderParams(XAPIKey(content))) if content == "pjotr kaminski"),
                "got: {result:?} with header: {v}"
            );
        }
        for v in rejected_values {
            let request: Request<()> = Request::builder()
                .uri("https://bughunt.lol")
                .header(v, "pjotr kaminski")
                .method(axum::http::method::Method::PUT)
                .body(())
                .expect("Expected no problems building a request");

            let mut parts = request.into_parts().0;
            let result = <HeaderParams<XAPIKey>>::from_request_parts(&mut parts, &()).await;
            assert!(result.is_err());
        }
    }
    #[tokio::test]
    async fn test_xscraperid() {
        let possible_values = [
            "x-scraper-id",
            "x-scRaPeR-iD",
            "X-SCRAPER-ID",
            "x-sCrApEr-Id",
            "X-sCRAPer-id",
        ];
        let rejected_values = ["X_SCRAPER_ID", "x-api-key"];
        for v in possible_values {
            let request: Request<()> = Request::builder()
                .uri("https://bughunt.lol")
                .header(v, "64475b2e-7442-4bd9-a477-27ce1baba21c")
                .method(axum::http::method::Method::PUT)
                .body(())
                .expect("Expected no problems building a request");

            let mut parts = request.into_parts().0;
            let result = <HeaderParams<XScraperId>>::from_request_parts(&mut parts, &()).await;
            assert!(
                matches!(&result, Ok(HeaderParams(XScraperId(content))) if content == &uuid!("64475b2e-7442-4bd9-a477-27ce1baba21c")),
                "got: {result:?} with header: {v}"
            );
        }
        for v in rejected_values {
            let request: Request<()> = Request::builder()
                .uri("https://bughunt.lol")
                .header(v, "pjotr kaminski")
                .method(axum::http::method::Method::PUT)
                .body(())
                .expect("Expected no problems building a request");

            let mut parts = request.into_parts().0;
            let result = <HeaderParams<XScraperId>>::from_request_parts(&mut parts, &()).await;
            assert!(result.is_err());
        }
    }
}
