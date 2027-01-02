use crate::error::{Error, Result};
use crate::{Parlament, Vorgangstyp};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};
use tracing::{debug, info, trace};
use track_validation::Regex;

#[derive(Deserialize, Debug)]
#[serde(untagged)]
enum Track {
    Plain(String),
    Complex {
        track: String,
        alias: Vec<crate::Vorgangstyp>,
    },
}

#[derive(Deserialize)]
struct RawTracks {
    version: String,
    stations: BTreeMap<char, crate::Stationstyp>,
    tracks: BTreeMap<crate::Parlament, BTreeMap<crate::Vorgangstyp, Track>>,
}

pub struct Tracks {
    pub version: String,
    pub station_mapping: BTreeMap<crate::Stationstyp, char>,
    pub trackmap: BTreeMap<(crate::Parlament, crate::Vorgangstyp), Regex>,
    pub parl_class: (Box<[String]>, Box<[i32]>),
}

fn parl_classes() -> (Box<[String]>, Box<[i32]>) {
    let (mut v1, mut v2) = (vec![], vec![]);
    for p in Parlament::all_variants() {
        v1.push(p.to_string());
        v2.push(i32::from(p.class()));
    }
    (v1.into_boxed_slice(), v2.into_boxed_slice())
}
#[must_use]
pub fn vgtyp_classes() -> (Box<[String]>, Box<[i32]>) {
    let (mut v1, mut v2) = (vec![], vec![]);
    for p in Vorgangstyp::all_variants() {
        v1.push(p.to_string());
        v2.push(i32::from(p.class()));
    }
    (v1.into_boxed_slice(), v2.into_boxed_slice())
}

impl Tracks {
    /// Creates a new Track struct from a supplied file at runtime
    /// # Panics
    /// May panic if the file could not be found OR the parsing fails,
    /// but since that happens at program startup, it is not really an issue
    #[must_use]
    #[allow(clippy::expect_used, reason = "Only called at startup time")]
    pub fn new(path: &str) -> Self {
        let file = std::fs::read_to_string(std::path::Path::new(path)).unwrap_or_else(|error| {
            panic!("Expected to find a tracks file configured as: `{path}`. Error: {error}")
        });
        let rt: RawTracks =
            toml::from_str(&file).unwrap_or_else(|e| panic!("Trackfile could not be loaded: {e}"));
        let trackmap: BTreeMap<_, Regex> = rt
            .tracks
            .iter()
            .flat_map(|(parl, v)| {
                v.iter().flat_map(move |(&vtyp, track)| {
                    let (rx, alias) = match track {
                        Track::Plain(rx) => (rx, &[][..]),
                        Track::Complex { track, alias } => (track, alias.as_slice()),
                    };
                    let rx = Regex::new(rx).expect("Malformed track");
                    alias
                        .iter()
                        .copied()
                        .chain(std::iter::once(vtyp))
                        .map(move |t| ((*parl, t), rx.clone()))
                })
            })
            .collect();
        let automaton_sizes = trackmap
            .values()
            .map(Regex::estimated_mem_size)
            .sum::<usize>();
        info!("Track automata take up roughly {automaton_sizes} Bytes");
        let sm: BTreeMap<_, char> = rt.stations.iter().map(|(k, v)| (*v, *k)).collect();
        Self {
            version: rt.version,
            station_mapping: sm,
            trackmap,
            parl_class: parl_classes(),
        }
    }
    /// Validates a Vorgang, meaning it checks whether it adheres to the constraints specified
    /// in the tracks file.
    /// # Errors
    /// Fails to validate if:
    /// - there is more than one parliament of one legislative class in there
    /// - the track validation of any single-parliament track failed
    pub fn validate(&self, vg: &crate::Vorgang) -> Result<()> {
        let mut stations: Vec<&crate::Station> = vg.stationen.iter().collect();
        stations.sort_by_key(|s| (s.zp_start, s.meta_tiebreaker));
        let parls: BTreeSet<crate::Parlament> =
            stations.iter().map(|s| s.gremium.parlament).collect();
        Self::singular_legislative_class(&parls)?;

        if stations
            .iter()
            .any(|s| !self.station_mapping.contains_key(&s.typ))
        {
            return Err(Error::TrackValidation {
                error: "Vorgang contains unmapped station type (probably 'sonstig')".to_owned(),
            });
        }
        let mut validation_errors = Vec::new();
        for p in parls {
            trace!("now in parliament {p}");
            let regex = self.trackmap.get(&(p, vg.typ)).ok_or(
            Error::TrackValidation { error: format!("A vorgang of type {} is not specified for parliament {p}. If you believe this to be an error, open an issue: https://codeberg.org/PaZuFa/parlamentszusammenfasser/issues", vg.typ) }
            )?;
            trace!("Tracks retrieved");
            let p_subvec: Vec<&crate::Station> = stations
                .iter()
                .filter(|x| x.gremium.parlament == p)
                .copied()
                .collect();
            trace!("Subvec constructed");
            let p_substr: String = p_subvec
                .iter()
                .map(|s| self.station_mapping[&s.typ])
                .collect();
            trace!("Substr constructed: {:?}", p_substr);

            // matching and checking
            let (matched, consumed) = regex.matches(&p_substr);
            trace!("{:?} matched like so: {:?}", p_substr, (matched, consumed));
            if !matched {
                let conflicts: Vec<_> =
                    regex.conflicting_elements(&p_subvec, |s| self.station_mapping[&s.typ]);
                let conflicts_str = conflicts.iter().fold("Conflicts:".to_owned(), |accu, s| {
                    format!("{accu}\n({} / {})", s.zp_start, s.typ)
                });
                let station_ordering = p_subvec.iter().fold("Stations:".to_owned(), |accu, s| {
                    format!("{accu}\n({} / {})", s.zp_start, s.typ)
                });

                let reason = format!(
                    "The Vorgang with this station ordering: {station_ordering} has at least one station that is not adhering to the track for parliament {p} and vgtyp {}: {conflicts_str}",
                    vg.typ
                );
                debug!("{reason}");
                validation_errors.push(reason);
            }
        }
        if validation_errors.is_empty() {
            Ok(())
        } else {
            let fmt = validation_errors.iter().fold(
                "Track validation Failed. Reasons:\n".to_owned(),
                |a, new| format!("{a}\n{new}"),
            );
            Err(Error::TrackValidation { error: fmt })
        }
    }

