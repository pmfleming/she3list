use std::time::Duration;

use bar_api::status::search::{Keep, Name, Rank, Release};
use shelllist_daemon_core::socket::{NotDone, Refused};
use tokio::time::timeout;

use super::{
    super::{
        super::peer::PATIENCE,
        tests::{Bench, no},
    },
    *,
};

fn item(key: &str, title: &str, score: f64) -> Item {
    Item {
        key: key.into(),
        title: title.into(),
        score,
        ..Item::default()
    }
}

fn catalog(owner: &str, revision: u64, items: Vec<Item>) -> Catalog {
    Catalog {
        owner: owner.into(),
        revision,
        items,
    }
}

fn query(owner: &str, revision: u64, text: &str) -> Query {
    Query {
        owner: owner.into(),
        revision,
        text: text.into(),
    }
}

/// Until the store is as `fits` says.
async fn until(catalogs: &Catalogs, fits: impl Fn(&Store) -> bool) -> Result<()> {
    let reached = async {
        while !fits(&lock(&catalogs.store)) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    Ok(timeout(PATIENCE, reached).await?)
}

#[tokio::test]
async fn a_list_belongs_to_its_connection_and_is_replaced_by_a_newer_one() -> Result<()> {
    let bench = Bench::start(None).await?;
    let mut a = bench.peer().await?;
    let mut b = bench.peer().await?;
    let items = || vec![item("a", "Café", 0.25), item("b", "Beta", 0.5)];
    let first = catalog("same", 1, items());
    a.call::<Keep>(&first).await?.map_err(no)?;
    let found = async |peer: &mut super::super::tests::Peer, query| {
        let found = peer.call::<Rank>(&query).await?;
        anyhow::Ok(found.map(|found| found.keys))
    };
    let all = Ok(vec!["b".to_owned(), "a".to_owned()]);
    assert_eq!(found(&mut a, query("same", 1, "")).await?, all);
    let cafe = Ok(vec!["a".to_owned()]);
    assert_eq!(found(&mut a, query("same", 1, "cafe")).await?, cafe);

    let none = Err(Refused::Said(NotRanked::NoCatalog));
    assert_eq!(found(&mut b, query("same", 1, "")).await?, none);
    let same = Name {
        owner: "same".into(),
    };
    b.call::<Release>(&same).await?.map_err(no)?;
    assert_eq!(found(&mut a, query("same", 1, "")).await?, all);

    a.call::<Keep>(&first).await?.map_err(no)?;
    let other = a.call::<Keep>(&catalog("same", 1, Vec::new())).await?;
    assert_eq!(other, Err(Refused::Said(NotKept::NotNewer)));
    a.call::<Keep>(&catalog("same", 2, Vec::new()))
        .await?
        .map_err(no)?;
    let stale = Err(Refused::Said(NotRanked::OtherRevision));
    assert_eq!(found(&mut a, query("same", 1, "")).await?, stale);
    assert_eq!(found(&mut a, query("same", 2, "")).await?, Ok(Vec::new()));

    a.call::<Release>(&same).await?.map_err(no)?;
    assert_eq!(found(&mut a, query("same", 2, "")).await?, none);
    a.call::<Keep>(&catalog("live", 1, items()))
        .await?
        .map_err(no)?;
    drop(a);
    until(&bench.catalogs, |store| store.callers.is_empty()).await?;
    bench.stop().await
}

#[tokio::test]
async fn what_is_no_list_is_refused_and_so_is_one_too_many() -> Result<()> {
    let bench = Bench::start(None).await?;
    let mut peer = bench.peer().await?;
    let invalid = |field, rule| Err(Refused::Invalid { field, rule });
    let length = |least, most| Rule::Length { least, most };
    let many = vec![Item::default(); MOST_ITEMS as usize + 1];
    for (list, field, rule) in [
        (
            catalog("", 1, Vec::new()),
            field_name!("owner"),
            length(1, 128),
        ),
        (
            catalog(&"x".repeat(129), 1, Vec::new()),
            field_name!("owner"),
            length(1, 128),
        ),
        (
            catalog("a", 0, Vec::new()),
            field_name!("revision"),
            Rule::Range {
                least: 1,
                most: i64::MAX,
            },
        ),
        (
            catalog("a", 1, many),
            field_name!("items"),
            length(0, MOST_ITEMS),
        ),
        (
            catalog("a", 1, vec![item("a", "A", f64::NAN)]),
            field_name!("items"),
            Rule::Form,
        ),
    ] {
        assert_eq!(peer.call::<Keep>(&list).await?, invalid(field, rule));
    }
    let long = query("a", 1, &"x".repeat(MOST_QUERY as usize + 1));
    let answer = peer.call::<Rank>(&long).await?;
    let (field, rule) = (field_name!("text"), length(0, MOST_QUERY));
    assert_eq!(answer, Err(Refused::Invalid { field, rule }));

    // Two lists of more than half of what a caller may have.
    let large = || {
        let text = "x".repeat(MOST_BYTES / 2);
        vec![item("large", &text, 1.0)]
    };
    let full = Err(Refused::Said(NotKept::Full));
    peer.call::<Keep>(&catalog("one", 1, large()))
        .await?
        .map_err(no)?;
    let second = peer.call::<Keep>(&catalog("two", 1, large())).await?;
    assert_eq!(second, full);
    // It takes the place of the first, so there is room.
    peer.call::<Keep>(&catalog("one", 2, large()))
        .await?
        .map_err(no)?;
    let one = Name {
        owner: "one".into(),
    };
    peer.call::<Release>(&one).await?.map_err(no)?;
    for number in 0..MOST_CATALOGS {
        let list = catalog(&number.to_string(), 1, Vec::new());
        peer.call::<Keep>(&list).await?.map_err(no)?;
    }
    let more = peer.call::<Keep>(&catalog("more", 1, Vec::new())).await?;
    assert_eq!(more, full);
    bench.stop().await
}

/// The store is free while a list is worked on, and a list that was given up meanwhile does not
/// come back.
#[tokio::test]
async fn a_list_that_was_given_up_before_it_was_ready_is_not_kept() -> Result<()> {
    let bench = Bench::start(None).await?;
    let barrier = Arc::new(std::sync::Barrier::new(2));
    *lock(&bench.catalogs.barrier) = Some(Arc::clone(&barrier));
    let mut peer = bench.peer().await?;
    let list = catalog("pending", 1, vec![item("one", "One", 1.0)]);
    let mut asked = peer.ask::<Keep>(&list).await?;
    until(&bench.catalogs, |store| !store.coming.is_empty()).await?;
    let again = peer.call::<Keep>(&list).await?;
    assert_eq!(again, Err(Refused::NotDone(NotDone::Busy)));
    let pending = Name {
        owner: "pending".into(),
    };
    peer.call::<Release>(&pending).await?.map_err(no)?;
    barrier.wait();
    let superseded = Err(Refused::Said(NotKept::Superseded));
    assert_eq!(asked.answer().await?, superseded);

    // And when the caller itself has gone.
    let mut other = bench.peer().await?;
    other.ask::<Keep>(&list).await?;
    until(&bench.catalogs, |store| !store.coming.is_empty()).await?;
    drop(other);
    until(&bench.catalogs, |store| store.coming.is_empty()).await?;
    barrier.wait();
    *lock(&bench.catalogs.barrier) = None;
    until(&bench.catalogs, |store| {
        store.callers.len() == 1 && store.callers.values().all(HashMap::is_empty)
    })
    .await?;
    bench.stop().await
}
