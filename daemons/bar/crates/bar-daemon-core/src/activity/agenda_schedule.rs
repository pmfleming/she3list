//! Validate editor wall-time text natively before reducing it to instants.
use super::{
    agenda_projection::date,
    agenda_store::model::{Schedule, ScheduleMode, validate_schedule},
    refusal::{check, wrong},
};
use anyhow::Result;
use bar_api::activity::agenda::{NotATime, TypedSchedule};
use chrono::{DateTime, Offset};
use shelllist_daemon_core::{
    field_name,
    socket::{FieldName, Rule},
};
use shelllist_daemon_tokio::frames::say;

pub(crate) fn parse(request: TypedSchedule) -> Result<Schedule> {
    let start = (request.start_text.as_str(), field_name!("start_text"));
    let end = (request.end_text.as_str(), field_name!("end_text"));
    let timezone = (request.timezone.as_str(), field_name!("timezone"));
    for (text, field) in [&start, &end, &timezone] {
        let most = 128;
        check(
            text.len() <= most as usize,
            field.clone(),
            Rule::Length { least: 0, most },
            "schedule text too long",
        )?;
    }
    let schedule = match request.mode {
        ScheduleMode::Date => {
            let civil = |(text, field): (&str, FieldName)| {
                given(text)
                    .map(|text| {
                        date(text)
                            .map(|day| day.to_string())
                            .map_err(|error| wrong(field, Rule::Form, error.to_string()))
                    })
                    .transpose()
            };
            Schedule {
                start_date: civil(start)?,
                end_date: civil(end)?,
                ..Schedule::default()
            }
        }
        ScheduleMode::Timed => {
            let (text, field) = timezone;
            let zone: chrono_tz::Tz = text
                .parse()
                .map_err(|_| wrong(field, Rule::Form, "timed schedule requires IANA timezone"))?;
            let instant = |(text, field)| {
                given(text)
                    .map(|text| instant(text, field, zone))
                    .transpose()
            };
            Schedule {
                mode: ScheduleMode::Timed,
                start_unix_ms: instant(start)?,
                end_unix_ms: instant(end)?,
                timezone: Some(zone.name().into()),
                ..Schedule::default()
            }
        }
    };
    // Each of them is right by now, and only the order of the two can be wrong.
    let against_start = || Rule::Against {
        other: field_name!("start_text"),
    };
    validate_schedule(&schedule, false)
        .map_err(|error| wrong(field_name!("end_text"), against_start(), error.to_string()))?;
    Ok(schedule)
}

/// `None` for an empty field, which is no time.
fn given(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|text| !text.is_empty())
}

fn instant(text: &str, field: FieldName, zone: chrono_tz::Tz) -> Result<i64> {
    let supplied = DateTime::parse_from_rfc3339(text).map_err(|_| {
        let sentence = "use RFC3339 date/time with explicit chosen offset";
        wrong(field, Rule::Form, sentence)
    })?;
    let actual = supplied.with_timezone(&zone);
    if actual.naive_local() != supplied.naive_local() || actual.offset().fix() != *supplied.offset()
    {
        let sentence = format!(
            "local time/offset is invalid for {zone}; correct DST gap or choose the matching offset"
        );
        return Err(say(NotATime::NotOnTheClock, sentence));
    }
    Ok(supplied.timestamp_millis())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offsets_are_chosen_and_verified_not_normalized() {
        let parse = |s: &str| {
            super::parse(TypedSchedule {
                mode: ScheduleMode::Timed,
                start_text: s.into(),
                end_text: String::new(),
                timezone: "Europe/Berlin".into(),
            })
        };
        for s in [
            "2026-03-29T02:30:00+01:00",
            "2026-03-29T02:30:00+02:00",
            "2026-02-30T10:00:00+01:00",
            "2026-10-25T02:30:00",
            "2026-10-25T02:30:00+00:00",
        ] {
            assert!(parse(s).is_err(), "{s}");
        }
        let a = parse("2026-10-25T02:30:00+02:00").unwrap();
        let b = parse("2026-10-25T02:30:00+01:00").unwrap();
        assert_eq!(
            b.start_unix_ms.unwrap() - a.start_unix_ms.unwrap(),
            3_600_000
        );
        assert!(parse("2026-03-29T03:30:00+02:00").is_ok());
    }
}
