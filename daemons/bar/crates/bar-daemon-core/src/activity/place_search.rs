//! Bounded read-only city search; no frontend HTTP or implicit city writes.
use super::refusal::check;
use crate::location_place::{Place, Validate};
use anyhow::{Result, ensure};
use bar_api::activity::location::NotSearched;
use serde::Deserialize;
use shelllist_daemon_core::{
    field_name,
    socket::{NotDone, Refused, Rule},
};
use shelllist_daemon_tokio::frames::{refuse, say};
use std::time::Duration;

pub(crate) async fn search(query: &str) -> Result<Vec<Place>> {
    let query = query.trim();
    let (field, sentence) = (field_name!("query"), "Enter 2–120 characters");
    let length = Rule::Length {
        least: 2,
        most: 120,
    };
    check(
        (2..=120).contains(&query.chars().count()),
        field.clone(),
        length,
        sentence,
    )?;
    check(
        !query.chars().any(char::is_control),
        field,
        Rule::Form,
        sentence,
    )?;
    static GATE: tokio::sync::Mutex<Option<tokio::time::Instant>> =
        tokio::sync::Mutex::const_new(None);
    let mut gate = GATE
        .try_lock()
        .map_err(|_| busy("City search already in progress"))?;
    if gate.is_some_and(|last| last.elapsed() < Duration::from_millis(500)) {
        return Err(busy("City search rate limited; try again"));
    }
    *gate = Some(tokio::time::Instant::now());
    let found = ask(query).await;
    found.map_err(|error| say(NotSearched::Unreachable, format!("city search: {error:#}")))
}

fn busy(sentence: &'static str) -> anyhow::Error {
    refuse::<NotSearched>(Refused::NotDone(NotDone::Busy), sentence)
}

/// The service on the internet speaks JSON.
async fn ask(query: &str) -> Result<Vec<Place>> {
    let client = reqwest::Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()?;
    let mut response = client
        .get("https://geocoding-api.open-meteo.com/v1/search")
        .query(&[("name", query), ("count", "12"), ("format", "json")])
        .send()
        .await?
        .error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(
            bytes.len() + chunk.len() <= 65536,
            "City search response too large"
        );
        bytes.extend_from_slice(&chunk);
    }
    #[derive(Deserialize)]
    struct Reply {
        #[serde(default)]
        results: Vec<Candidate>,
    }
    #[derive(Deserialize)]
    struct Candidate {
        name: String,
        #[serde(default)]
        country: String,
        #[serde(default)]
        admin1: String,
        timezone: Option<String>,
        latitude: f64,
        longitude: f64,
    }
    let reply: Reply = serde_json::from_slice(&bytes)?;
    Ok(reply
        .results
        .into_iter()
        .take(12)
        .filter_map(|r| {
            let place = Place {
                name: r.name,
                country: r.country,
                region: r.admin1,
                timezone: r.timezone?,
                latitude: r.latitude,
                longitude: r.longitude,
            };
            place.validate().ok().map(|()| place)
        })
        .collect())
}