    fn singular_legislative_class(parls: &BTreeSet<crate::Parlament>) -> Result<()> {
        let mut class = None;
        for p in parls {
            if class.is_none() {
                class = Some(p.class());
            } else if let Some(c) = class
                && c != p.class()
            {
                let s_parls: Vec<_> = parls.iter().map(ToString::to_string).collect();
                let reason = format!(
                    "The Vorgang contains Stations from more than one legislative class (parliament) in it's body: {s_parls:?}, which invalidates it"
                );
                debug!("{reason}");
                return Err(Error::TrackValidation { error: reason });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(
    clippy::arithmetic_side_effects,
    reason = "is either checked in test or can panic"
)]
mod test_regex {
    use super::*;
    use crate::generate;
    use crate::generate::random;
    use tracing_test::traced_test;

    fn open_tracks() -> super::Tracks {
        Tracks::new("tracks.toml")
    }

    #[tokio::test]
    async fn sonstig_station_run() {
        let tracks = open_tracks();

        let vg = crate::Vorgang {
            stationen: vec![crate::Station {
                typ: crate::Stationstyp::Sonstig,
                ..generate::default_station()
            }],
            ..generate::default_vorgang()
        };
        let res = tracks.validate(&vg);
        assert!(matches!(res, Err(Error::TrackValidation { .. })));
    }

    #[traced_test]
    #[tokio::test]
    async fn vorgang_validate_starmatching_consumption() {
        let tracks = open_tracks();

        let gremium = crate::Gremium {
            parlament: crate::Parlament::Bt,
            ..generate::default_gremium()
        };
        let stations = [
            ("2021-11-14T12:57:08Z", crate::Stationstyp::ParlVollvlsgn),
            ("2022-01-05T04:56:12Z", crate::Stationstyp::ParlGgentwurf),
            ("2022-10-24T13:02:26Z", crate::Stationstyp::ParlAusschber),
            ("2023-03-14T08:47:49Z", crate::Stationstyp::ParlAblehnung),
            ("2024-06-21T10:58:01Z", crate::Stationstyp::ParlAblehnung),
        ];
        let mut i = 0;
        let catastrophe = crate::Vorgang {
            stationen: stations
                .iter()
                .map(|(t, typ)| {
                    i += 1;
                    crate::Station {
                        zp_start: chrono::DateTime::parse_from_rfc3339(t.to_owned())
                            .expect("Hardcoded Date parsing failed")
                            .into(),
                        gremium: gremium.clone(),
                        typ: *typ,
                        ..random::seeded(i)
                    }
                })
                .collect(),
            ..random::seeded(1)
        };
        let res = tracks.validate(&catastrophe);
        assert!(matches!(res, Err(Error::TrackValidation { .. })));
    }

    #[tokio::test]
    async fn validate_vorgang_full_fail() {
        let tracks = open_tracks();
        let vorgang = crate::Vorgang {
            stationen: vec![crate::Station {
                typ: crate::Stationstyp::ParlAusschber,
                ..generate::default_station()
            }],
            ..generate::default_vorgang()
        };
        let res = tracks.validate(&vorgang);
        assert!(res.is_err(), "{res:?}");
    }

    #[tokio::test]
    async fn tiebreaker_orders_stations() {
        let tracks = open_tracks();
        let now = chrono::Utc::now();
        let vorgang = crate::Vorgang {
            stationen: vec![
                crate::Station {
                    typ: crate::Stationstyp::ParlInitiativ,
                    zp_start: now,
                    meta_tiebreaker: Some(2),
                    ..generate::default_station()
                },
                crate::Station {
                    typ: crate::Stationstyp::ParlVollvlsgn,
                    zp_start: now,
                    meta_tiebreaker: Some(1),
                    ..generate::default_station()
                },
            ],
            ..generate::default_vorgang()
        };
        let result = tracks.validate(&vorgang);
        assert!(result.is_err(), "{result:?}");

        let vorgang = crate::Vorgang {
            stationen: vec![
                crate::Station {
                    typ: crate::Stationstyp::ParlInitiativ,
                    zp_start: now,
                    meta_tiebreaker: Some(1),
                    ..generate::default_station()
                },
                crate::Station {
                    typ: crate::Stationstyp::ParlVollvlsgn,
                    zp_start: now,
                    meta_tiebreaker: Some(2),
                    ..generate::default_station()
                },
            ],
            ..generate::default_vorgang()
        };
        let result = tracks.validate(&vorgang);
        assert!(result.is_ok(), "{result:?}");
    }

    #[tokio::test]
    async fn validate_vorgang_formalia_wrong() {
        let tracks = open_tracks();
        let vorgang = generate::default_vorgang();
        let vorgang = crate::Vorgang {
            typ: crate::Vorgangstyp::GgLandVolk,
            ..vorgang
        };
        let res = tracks.validate(&vorgang);
        assert!(matches!(res, Err(Error::TrackValidation { .. })), "{res:?}");
    }
}
