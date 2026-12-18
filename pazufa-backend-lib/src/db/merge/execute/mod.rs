//! Handles merging of two datasets.
//! vorgang, station and dokument are mergeable, meaning their data is not atomic.
//! Stellungnahme is handled like dokument with the rest being overridable data points
//! `API_ID` or other uniquely identifying information is not overridden, but preserved.
//! array-like structures are merged by a modified union operation:
//! for each element:
//!     - if it is mergeable and one merge candidate found, merge
//!     - if it is not mergeable and has a match in the existing set, the existing element takes precedence and is not replaced
//!     - if it is not mergeable and has no match it is added to the set.
//! basic data items are to be overridden by newer information.
//! Excempt from this is the `api_id`, since this is a permanent document identifier.
use super::MatchState;
use super::candidates::vorgang_merge_candidates;
use crate::db::KeyIndex;
use crate::db::insert;
use crate::error::DataValidationError;
use crate::utils::notify::notify_ambiguous_match;
use crate::{PazufaServer, Result};
use pazufa_models as models;
use tracing::debug;
use uuid::Uuid;

pub(crate) mod dokument;
pub(crate) mod station;
pub(crate) mod vorgang;

pub(crate) use dokument::insert_or_merge_dok;
pub(crate) use station::execute_merge_station;

pub(crate) async fn run_integration(
    model: &models::Vorgang,
    scraper_id: Uuid,
    collector_key: KeyIndex,
    server: &PazufaServer,
) -> Result<()> {
    let mut tx = server.sqlx_db.begin().await?;
    let candidates = vorgang_merge_candidates(model, &mut *tx, server).await?;
    match candidates {
        MatchState::NoMatch => {
            insert::insert_vorgang(model, scraper_id, collector_key, &mut tx, server).await?;
        }
        MatchState::ExactlyOne(one) => {
            debug!(api_id = %model.api_id, db_id = one, "Unique Match, merging...");
            vorgang::execute_merge_vorgang(model, one, scraper_id, collector_key, &mut tx, server)
                .await?;
        }
        MatchState::Ambiguous(many) => {
            debug!(api_id = %model.api_id, matches = ?many, "Ambiguous match for Vorgang");
            let api_ids = sqlx::query_scalar!(
                "SELECT api_id FROM vorgang WHERE id=ANY($1::int4[])",
                &many[..]
            )
            .fetch_all(&mut *tx)
            .await?;
            notify_ambiguous_match(&api_ids, model, "merging vorgang")?;
            tx.rollback().await?;
            return Err(DataValidationError::AmbiguousMatch {
                message: format!(
                    "Tried to merge object with id `{}`, found {} matching VGs.",
                    model.api_id,
                    many.len()
                ),
            }
            .into());
        }
    }
    tx.commit().await?;
    Ok(())
}

#[cfg(test)]
mod scenariotest {
    use crate::api::SortArrays;
    use crate::utils::testing::{TestSetup, generate, generate::random};
    use crate::{PazufaServer, Result, api::PaginationResponsePart, db::retrieve};
    use pazufa_models::{self as models, RoundTimestamp};
    use uuid::Uuid;

    struct Scenario {
        context: Vec<models::Vorgang>,
        object: models::Vorgang,
        expected: Vec<models::Vorgang>,
        shouldfail: bool,
        test_setup: TestSetup,
    }
    struct ScenarioBuilder {
        context: Vec<models::Vorgang>,
        object: Option<models::Vorgang>,
        expected: Vec<models::Vorgang>,
        shouldfail: bool,
        name: &'static str,
    }
    impl ScenarioBuilder {
        fn with_context(mut self, context: Vec<models::Vorgang>) -> Self {
            self.context = context;
            self
        }
        fn with_expectation(mut self, expectation: Vec<models::Vorgang>) -> Self {
            self.expected = expectation
                .into_iter()
                .map(RoundTimestamp::into_rounded)
                .collect();
            self.expected
                .iter_mut()
                .for_each(crate::api::SortArrays::sort_arrays);
            self.expected.sort_by_key(|a| a.api_id);
            self
        }
        fn with_test_object(mut self, obj: models::Vorgang) -> Self {
            self.object = Some(obj);
            self
        }

        #[allow(unused, reason = "Future proofing for negative test.")]
        fn with_should_fail(mut self, shouldfail: bool) -> Self {
            self.shouldfail = shouldfail;
            self
        }

        async fn build(self) -> Scenario {
            Scenario {
                context: self.context,
                expected: self.expected,
                object: self.object.expect("Expected object to be set"),
                shouldfail: self.shouldfail,
                test_setup: TestSetup::new(self.name).await,
            }
        }
    }
    impl Scenario {
        fn builder(name: &'static str) -> ScenarioBuilder {
            ScenarioBuilder {
                context: vec![],
                object: None,
                expected: vec![],
                shouldfail: false,
                name,
            }
        }

