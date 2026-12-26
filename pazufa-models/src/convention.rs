//! Maps the legacy string shape of `HashWrapper` and `ZusammenfassungWrapper`
//! to the list shape (the `Future` variant), filling in the legacy conventions:
//!
//! - a hash is `sha256+bytes` of an `application/pdf`
//! - a summary has the typ `full`

use crate::enumerations::{HashStrategy, Mime};
use crate::{
    Dokument, DokumentHash, DokumentOrApiId, HashWrapper, Sitzung, Station, Top, Vorgang,
    ZusammenfassungWrapper, Zusammenfassungstupel,
};

/// Maps every legacy value in an object, including embedded documents, to its
/// conventional shape.
pub trait IntoConventional {
    const LEGACY_ZUSAMMENFASSUNG_TYP: &'static str = "full";
    const LEGACY_HASH_STRATEGY: HashStrategy = HashStrategy::Sha256Bytes;
    const LEGACY_HASH_MIME: Mime = Mime::ApplicationPdf;

    #[must_use]
    fn into_conventional(self) -> Self;
}

impl HashWrapper {
    /// The hashes as a list, with the legacy convention filled in.
    #[must_use]
    pub fn into_future_list(self) -> Vec<DokumentHash> {
        match self {
            Self::Legacy(value) => vec![DokumentHash {
                value,
                strategy: Self::LEGACY_HASH_STRATEGY,
                mime: Self::LEGACY_HASH_MIME,
            }],
            Self::Future(hashes) => hashes,
        }
    }
}

impl IntoConventional for HashWrapper {
    fn into_conventional(self) -> Self {
        Self::Future(self.into_future_list())
    }
}

impl ZusammenfassungWrapper {
    /// The summaries as a list, with the legacy convention filled in.
    #[must_use]
    pub fn into_future_list(self) -> Vec<Zusammenfassungstupel> {
        match self {
            Self::Legacy(inhalt) => vec![Zusammenfassungstupel {
                typ: Self::LEGACY_ZUSAMMENFASSUNG_TYP.to_owned(),
                inhalt,
            }],
            Self::Future(tupel) => tupel,
        }
    }
}

impl IntoConventional for ZusammenfassungWrapper {
    fn into_conventional(self) -> Self {
        Self::Future(self.into_future_list())
    }
}

impl IntoConventional for Dokument {
    fn into_conventional(self) -> Self {
        Self {
            hash: self.hash.into_conventional(),
            zusammenfassung: self
                .zusammenfassung
                .map(IntoConventional::into_conventional),
            ..self
        }
    }
}

impl IntoConventional for DokumentOrApiId {
    fn into_conventional(self) -> Self {
        match self {
            Self::Dokument(dokument) => Self::Dokument(Box::new(dokument.into_conventional())),
            api_id @ Self::ApiId(_) => api_id,
        }
    }
}

impl<T: IntoConventional> IntoConventional for Vec<T> {
    fn into_conventional(self) -> Self {
        self.into_iter()
            .map(IntoConventional::into_conventional)
            .collect()
    }
}

impl IntoConventional for Station {
    fn into_conventional(self) -> Self {
        Self {
            dokumente: self.dokumente.into_conventional(),
            stellungnahmen: self.stellungnahmen.into_conventional(),
            ..self
        }
    }
}

impl IntoConventional for Vorgang {
    fn into_conventional(self) -> Self {
        Self {
            stationen: self.stationen.into_conventional(),
            ..self
        }
    }
}

impl IntoConventional for Top {
    fn into_conventional(self) -> Self {
        Self {
            dokumente: self.dokumente.into_conventional(),
            ..self
        }
    }
}

impl IntoConventional for Sitzung {
    fn into_conventional(self) -> Self {
        Self {
            tops: self.tops.into_conventional(),
            dokumente: self.dokumente.into_conventional(),
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_dokument() -> Dokument {
        Dokument {
            hash: HashWrapper::Legacy("abc123".to_owned()),
            zusammenfassung: Some(ZusammenfassungWrapper::Legacy("Kurz".to_owned())),
            ..Dokument::default()
        }
    }

    #[test]
    fn legacy_values_get_the_legacy_convention() {
        let dokument = legacy_dokument().into_conventional();
        assert_eq!(
            dokument.hash,
            HashWrapper::Future(vec![DokumentHash {
                value: "abc123".to_owned(),
                strategy: HashWrapper::LEGACY_HASH_STRATEGY,
                mime: HashWrapper::LEGACY_HASH_MIME,
            }])
        );
        assert_eq!(
            dokument.zusammenfassung,
            Some(ZusammenfassungWrapper::Future(vec![
                Zusammenfassungstupel {
                    typ: ZusammenfassungWrapper::LEGACY_ZUSAMMENFASSUNG_TYP.to_owned(),
                    inhalt: "Kurz".to_owned(),
                }
            ]))
        );
    }

    #[test]
    fn embedded_dokumente_are_converted() {
        let legacy = legacy_dokument();
        let embedded = || vec![DokumentOrApiId::from(legacy.clone())];
        let expected = vec![DokumentOrApiId::from(legacy.clone().into_conventional())];

        let mut vorgang = crate::generate::default_vorgang();
        for station in &mut vorgang.stationen {
            station.dokumente = embedded();
            station.stellungnahmen = embedded();
        }
        let vorgang = vorgang.into_conventional();
        assert!(!vorgang.stationen.is_empty());
        for station in &vorgang.stationen {
            assert_eq!(station.dokumente, expected);
            assert_eq!(station.stellungnahmen, expected);
        }

        let sitzung = Sitzung {
            tops: vec![Top {
                nummer: 1,
                titel: String::new(),
                vorgang_id: vec![],
                dokumente: embedded(),
            }],
            dokumente: embedded(),
            ..Sitzung::default()
        }
        .into_conventional();
        assert_eq!(sitzung.dokumente, expected);
        assert_eq!(sitzung.tops[0].dokumente, expected);
    }
}
