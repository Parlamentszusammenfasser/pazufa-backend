//! Elasticsearch fixes a field's type from the first value it indexes and
//! rejects documents whose value has a different shape. Two Dokument fields
//! come in two shapes (`HashWrapper`, `ZusammenfassungWrapper`): a legacy
//! string or an array of objects. Every document is converted to the array
//! shape before indexing, wherever a Dokument is embedded.

use anyhow::Result;
use serde::Serialize;
use serde_json::{Map, Value, json};

/// Serializes an object for indexing, with legacy strings wrapped as arrays.
pub fn es_document<T: Serialize>(object: &T) -> Result<Value> {
    let mut value = serde_json::to_value(object)?;
    normalize(&mut value);
    Ok(value)
}

fn normalize(value: &mut Value) {
    match value {
        Value::Object(map) => {
            wrap_legacy(map);
            map.values_mut().for_each(normalize);
        }
        Value::Array(items) => items.iter_mut().for_each(normalize),
        _ => {}
    }
}

/// A legacy hash has no strategy or mime, a legacy summary no typ: only the
/// known part is kept.
fn wrap_legacy(map: &mut Map<String, Value>) {
    if let Some(Value::String(hash)) = map.get_mut("hash") {
        let hash = std::mem::take(hash);
        map.insert("hash".into(), json!([{ "value": hash }]));
    }
    if let Some(Value::String(inhalt)) = map.get_mut("zusammenfassung") {
        let inhalt = std::mem::take(inhalt);
        map.insert("zusammenfassung".into(), json!([{ "inhalt": inhalt }]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_legacy_strings_and_keeps_arrays() -> Result<()> {
        let hash =
            json!([{ "value": "def", "strategy": "sha256+bytes", "mime": "application/pdf" }]);
        let vorgang = json!({
            "zusammenfassung": [{ "typ": "full", "inhalt": "Vorgang" }],
            "stationen": [{ "dokumente": [
                { "hash": "abc", "zusammenfassung": "Kurz" },
                { "hash": hash },
                "4b1d1a52-1b1a-4b6a-9f43-7f3c0b2f5a10"
            ]}]
        });
        assert_eq!(
            es_document(&vorgang)?,
            json!({
                "zusammenfassung": [{ "typ": "full", "inhalt": "Vorgang" }],
                "stationen": [{ "dokumente": [
                    { "hash": [{ "value": "abc" }], "zusammenfassung": [{ "inhalt": "Kurz" }] },
                    { "hash": hash },
                    "4b1d1a52-1b1a-4b6a-9f43-7f3c0b2f5a10"
                ]}]
            })
        );
        Ok(())
    }
}
