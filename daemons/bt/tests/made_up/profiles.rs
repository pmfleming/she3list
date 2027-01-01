//! The services that programs register with BlueZ, one more part of the made-up one.
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};
use zbus::{Connection, DBusError, OwnedObjectPath, fdo, message::Header};

use super::bluez::Held;

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum Error {
    #[zbus(error)]
    ZBus(zbus::Error),
    AlreadyExists(String),
}

pub struct Profile {
    pub owner: String,
    path: OwnedObjectPath,
    service: String,
}

/// As in BlueZ, a service is there once, and is free again when its owner has left the bus.
#[derive(Clone, Default)]
pub struct Profiles {
    pub registered: Arc<Mutex<Vec<Profile>>>,
    pub held: Held,
}

#[zbus::interface(name = "org.bluez.ProfileManager1")]
impl Profiles {
    async fn register_profile(
        &self,
        path: OwnedObjectPath,
        service: String,
        _options: HashMap<String, zbus::OwnedVariant>,
        #[zbus(header)] header: Header<'_>,
        #[zbus(connection)] bus: &Connection,
    ) -> Result<(), Error> {
        let bus = fdo::DBusProxy::new(bus).await?;
        let owner = {
            let registered = self.registered.lock().unwrap();
            let holder = registered.iter().find(|it| it.service == service);
            holder.map(|it| it.owner.clone())
        };
        if let Some(owner) = owner {
            let owner = owner.as_str().try_into()?;
            if bus.name_has_owner(owner).await.map_err(zbus::Error::from)? {
                return Err(Error::AlreadyExists(service));
            }
        }
        let owner = header.sender().unwrap().to_string();
        let mut registered = self.registered.lock().unwrap();
        registered.retain(|it| it.service != service);
        registered.push(Profile {
            owner,
            path,
            service,
        });
        Ok(())
    }
    async fn unregister_profile(&self, path: OwnedObjectPath, #[zbus(header)] header: Header<'_>) {
        self.held.pass("UnregisterProfile").await;
        let sender = header.sender().unwrap().as_str();
        let mut registered = self.registered.lock().unwrap();
        registered.retain(|it| it.owner != sender || it.path != path);
    }
}
