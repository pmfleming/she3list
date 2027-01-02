//! The largest answers. An answer has at most 16 MiB, and whatever is longer is refused whole.
use anyhow::{Context as _, Result, ensure};
use nm_api::{
    network::{DiscoverServices, Inventory},
    params::{AddressFamily, DiscoveryServicesParams},
    wifi::{Saved, Status},
};
use shelllist_daemon_core::{
    api::Call,
    socket::{Refused, Unknown},
};

use super::{give, refuse, session, with};
use crate::test_support::workflows::saved_activation::saved_profile;

const PROFILES: usize = 150;

/// NetworkManager has no bound for its profiles, so that of an answer is the one that counts.
#[test]
fn all_profiles_that_an_answer_can_have() -> Result<()> {
    session(
        concat!(module_path!(), "::all_profiles_that_an_answer_can_have"),
        |bus| {
            let fake = with([])(bus)?;
            fake.save_profiles(PROFILES)?;
            Ok(fake)
        },
        async |session| {
            let mut peer = session.peer().await?;
            let name = |bytes: usize| -> Result<String> {
                let name = "n".repeat(bytes);
                let mut settings = saved_profile(0)?;
                let connection = settings.get_mut("connection").context("its name")?;
                connection.insert("id".into(), crate::variant::owned_value(name.as_str())?);
                session.state().settings = settings;
                Ok(name)
            };
            let longest = name(105 * 1024)?;
            let saved = give::<Saved>(&mut peer, &()).await?;
            assert_eq!(saved.len(), PROFILES);
            ensure!(saved.iter().all(|one| one.id == longest));
            nearly_full::<Saved>(saved)?;
            let inventory = give::<Inventory>(&mut peer, &()).await?;
            assert_eq!(inventory.connections.len(), PROFILES);
            ensure!(inventory.connections.iter().all(|one| one.id == longest));
            nearly_full::<Inventory>(inventory)?;

            // Nothing is left out without a word, and the connection goes on.
            name(120 * 1024)?;
            let refused = refuse::<Saved>(&mut peer, &()).await?;
            assert_eq!(refused, Refused::Unknown(Unknown::TooLarge));
            let refused = refuse::<Inventory>(&mut peer, &()).await?;
            assert_eq!(refused, Refused::Unknown(Unknown::TooLarge));
            give::<Status>(&mut peer, &()).await?;
            Ok(())
        },
    )
}

fn nearly_full<C: Call>(result: C::Result) -> Result<()> {
    let (length, most) = (C::write_answer(&Ok(result))?.length(), C::MOST_ANSWER);
    ensure!((most - most / 16..=most).contains(&length), "{length}");
    Ok(())
}

const SERVICE: &str = "_googlecast._tcp";
/// The most that the daemon resolves for one question.
const SERVICES: usize = 128;

/// A network that is full of devices, and each says as much as a packet of mDNS can have,
/// which is 9000 bytes.
struct Crowd;

type Address = (i32, i32, Vec<u8>);
type Service = (u16, u16, u16, String, Vec<Address>, String);

#[zbus::interface(name = "org.freedesktop.resolve1.Manager")]
impl Crowd {
    fn resolve_record(
        &self,
        _interface: i32,
        name: &str,
        class: u16,
        kind: u16,
        _flags: u64,
    ) -> (Vec<(i32, u16, u16, Vec<u8>)>, u64) {
        let labels = |name: &str| {
            let mut bytes = Vec::new();
            for label in name.split('.') {
                bytes.push(u8::try_from(label.len()).unwrap());
                bytes.extend(label.as_bytes());
            }
            bytes.push(0);
            bytes
        };
        // One more than is resolved.
        let records = (0..=SERVICES).map(|number| {
            let pointer = labels(&format!("{number:n>63}.{name}"));
            let mut record = labels(name);
            record.extend(kind.to_be_bytes());
            record.extend(class.to_be_bytes());
            record.extend(120_u32.to_be_bytes());
            record.extend(u16::try_from(pointer.len()).unwrap().to_be_bytes());
            record.extend(pointer);
            (1, class, kind, record)
        });
        (records.collect(), 0)
    }

    #[expect(clippy::type_complexity, reason = "systemd-resolved gives this")]
    fn resolve_service(
        &self,
        interface: i32,
        name: &str,
        kind: &str,
        domain: &str,
        _family: i32,
        _flags: u64,
    ) -> (Vec<Service>, Vec<Vec<u8>>, String, String, String, u64) {
        let host = format!("{}.local", "h".repeat(63));
        let service = (
            0,
            0,
            8009,
            host.clone(),
            vec![(interface, 10, vec![0xfe; 16])],
            host,
        );
        let text = format!("key={}", "v".repeat(251)).into_bytes();
        let texts = vec![text; 9000 / 256];
        (
            vec![service],
            texts,
            name.into(),
            kind.into(),
            domain.into(),
            0,
        )
    }
}

#[test]
fn all_services_that_are_resolved_at_once() -> Result<()> {
    session(
        concat!(module_path!(), "::all_services_that_are_resolved_at_once"),
        with([]),
        async |session| {
            let mut peer = session.peer().await?;
            let bus = session.fake.peer.server.inner();
            let server = bus.object_server();
            server.at("/org/freedesktop/resolve1", Crowd).await?;
            bus.request_name("org.freedesktop.resolve1").await?;
            let which = DiscoveryServicesParams {
                service_type: SERVICE.into(),
                name: None,
                interface_index: None,
                family: AddressFamily::Any,
            };
            let found = give::<DiscoverServices>(&mut peer, &which).await?;
            assert_eq!(found.services.len(), SERVICES, "{:?}", found.warnings);
            // That there were more is said.
            assert_eq!(found.warnings.len(), 1, "{:?}", found.warnings);
            ensure!(found.services.iter().all(|one| one.txt.len() == 35));
            let length = DiscoverServices::write_answer(&Ok(found))?.length();
            ensure!(length > 2 * 1024 * 1024, "{length}");
            Ok(())
        },
    )
}