        async fn run(&self) -> Result<()> {
            self.build_context(&self.test_setup.server).await?;
            self.place_object(&self.test_setup.server).await?;
            tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
            self.check_result(&self.test_setup.server).await?;
            self.test_setup.teardown().await;
            Ok(())
        }

        async fn build_context(&self, server: &PazufaServer) -> Result<()> {
            for obj in &self.context {
                super::run_integration(obj, Uuid::nil(), 1, server).await?;
            }
            Ok(())
        }
        async fn place_object(&self, server: &PazufaServer) -> Result<()> {
            super::run_integration(&self.object, Uuid::nil(), 1, server).await?;
            Ok(())
        }
        async fn check_result(&self, server: &PazufaServer) -> Result<()> {
            let paramock = retrieve::VGGetParameters::default();
            let mut tx = server
                .sqlx_db
                .begin()
                .await
                .expect("Failed to create database transaction.");
            // contains(results, prp)
            let (_db_prp, db_contents) = retrieve::vorgang_by_parameter(
                paramock,
                None,
                Some(PaginationResponsePart::MAX_PER_PAGE),
                true,
                &mut tx,
            )
            .await
            .expect("Failed to get valid server response when trying to get vorgang by id.");
            let mut db_contents: Vec<_> = db_contents
                .into_iter()
                .map(RoundTimestamp::into_rounded)
                .collect();
            db_contents
                .iter_mut()
                .for_each(crate::api::SortArrays::sort_arrays);
            db_contents.sort_by_key(|a| a.api_id);

            tx.commit().await?;
            // if the scenario failed, but should not fail
            if self.expected != db_contents && !self.shouldfail {
                let exp_content = self
                    .expected
                    .iter()
                    .map(|x| {
                        serde_json::to_string_pretty(x)
                            .expect("Failed to serialize Vorgang to JSON.")
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let dbv_content = db_contents
                    .iter()
                    .map(|x| {
                        serde_json::to_string_pretty(x)
                            .expect("Failed to serialize Vorgang to JSON.")
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                std::fs::write(
                    format!("tests/{}_dump.json", self.test_setup.name),
                    format!("{{\n\"expected\": [{exp_content}],\n\"actual\": [{dbv_content}]}}"),
                )
                .expect("Failed to write to file.");
                return Err(crate::error::PazufaError::Other {
                    message: format!(
                        "Expected and Actual Contents were not equal. Dump: tests/{}_dump.json",
                        self.test_setup.name
                    ),
                });
            }
            // if on the scenario worked out as naively expected, but should have failed
            if self.expected == db_contents && self.shouldfail {
                return Err(crate::error::PazufaError::Other {
                    message: "Expected Case to fail, but actual output was equal to expectation"
                        .to_owned(),
                });
            }
            Ok(())
        }
    }
    fn vg_to_expected_shape(mut vg: models::Vorgang) -> models::Vorgang {
        vg.sort_arrays();
        vg
    }
    // one in, again one in, one out
    #[tokio::test]
    #[tracing_test::traced_test]
    async fn test_idempotenz() {
        let vg = generate::default_vorgang();
        let scenario = Scenario::builder("idempotenz")
            .with_context(vec![vg.clone()])
            .with_test_object(vg.clone())
            .with_expectation(vec![vg_to_expected_shape(vg)])
            .build()
            .await;
        if let Err(e) = scenario.run().await {
            panic!("Scenario \"idempotenz\" failed with the following error: {e}")
        }
    }
    #[tokio::test]
    async fn test_merge_matching_identifier() {
        let vg = generate::default_vorgang();

        let mut vg2 = generate::default_vorgang();
        vg2.api_id = Uuid::nil(); // take out api id matching
        vg2.titel = "Anderer Titel".to_string();
        vg2.stationen = vec![]; // take out vorwort matching

        let mut vg_exp = vg.clone();
        vg_exp.titel = vg2.titel.clone();
        vg_exp.stationen = vg.stationen.clone();

        let scenario = Scenario::builder("merge_matching_ids")
            .with_context(vec![vg])
            .with_test_object(vg2)
            .with_expectation(vec![vg_to_expected_shape(vg_exp)])
            .build()
            .await;
        if let Err(e) = scenario.run().await {
            panic!("Scenatio \"merge_matching_ids\" failed with the following error: {e}")
        }
    }
    #[allow(unsafe_code, reason = "Repeated acces of manually set `Option`s.")]
    #[tokio::test]
    async fn test_link_ini_ids_merging() {
        let vg = generate::default_vorgang();
        let mut vg_mod = vg.clone();
        vg_mod.links = vec!["https://example.com".to_string()];
        vg_mod.ids = vec![models::VgIdent {
            id: "einzigartig und anders".to_string(),
            typ: "initdrucks".to_owned(),
        }];
        vg_mod.initiatoren = vec![random::seeded(0)];

        let mut vg_exp = vg.clone();
        vg_exp.links = []
            .iter()
            .chain(vg.links.iter())
            .chain(vg_mod.links.iter())
            .cloned()
            .collect(); //merged
        vg_exp.links.sort();
        vg_exp.ids = []
            .iter()
            .chain(vg.ids.iter())
            .chain(vg_mod.ids.iter())
            .cloned()
            .collect(); //merged
        vg_exp.ids.sort_by(|a, b| a.id.cmp(&b.id));
        vg_exp.initiatoren = []
            .iter()
            .chain(vg.initiatoren.iter())
            .chain(vg_mod.initiatoren.iter())
            .cloned()
            .collect(); //merged
        vg_exp
            .initiatoren
            .sort_by(|a, b| a.organisation.cmp(&b.organisation));
        let scenario = Scenario::builder("link_ini_ids_merging")
            .with_context(vec![vg])
            .with_test_object(vg_mod)
            .with_expectation(vec![vg_to_expected_shape(vg_exp)])
            .build()
            .await;

        if let Err(e) = scenario.run().await {
            panic!("Scenatio \"link_ini_ids_merging\" failed with the following error: {e}")
        }
    }
    #[tokio::test]
    async fn test_vorgang_weak_property_change_override() {
        let vg = generate::default_vorgang();
        let mut vg_mod = vg.clone();
        vg_mod.titel = "Testtitel".to_string();
        vg_mod.kurztitel = Some("Testkurztitel".to_string());
        vg_mod.wahlperiode = 20;
        vg_mod.verfassungsaendernd = true;
        let scenario = Scenario::builder("weak_prop_change_override")
            .with_context(vec![vg.clone()])
            .with_test_object(vg_mod.clone())
            .with_expectation(vec![vg_to_expected_shape(vg_mod)])
            .build()
            .await;

        if let Err(e) = scenario.run().await {
            panic!("Scenatio \"weak_prop_change_override\" failed with the following error: {e}")
        }
    }
    #[tokio::test]
    async fn test_vorgang_ressort_sachgebiete_merging() {
        let mut vg = generate::default_vorgang();
        vg.ressort = Some(models::enumerations::Ressort::Arbeit);
        vg.sachgebiete = vec![models::enumerations::Sachgebiet::Wahlen];

        let mut vg_mod = vg.clone();
        vg_mod.ressort = Some(models::enumerations::Ressort::Bildung);
        vg_mod.sachgebiete = vec![models::enumerations::Sachgebiet::Parlament];

        let mut vg_exp = vg.clone();
        vg_exp.ressort = vg_mod.ressort; // ressort is overridden by the incoming change
        vg_exp.sachgebiete = []
            .iter()
            .chain(vg.sachgebiete.iter())
            .chain(vg_mod.sachgebiete.iter())
            .copied()
            .collect(); // sachgebiete are merged via union

        let scenario = Scenario::builder("vorgang_ressort_sachgebiete_merging")
            .with_context(vec![vg])
            .with_test_object(vg_mod)
            .with_expectation(vec![vg_to_expected_shape(vg_exp)])
            .build()
            .await;

        if let Err(e) = scenario.run().await {
            panic!(
                "Scenatio \"vorgang_ressort_sachgebiete_merging\" failed with the following error: {e}"
            )
        }
    }
    #[tokio::test]
    async fn test_not_merged_but_separate() {
        let vg = generate::default_vorgang();
        let mut vg2 = vg.clone();
        vg2.api_id = uuid::uuid!("b18bee64-c0ff-eeee-ff1c-deadbeef3452");
        vg2.ids = vec![];

        let mut stat = generate::default_station();
        stat.api_id = Some(uuid::uuid!("b18bee64-c0ff-eeee-ff1c-deadbeef4732"));
        stat.typ = models::Stationstyp::PreparlRegent;
        stat.dokumente = vec![];
        vg2.stationen = vec![stat];

        vg2.titel = "Ich Mag Moneten und deshalb ist das ein anderes Gesetz".to_string();
        let scenario = Scenario::builder("not_merged_but_separate")
            .with_context(vec![vg.clone()])
            .with_test_object(vg2.clone())
            .with_expectation(vec![vg_to_expected_shape(vg), vg_to_expected_shape(vg2)])
            .build()
            .await;
        if let Err(e) = scenario.run().await {
            panic!("Scenatio \"not_merged_but_separate\" failed with the following error: {e}")
        }
    }
    #[tokio::test]
    async fn test_schlagwort_duplicate_elimination_and_formatting() {
        let mut vg = generate::default_vorgang();
        vg.schlagworte = vec!["AiNz".to_string(), "ainz".to_string(), "AINZ".to_string()];
        let vg2 = vg.clone();

        let mut vg_exp = vg.clone();
        vg_exp.schlagworte = vec!["ainz".to_string()];
        let scenario = Scenario::builder("schlagwort_duplicate_elimination_and_formatting")
            .with_context(vec![vg])
            .with_test_object(vg2)
            .with_expectation(vec![vg_to_expected_shape(vg_exp)])
            .build()
            .await;

        if let Err(e) = scenario.run().await {
            panic!(
                "Scenatio \"schlagwort_duplicate_elimination_and_formatting\" failed with the following error: {e}"
            )
        }
    }
    #[tokio::test]
    async fn test_station_merging_on_weak_property_changes() {
        let vg = generate::default_vorgang();
        let mut vg2 = vg.clone();
        vg2.stationen[0].link = Some("https://other.link".to_string());
        vg2.stationen[0].titel = Some("Weirder anderer Titel".to_string());
        vg2.stationen[0].zp_modifiziert = Some(chrono::Utc::now());
        vg2.stationen[0].gremium_federf = Some(true);
        vg2.stationen[0].zp_start = chrono::Utc::now();

        let scenario = Scenario::builder("station_weak_props_change")
            .with_context(vec![vg])
            .with_test_object(vg2.clone())
            .with_expectation(vec![vg_to_expected_shape(vg2)])
            .build()
            .await;

        if let Err(e) = scenario.run().await {
            panic!("Scenatio \"station_weak_props_change\" failed with the following error: {e}")
        }
    }
    #[tokio::test]
    async fn test_dokument_merging_on_weak_property_changes() {
        let modified_dokument = models::Dokument {
            api_id: Some(uuid::uuid!("b18bee64-c0ff-ff0c-ff1c-deadbeef4732")),
            titel: "Anderer Titel".to_string(),
            ..generate::default_dokument()
        };
        let modified_stellungnahme = models::Dokument {
            api_id: Some(uuid::uuid!("b18bee64-c0ff-ff1c-ff1c-deadbeef4732")),
            titel: "Anderer Titel für ne Stellungnahme".to_string(),
            ..generate::default_stellungnahme()
        };
        let modified_docs_vorgang = models::Vorgang {
            stationen: vec![models::Station {
                dokumente: vec![models::DokumentOrApiId::Dokument(Box::new(
                    modified_dokument.clone(),
                ))],
                stellungnahmen: vec![models::DokumentOrApiId::Dokument(Box::new(
                    modified_stellungnahme.clone(),
                ))],
                ..generate::default_station()
            }],
            ..generate::default_vorgang()
        };
        let expected_vorgang = models::Vorgang {
            stationen: vec![models::Station {
                dokumente: vec![models::DokumentOrApiId::Dokument(Box::new(
                    models::Dokument {
                        api_id: generate::default_dokument().api_id,
                        ..modified_dokument.clone()
                    },
                ))],
                stellungnahmen: vec![models::DokumentOrApiId::Dokument(Box::new(
                    models::Dokument {
                        api_id: generate::default_stellungnahme().api_id,
                        ..modified_stellungnahme.clone()
                    },
                ))],
                ..generate::default_station()
            }],
            ..generate::default_vorgang()
        };
        let scenario = Scenario::builder("dokument_merging_on_weak_property_changes")
            .with_context(vec![generate::default_vorgang()])
            .with_test_object(modified_docs_vorgang)
            .with_expectation(vec![vg_to_expected_shape(expected_vorgang)])
            .build()
            .await;

        scenario.run().await.expect("Scenario \"dokument_merging_on_weak_property_changes\" failed with the following error: {e}");
    }
    #[tokio::test]
    async fn vg_level_schlagworte_are_ignored_on_merge() {
        let default_schlagworte = generate::default_vorgang().schlagworte;
        let schlagworte = default_schlagworte
            .into_iter()
            .chain(
                [
                    "kartenspiele".to_owned(),
                    "wolpertingerkraftbrühe".to_owned(),
                    "nukleares-armageddon".to_owned(),
                ]
                .into_iter(),
            )
            .collect();
        let test_vorgang = models::Vorgang {
            schlagworte,
            ..generate::default_vorgang()
        };
        let scenario = Scenario::builder("vg_level_schlagworte_are_ignored_on_merge")
            .with_context(vec![generate::default_vorgang()])
            .with_test_object(test_vorgang.clone())
            .with_expectation(vec![vg_to_expected_shape(test_vorgang)])
            .build()
            .await;
        scenario
            .run()
            .await
            .expect("Scenario failed with the following error: {e}");
    }
}
