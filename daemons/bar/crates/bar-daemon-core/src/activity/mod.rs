#[expect(
    clippy::disallowed_methods,
    reason = "the fingerprint of an entry is that of its JSON in the store (job 12)"
)]
pub(crate) mod agenda;
#[expect(
    clippy::disallowed_methods,
    reason = "the name of a source is the fingerprint of its JSON, and the store knows it by that (job 12)"
)]
mod agenda_adapter;
mod agenda_projection;
pub(crate) mod agenda_schedule;
pub(crate) mod agenda_store;
#[cfg(test)]
mod agenda_tests;
pub(crate) mod astronomy;
pub(crate) mod catalog;
pub(crate) mod config;
mod day;
mod ics;
#[expect(
    clippy::disallowed_methods,
    reason = "what a place and its forecast say is JSON in the store (job 12)"
)]
mod location_store;
pub(crate) mod locations;
pub(crate) mod model;
pub(crate) mod notifications;
#[expect(
    clippy::disallowed_methods,
    reason = "the search for places answers in JSON"
)]
pub(crate) mod place_search;
pub(crate) mod presentation;
pub(crate) mod provider;
pub(crate) mod refusal;
mod service;
#[expect(clippy::disallowed_methods, reason = "the forecast is JSON")]
mod weather;

pub(crate) use service::ActivityService;
