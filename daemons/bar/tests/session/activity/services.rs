//! What `activity-daemon` finds on the system bus, made up: the time zone of the computer and
//! the service that knows where it is.
use std::sync::{Arc, Mutex, MutexGuard};

use anyhow::Result;
use bar_api::activity::location::{LocationControl, Place};
use serde_json::{Value, json};
use zbus::{fdo, object_server::SignalEmitter};

use crate::support::Session;

struct Timedate;

#[zbus::interface(name = "org.freedesktop.timedate1")]
impl Timedate {
    #[zbus(property)]
    fn timezone(&self) -> &str {
        "Europe/Lisbon"
    }
}

/// The time zone of the computer, and nothing else.
pub async fn serve_timezone(session: &Session) -> Result<()> {
    let server = session.connection.object_server();
    server.at("/org/freedesktop/timedate1", Timedate).await?;
    let name = "org.freedesktop.timedate1";
    session.connection.request_name(name).await?;
    Ok(())
}

/// What becomes of the next changes of the location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    Willing,
    /// The rules of the system say no.
    Denying,
    /// It is made, and the answer is lost.
    Silent,
}

/// The location service, as the tests set it.
pub struct Authority {
    mood: Mutex<Mood>,
    control: Mutex<LocationControl>,
    /// What it was asked to do, in its own words.
    asked: Mutex<Vec<Value>>,
}

impl Authority {
    pub fn is(&self, mood: Mood) {
        *self.mood.lock().unwrap() = mood;
    }

    pub fn control(&self) -> MutexGuard<'_, LocationControl> {
        self.control.lock().unwrap()
    }

    pub fn asked(&self) -> Vec<Value> {
        self.asked.lock().unwrap().clone()
    }

    fn allowed(&self) -> fdo::Result<Mood> {
        let mood = *self.mood.lock().unwrap();
        if mood == Mood::Denying {
            return Err(fdo::Error::AccessDenied("not authorized".into()));
        }
        Ok(mood)
    }

    /// As the real one: another revision is refused, and a paused one only goes on.
    fn change(&self, request: Value) -> fdo::Result<()> {
        let mut control = self.control();
        if request["revision"] != control.revision {
            return Err(fdo::Error::Failed("location changed".into()));
        }
        let resume = request["intent"] == "resume";
        if control.paused && !resume {
            return Err(fdo::Error::Failed("location is paused".into()));
        }
        let place: Option<Place> = serde_json::from_value(request["place"].clone()).unwrap();
        control.revision += 1;
        control.paused = false;
        control.manual = place.is_some();
        control.effective_place = place;
        control.operation_id = request["request_id"].as_str().map(Into::into);
        control.operation_status = Some("done".into());
        drop(control);
        self.asked.lock().unwrap().push(request);
        Ok(())
    }
}

struct Service(Arc<Authority>);

/// It answers in JSON, which is the text of its interface.
#[zbus::interface(name = "org.laufan.LocationTimezone")]
impl Service {
    fn get_state(&self) -> fdo::Result<String> {
        self.0.allowed()?;
        let control = self.0.control().clone();
        let accepted = control.effective_place.as_ref().map(|place| {
            json!({
                "timezone": place.timezone, "latitude": place.latitude,
                "longitude": place.longitude, "verified_at": 1_767_225_600.0,
                "source": "manual", "accuracy_meters": null,
            })
        });
        let status = json!({"message": "", "accepted_revision": control.revision});
        let state = json!({"accepted": accepted, "control": control, "status": status});
        Ok(state.to_string())
    }

    fn get_control(&self) -> fdo::Result<String> {
        self.0.allowed()?;
        Ok(serde_json::to_string(&*self.0.control()).unwrap())
    }

    fn set_location_policy(&self, request: &str) -> fdo::Result<String> {
        let mood = self.0.allowed()?;
        self.0.change(serde_json::from_str(request).unwrap())?;
        if mood == Mood::Silent {
            return Err(fdo::Error::NoReply("it did not answer in time".into()));
        }
        self.get_control()
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>, revision: u64) -> zbus::Result<()>;
}

pub async fn serve_location(session: &Session) -> Result<Arc<Authority>> {
    let authority = Arc::new(Authority {
        mood: Mutex::new(Mood::Willing),
        control: Mutex::new(LocationControl {
            available: true,
            revision: 1,
            manual: false,
            paused: false,
            uncertain: false,
            effective_place: None,
            operation_id: None,
            operation_status: None,
        }),
        asked: Mutex::default(),
    });
    let service = Service(authority.clone());
    let server = session.connection.object_server();
    server.at("/org/laufan/LocationTimezone", service).await?;
    let name = "org.laufan.LocationTimezone";
    session.connection.request_name(name).await?;
    Ok(authority)
}

/// Somebody else changed it, and the service says so.
pub async fn tell(session: &Session, authority: &Authority) -> Result<()> {
    let revision = authority.control().revision;
    let path = "/org/laufan/LocationTimezone";
    let emitter = SignalEmitter::new(&session.connection, path)?;
    Service::changed(&emitter, revision).await?;
    Ok(())
}
