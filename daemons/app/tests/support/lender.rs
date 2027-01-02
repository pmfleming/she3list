//! Whoever lends the workspaces, made up: it takes note of what it is asked, and there is no
//! workspace behind any of it.
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

use anyhow::Result;
use bar_api::{
    CompositorDaemon,
    compositor::workspaces::{
        self, Close, CloseRecord, Command, Context, Create, Done, FocusRequest, Here, Lease,
        Lookup, NotDone, Placement, Recorded, Reservation, ReservationStatus, WorkspacesChanged,
    },
};
use shelllist_daemon_core::{
    api::Daemon as _,
    socket::{Answer, Never, Refused},
};
use shelllist_daemon_tokio::frames::{Asker, FrameLimits, FrameListener, States};
use tokio::task::JoinHandle;

/// Where it says that the user is, and the first workspace that it makes.
pub const HERE: i64 = 2;
pub const NEW: i64 = 41;
const NOTHING_TO_DO: Refused<NotDone> = Refused::Said(NotDone::SwitchedOff);

#[derive(Default)]
pub struct Books {
    pub reserved: Mutex<Vec<Reservation>>,
    pub placed: Mutex<Vec<Placement>>,
    pub released: AtomicUsize,
}

#[derive(Default)]
struct Served(Arc<Books>);

shelllist_daemon_tokio::serve_tables! {
    service: Served;
    daemon: CompositorDaemon;
    tables: [workspaces];
}

pub struct Lender {
    pub books: Arc<Books>,
    task: JoinHandle<Result<()>>,
}

impl Drop for Lender {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl super::Session {
    pub async fn lender(&self) -> Result<Lender> {
        let served = Served::default();
        let books = Arc::clone(&served.0);
        let folder = self.root.path().join("run");
        let listener = FrameListener::bind(&folder, CompositorDaemon::SOCKET).await?;
        let limits = FrameLimits::default();
        let task = tokio::spawn(listener.serve(Arc::new(served), limits, std::future::pending()));
        Ok(Lender { books, task })
    }
}

impl workspaces::Handler for Served {
    type Caller = Asker;

    async fn context(&self, _: Option<String>, _: Asker) -> Answer<Here, NotDone> {
        Ok(Here {
            context: Context {
                session: "fixture".into(),
                monitor: "DP-1".into(),
                workspace_id: HERE,
            },
            request_id: "next".into(),
        })
    }

    async fn create(&self, request: Create, _: Asker) -> Answer<Reservation, NotDone> {
        let mut reserved = self.0.reserved.lock().unwrap();
        let next = NEW + i64::try_from(reserved.len()).unwrap();
        let made = Reservation {
            lease: Lease {
                session: request.context.session.clone(),
                request_id: request.request_id.clone(),
                workspace_id: request.workspace_id.unwrap_or(next),
                generation: "1".into(),
            },
            request,
            writer: "1".into(),
            released: false,
            placed: false,
            placement: None,
            status: ReservationStatus::Reserved,
        };
        reserved.push(made.clone());
        Ok(made)
    }

    async fn place(&self, request: Placement, _: Asker) -> Answer<(), NotDone> {
        self.0.placed.lock().unwrap().push(request);
        Ok(())
    }

    async fn release(&self, _: Lease, _: Asker) -> Answer<(), NotDone> {
        self.0.released.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn operation(&self, which: Lookup, _: Asker) -> Answer<Recorded, NotDone> {
        let reserved = self.0.reserved.lock().unwrap();
        let found = reserved
            .iter()
            .find(|it| it.request.request_id == which.request_id);
        let found = found.ok_or(Refused::Said(NotDone::NoRequest))?;
        Ok(Recorded::Reservation(Box::new(found.clone())))
    }

    async fn focus(&self, _: FocusRequest, _: Asker) -> Answer<(), NotDone> {
        Err(NOTHING_TO_DO)
    }

    async fn run(&self, _: Command, _: Asker) -> Answer<Done, NotDone> {
        Err(NOTHING_TO_DO)
    }

    async fn close(&self, _: Close, _: Asker) -> Answer<CloseRecord, NotDone> {
        Err(NOTHING_TO_DO)
    }

    async fn workspaces_changed(
        &self,
        (): (),
        _: Asker,
    ) -> Answer<States<WorkspacesChanged>, Never> {
        Err(Refused::NotDone(
            shelllist_daemon_core::socket::NotDone::NotServed,
        ))
    }
}
