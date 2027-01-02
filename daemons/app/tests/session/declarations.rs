//! Every method and every stream of the declaration, against the real daemon.
use anyhow::Result;
use app_api::{
    applications::{
        AnswerHistory, CancelOperation, Catalog, CatalogChanged, Changed, ChoosePersistence,
        EnergyOverview, Execute, History, Method, Operation, OperationStatus, Persistence,
        PersistenceChanged, Query, Refresh, ResourcesChanged, Revision, Stream, UpdateSettings,
        WindowsChanged,
    },
    params::{ApplicationAction, ExecuteParams, OperationParams, ResourceHistoryParams},
    refusals::{NoOperation, NotAnswered},
};
use shelllist_daemon_core::{
    api::Call,
    persistence::{NotChosen, State},
    socket::{Ended, Refused},
};

use super::support::{Session, no};

#[tokio::test]
async fn every_declared_method_and_stream_reaches_its_typed_handler() -> Result<()> {
    let mut session = Session::start(true).await?;
    let mut peer = session.peer().await?;
    let mut served = Vec::new();
    macro_rules! ask {
        ($method:ident, $params:expr) => {{
            served.push($method::NAME);
            peer.call::<$method>(&$params).await?
        }};
    }
    let catalog = ask!(Catalog, Catalog::example()).map_err(no)?;
    assert!(catalog.entries.iter().any(|it| it.id == "ok.desktop"));
    let page = ask!(Query, Query::example()).map_err(no)?;
    assert_eq!(page.generation, Query::example().generation);
    let revision = ask!(Revision, ()).map_err(no)?;
    assert_ne!(revision, 0);
    let history = ResourceHistoryParams::of("ok.desktop");
    let history = ask!(History, history).map_err(no)?;
    assert_eq!(history.target_id, "ok.desktop");
    let energy = ask!(EnergyOverview, EnergyOverview::example()).map_err(no)?;
    assert!(energy.until_ms > 0);
    let page = ask!(Refresh, Refresh::example()).map_err(no)?;
    assert!(page.hyprland_available && !page.applications.is_empty());
    // Only the temporary fake launcher, never the desktop or placement effects.
    let launch = ExecuteParams::of("ok.desktop", ApplicationAction::Launch);
    let accepted = ask!(Execute, launch).map_err(no)?;
    let which = OperationParams {
        operation_id: accepted.id.clone(),
    };
    let status = ask!(OperationStatus, which).map_err(no)?;
    assert_eq!(status.id, accepted.id);
    let unknown = ask!(CancelOperation, CancelOperation::example());
    assert_eq!(unknown, Err(Refused::Said(NoOperation::NotKnown)));
    let persistence = ask!(Persistence, ()).map_err(no)?;
    assert_eq!(persistence.databases.state, State::Ready);
    // Nothing is wrong with the database, so there is nothing to choose. The other answers
    // are in `persistence.rs`.
    let choice = ask!(ChoosePersistence, ChoosePersistence::example());
    assert_eq!(choice, Err(Refused::Said(NotChosen::NotBroken)));
    let answer = ask!(AnswerHistory, AnswerHistory::example());
    assert_eq!(answer, Err(Refused::Said(NotAnswered::Readable)));
    let mut change = UpdateSettings::example();
    change.target_id = "ok.desktop".into();
    let settings = ask!(UpdateSettings, change).map_err(no)?;
    assert_eq!(
        (&*settings.target_id, &*settings.category),
        ("ok.desktop", "code")
    );
    let declared: Vec<_> = Method::ALL.iter().map(|it| it.name()).collect();
    assert_eq!(served, declared);

    peer.watch::<Changed>(&()).await?.state().await?;
    peer.watch::<WindowsChanged>(&()).await?.state().await?;
    peer.watch::<CatalogChanged>(&()).await?.state().await?;
    peer.watch::<ResourcesChanged>(&()).await?.state().await?;
    let mut states = peer.watch::<PersistenceChanged>(&()).await?;
    assert_eq!(states.state().await?.databases.state, State::Ready);
    let states = peer.watch::<Operation>(&accepted.id).await?;
    assert_eq!({ states }.state().await?.id, accepted.id);
    let mut unknown = peer.watch::<Operation>(&"operation-unknown".into()).await?;
    let refused = Ended::Refused(Refused::Said(NoOperation::NotKnown));
    assert_eq!(unknown.end().await?, refused);
    assert_eq!(Stream::ALL.len(), 6);
    session.shutdown().await
}
