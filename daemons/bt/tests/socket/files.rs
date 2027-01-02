//! Files that are sent, and files that somebody wants to send here.
use std::time::Duration;

use bt_api::{
    bluetooth::{
        AnswerFile, CancelFile, FileProgress, Files, GetFileService, GetRequests, OperateDevice,
        SendFile,
    },
    params::{self, DeviceOperation, DeviceOperationParams, FileAnswer, RequestParams},
    refusals::{Fault, NoRequest, NotSent, Trouble},
    requests::{Direction, File, FileState, MOST_COMING_OF_ONE, MOST_SENT_OF_ONE, Stage},
};
use shelllist_daemon_core::{
    field_name,
    socket::{Ended, NotDone, Refused, Rule},
};
use tokio::task::JoinHandle;

use super::{
    BELL, KEYBOARD, LANTERN, NOBODY, Story, answer, ask, bluez, obexd, peer::Watching, until,
};

const NOT_KNOWN: Refused<NoRequest> = Refused::Said(NoRequest::NotKnown);

fn which(file: &File) -> RequestParams {
    RequestParams {
        request_id: file.request_id.clone(),
    }
}

impl Story {
    /// obexd comes, and the daemon is known to it.
    async fn obexd_comes(&mut self) {
        self.obexd.request_name("org.bluez.obex").await.unwrap();
        until("the agent for files", async || {
            let service = ask::<GetFileService>(&mut self.caller, &()).await;
            service.available && service.asks
        })
        .await;
    }

    fn star(&self, device_key: &str) -> params::SendFile {
        let path = self.home.join("Star \"chart\" é.txt");
        std::fs::write(&path, "twinkle").unwrap();
        params::SendFile {
            device_key: device_key.into(),
            path: path.to_str().unwrap().into(),
        }
    }

    /// Returns when it is on its way.
    async fn sends(&mut self, file: &params::SendFile) -> (File, Watching<FileProgress>) {
        let mut asked = self.caller.ask::<SendFile>(file).await.unwrap();
        let sent = asked.answer().await.unwrap().unwrap();
        (sent, asked.then())
    }

    /// obexd asks whether a file may come.
    fn offers(&self, number: u32) -> JoinHandle<zbus::Result<()>> {
        let (obexd, agent) = (self.obexd.clone(), self.desk.agent());
        let transfer: zbus::OwnedObjectPath = obexd::transfer(number).try_into().unwrap();
        tokio::spawn(async move { agent.call(&obexd, "AuthorizePush", &(transfer,)).await })
    }
}

#[tokio::test]
async fn a_file_is_followed_to_its_end() {
    let mut story = Story::begins().await;
    let lantern = story.device(LANTERN).await;
    let service = ask::<GetFileService>(&mut story.caller, &()).await;
    assert!(!service.available && !service.asks);
    let star = story.star(&lantern);
    let away = answer::<SendFile>(&mut story.caller, &star).await;
    assert_eq!(away, Err(Refused::Said(NotSent::ObexAway)));
    story.obexd_comes().await;

    let (sent, mut told) = story.sends(&star).await;
    let queued = File {
        request_id: sent.request_id.clone(),
        direction: Direction::Outgoing,
        device_key: lantern.clone(),
        device_name: None,
        file_name: "Star \"chart\" é.txt".into(),
        media_type: None,
        state: FileState::Queued,
        transferred: 0,
        size: 1000,
    };
    assert_eq!(sent, queued);
    assert_eq!(told.state().await.unwrap(), queued);
    for (status, transferred, state) in [
        ("active", 500, FileState::Active),
        ("suspended", 600, FileState::Suspended),
        ("complete", 1000, FileState::Completed),
    ] {
        obexd::advance(&story.obexd, 1, status, transferred).await;
        let expected = File {
            state,
            transferred,
            ..queued.clone()
        };
        told.until(|it| *it == expected).await.unwrap();
    }
    assert_eq!(told.end().await.unwrap(), Ended::Finished);
    let over = answer::<CancelFile>(&mut story.caller, &which(&sent)).await;
    assert_eq!(over, Err(NOT_KNOWN));

    // It has one end, and the reason is with it.
    let (_, mut told) = story.sends(&star).await;
    obexd::advance(&story.obexd, 2, "error", 3).await;
    let last = told
        .until(|it| it.state != FileState::Queued)
        .await
        .unwrap();
    let failed = FileState::Failed(Fault::Failed { ticket: 1 });
    let (found, like) = (&last.state, &failed);
    assert_eq!(std::mem::discriminant(found), std::mem::discriminant(like));
    assert_eq!(told.next().await.unwrap().unwrap_err(), Ended::Finished);

    // Only whoever sends it can stop it.
    let (sent, mut told) = story.sends(&star).await;
    let mut other = story.other().await;
    let foreign = answer::<CancelFile>(&mut other, &which(&sent)).await;
    assert_eq!(foreign, Err(NOT_KNOWN));
    let mut foreign = other.watch::<FileProgress>(&sent.request_id).await.unwrap();
    assert_eq!(foreign.end().await.unwrap(), Ended::Refused(NOT_KNOWN));
    ask::<CancelFile>(&mut story.caller, &which(&sent)).await;
    let last = told.until(|it| it.state.is_over()).await.unwrap();
    assert_eq!(last.state, FileState::Cancelled);
    assert_eq!(told.end().await.unwrap(), Ended::Finished);

    // When its connection ends, it ends too, and everybody sees that.
    let (sent, told) = story.sends(&star).await;
    let mut everybody = other.watch::<Files>(&()).await.unwrap();
    drop(told);
    story.caller = story.other().await;
    let ended = |it: &Vec<File>| {
        let mut files = it.iter();
        let file = files.find(|it| it.request_id == sent.request_id);
        file.is_some_and(|it| it.state == FileState::Cancelled)
    };
    everybody.until(ended).await.unwrap();
    let cancelled = story.desk.asked.lock().unwrap();
    assert_eq!(cancelled.iter().filter(|it| **it == "Cancel").count(), 2);
}

#[tokio::test]
async fn a_file_that_cannot_be_sent() {
    let mut story = Story::begins().await;
    story.obexd_comes().await;
    let (lantern, bell) = (story.device(LANTERN).await, story.device(BELL).await);
    let star = story.star(&lantern);
    let to = |device: &str, path: &str| params::SendFile {
        device_key: device.into(),
        path: path.into(),
    };
    let empty = |field| Refused::Invalid {
        field,
        rule: Rule::Empty,
    };
    let folder = story.home.to_str().unwrap().to_owned();
    for (file, refused) in [
        (to("", &star.path), empty(field_name!("device_key"))),
        (to(&lantern, ""), empty(field_name!("path"))),
        (
            to(NOBODY, &star.path),
            Refused::Said(NotSent::Said(Trouble::NotThere)),
        ),
        (
            to(&lantern, &format!("{folder}/nothing")),
            Refused::Said(NotSent::NoFile),
        ),
        (to(&lantern, &folder), Refused::Said(NotSent::NotAFile)),
        // obexd says no.
        (
            to(&bell, &star.path),
            Refused::Said(NotSent::Said(Trouble::Rejected)),
        ),
    ] {
        let answer = answer::<SendFile>(&mut story.caller, &file).await;
        assert_eq!(answer.unwrap_err(), refused, "{file:?}");
    }

    // Only to a device that is paired and not blocked.
    let keyboard = story.finds(KEYBOARD).await;
    let blocked = DeviceOperationParams {
        key: lantern.clone(),
        operation: DeviceOperation::SetBlocked(true),
    };
    let mut asked = story.caller.ask::<OperateDevice>(&blocked).await.unwrap();
    asked.answer().await.unwrap().unwrap();
    let ended = asked.then().until(|it| it.stage.is_over()).await;
    assert_eq!(ended.unwrap().stage, Stage::Completed);
    for (device, why) in [
        (&keyboard, Trouble::NotPaired),
        (&lantern, Trouble::Blocked),
    ] {
        let answer = answer::<SendFile>(&mut story.caller, &to(device, &star.path)).await;
        assert_eq!(answer.unwrap_err(), Refused::Said(NotSent::Said(why)));
    }
}

/// Of one connection, and of one device that offers them. Those that are turned away leave
/// nothing behind.
#[tokio::test]
async fn there_are_only_so_many_files_at_once() {
    let mut story = Story::begins().await;
    story.obexd_comes().await;
    let lantern = story.device(LANTERN).await;
    let star = story.star(&lantern);
    let mut sent = 0;
    let refused = loop {
        match answer::<SendFile>(&mut story.caller, &star).await {
            Ok(_) => sent += 1,
            Err(refused) => break refused,
        }
        assert!(sent <= 64, "there is no end of them");
    };
    assert_eq!((sent, refused), (64, Refused::NotDone(NotDone::Busy)));
    let asked = |method| {
        let asked = story.desk.asked.lock().unwrap();
        asked.iter().filter(|it| **it == method).count()
    };
    assert_eq!(asked("CreateSession"), 64);

    let mut other = story.other().await;
    let mut offered: Vec<_> = (0..8).map(|_| story.offers(101)).collect();
    let mut told = other.watch::<Files>(&()).await.unwrap();
    told.until(|it| it.len() == 64 + 8).await.unwrap();
    let one_more = tokio::time::timeout(super::peer::PATIENCE, story.offers(102)).await;
    assert!(one_more.expect("it is asked too").unwrap().is_err());
    // That one is among those that ended.
    let mut files = ask::<GetRequests>(&mut other, &()).await.files;
    files.retain(|it| !it.state.is_over());
    assert_eq!(files.len(), 64 + 8);
    // One that has ended makes room.
    let busy = FileState::Failed(Fault::Said(Trouble::Busy));
    let over = move |it: &File| it.state.is_over() && it.state != busy;
    let file = files.iter().find(|it| it.direction == Direction::Incoming);
    ask::<CancelFile>(&mut other, &which(file.unwrap())).await;
    told.until(|it| it.iter().any(over)).await.unwrap();
    offered.push(story.offers(103));
    let asks = |it: &File| matches!(it.state, FileState::Asked { .. });
    told.until(|it| it.iter().filter(|it| asks(it)).count() == 8)
        .await
        .unwrap();
    let two = files.iter().find(|it| it.direction == Direction::Outgoing);
    ask::<CancelFile>(&mut story.caller, &which(two.unwrap())).await;
    told.until(|it| it.iter().filter(|it| over(it)).count() == 2)
        .await
        .unwrap();
    // obexd still has to forget the session of that one.
    until("there is room again", async || {
        answer::<SendFile>(&mut story.caller, &star).await.is_ok()
    })
    .await;
}

impl Story {
    /// Something is done with the device until this is answered.
    async fn holds(&mut self, device_key: &str) {
        self.radio.held.hold("Connect");
        let connect = DeviceOperationParams {
            key: device_key.into(),
            operation: DeviceOperation::CONNECT,
        };
        let mut asked = self.caller.ask::<OperateDevice>(&connect).await.unwrap();
        asked.answer().await.unwrap().unwrap();
        until("BlueZ connects", async || {
            self.radio.held.waiting("Connect") == 1
        })
        .await;
    }

    fn asked_obexd(&self) -> Vec<&'static str> {
        self.desk.asked.lock().unwrap().clone()
    }
}

/// A file takes its turn, as all that is done with a device. Its caller is told that it waits,
/// and can stop it then. obexd does not hear of it before.
#[tokio::test]
async fn a_file_waits_for_what_is_done_with_its_device() {
    let mut story = Story::begins().await;
    story.obexd_comes().await;
    let lantern = story.device(LANTERN).await;
    let star = story.star(&lantern);
    let nothing = params::SendFile {
        path: format!("{}-not", star.path),
        ..star.clone()
    };
    story.holds(&lantern).await;
    let (waits, mut told) = story.sends(&star).await;
    assert_eq!((waits.state, waits.size), (FileState::Waiting, 7));
    assert_eq!(waits.file_name, "Star \"chart\" é.txt");
    let (stopped, mut stops) = story.sends(&star).await;
    let listed = ask::<GetRequests>(&mut story.caller, &()).await.files;
    assert_eq!(listed, [waits.clone(), stopped.clone()]);
    // What is known without the device is said at once.
    let none = answer::<SendFile>(&mut story.caller, &nothing).await;
    assert_eq!(none, Err(Refused::Said(NotSent::NoFile)));
    ask::<CancelFile>(&mut story.caller, &which(&stopped)).await;
    let last = stops.until(|it| it.state.is_over()).await.unwrap();
    assert_eq!(last.state, FileState::Cancelled);
    assert!(story.asked_obexd().is_empty());

    story.radio.held.answer("Connect");
    let queued = told.until(|it| it.state == FileState::Queued).await;
    let queued = queued.unwrap();
    assert_eq!((&queued.request_id, queued.size), (&waits.request_id, 1000));
    obexd::advance(&story.obexd, 1, "complete", 1000).await;
    told.until(|it| it.state == FileState::Completed)
        .await
        .unwrap();
    assert_eq!(story.asked_obexd()[..2], ["CreateSession", "SendFile"]);

    // When its turn comes, the device does not take it any more.
    story.holds(&lantern).await;
    let (_, mut told) = story.sends(&star).await;
    let path = bluez::device(bluez::STUDY, LANTERN);
    let server = story.bluez.object_server();
    server.remove::<bluez::Device, _>(path).await.unwrap();
    story.radio.held.answer("Connect");
    let last = told.until(|it| it.state.is_over()).await.unwrap();
    let not_there = FileState::Failed(Fault::Said(Trouble::NotThere));
    assert_eq!(last.state, not_there);
}

/// Nobody would hear of it, and nobody could stop it.
#[tokio::test]
async fn a_file_whose_caller_has_gone_is_not_begun() {
    let mut story = Story::begins().await;
    story.obexd_comes().await;
    let lantern = story.device(LANTERN).await;
    let star = story.star(&lantern);
    story.holds(&lantern).await;
    let mut other = story.other().await;
    let sent = other.ask::<SendFile>(&star).await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    drop(sent);
    drop(other);
    tokio::time::sleep(Duration::from_millis(300)).await;
    story.radio.held.answer("Connect");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(story.asked_obexd(), [""; 0]);
}

/// However a file ends, another one can be sent in its place.
#[tokio::test]
async fn every_end_of_a_file_gives_its_place_back() {
    let mut story = Story::begins().await;
    story.obexd_comes().await;
    let (lantern, bell) = (story.device(LANTERN).await, story.device(BELL).await);
    let star = story.star(&lantern);
    let mut number = 0;
    // It comes to its end, it fails, and it is stopped.
    for status in ["complete", "error", "stopped"] {
        let (sent, mut told) = story.sends(&star).await;
        number += 1;
        if status == "stopped" {
            ask::<CancelFile>(&mut story.caller, &which(&sent)).await;
        } else {
            obexd::advance(&story.obexd, number, status, 1).await;
        }
        told.until(|it| it.state.is_over()).await.unwrap();
    }
    // obexd says no, before there is a file.
    let no = params::SendFile {
        device_key: bell,
        ..star.clone()
    };
    answer::<SendFile>(&mut story.caller, &no)
        .await
        .unwrap_err();
    // It was stopped, and obexd goes away instead of doing that.
    story.radio.held.hold("Cancel");
    let (sent, mut told) = story.sends(&star).await;
    ask::<CancelFile>(&mut story.caller, &which(&sent)).await;
    story.is_held("Cancel").await;
    story.radio.held.answer("Cancel");
    told.until(|it| it.state.is_over()).await.unwrap();
    // It is stopped while it waits for its turn.
    story.holds(&lantern).await;
    let (sent, mut told) = story.sends(&star).await;
    ask::<CancelFile>(&mut story.caller, &which(&sent)).await;
    told.until(|it| it.state.is_over()).await.unwrap();
    story.radio.held.answer("Connect");

    let room = |story: &Story| {
        let forgotten = story.asked_obexd();
        let of = |method| forgotten.iter().filter(|it| **it == method).count();
        of("SendFile") == of("RemoveSession")
    };
    until("obexd has forgotten them", async || room(&story)).await;
    for sent in 0..MOST_SENT_OF_ONE {
        let another = answer::<SendFile>(&mut story.caller, &star).await;
        another.unwrap_or_else(|refused| panic!("{sent}: {refused:?}"));
    }
}

/// A device offers more than is asked about at once. Somebody is told of it, once for each
/// device, and the files that are asked about stay.
#[tokio::test]
async fn a_file_too_many_is_shown() {
    let mut story = Story::begins().await;
    story.obexd_comes().await;
    let lantern = story.device(LANTERN).await;
    let _offered: Vec<_> = (0..MOST_COMING_OF_ONE).map(|_| story.offers(101)).collect();
    let mut told = story.caller.watch::<Files>(&()).await.unwrap();
    told.until(|it| it.len() == MOST_COMING_OF_ONE)
        .await
        .unwrap();
    for _ in 0..3 {
        story.offers(102).await.unwrap().unwrap_err();
    }
    let files = ask::<GetRequests>(&mut story.caller, &()).await.files;
    assert_eq!(files.len(), MOST_COMING_OF_ONE + 1);
    let turned_away = files.last().unwrap();
    let busy = FileState::Failed(Fault::Said(Trouble::Busy));
    assert_eq!(turned_away.state, busy);
    assert_eq!(turned_away.device_key, lantern);
    assert_eq!(turned_away.device_name.as_deref(), Some("Paper Lantern"));
    assert_eq!(turned_away.direction, Direction::Incoming);
}

#[tokio::test]
async fn files_that_come_in_are_for_everybody() {
    let mut story = Story::begins().await;
    story.obexd_comes().await;
    let lantern = story.device(LANTERN).await;
    let mut other = story.other().await;
    let mut told = story.caller.watch::<Files>(&()).await.unwrap();
    assert!(told.state().await.unwrap().is_empty());
    let mut everybody = other.watch::<Files>(&()).await.unwrap();
    let newest = async |told: &mut Watching<Files>, state: FileState| {
        let like = |it: &Vec<File>| {
            let last = it.last().map(|it| std::mem::discriminant(&it.state));
            last == Some(std::mem::discriminant(&state))
        };
        told.until(like).await.unwrap().pop().unwrap()
    };
    let asks = FileState::Asked { timeout_ms: 60_000 };

    // It is accepted, and comes.
    let offered = story.offers(101);
    let file = newest(&mut told, asks).await;
    assert_eq!(newest(&mut everybody, asks).await, file);
    let expected = File {
        request_id: file.request_id.clone(),
        direction: Direction::Incoming,
        device_key: lantern,
        device_name: Some("Paper Lantern".into()),
        file_name: "Moon \"map\" é.png".into(),
        media_type: Some("image/png".into()),
        state: asks,
        transferred: 0,
        size: 2048,
    };
    assert_eq!(file, expected);
    let yes = |file: &File, accept| FileAnswer {
        request_id: file.request_id.clone(),
        accept,
    };
    ask::<AnswerFile>(&mut other, &yes(&file, true)).await;
    offered.await.unwrap().unwrap();
    let twice = answer::<AnswerFile>(&mut story.caller, &yes(&file, true)).await;
    assert_eq!(twice, Err(NOT_KNOWN));
    obexd::advance(&story.obexd, 101, "active", 1024).await;
    assert_eq!(newest(&mut told, FileState::Active).await.transferred, 1024);
    obexd::advance(&story.obexd, 101, "complete", 2048).await;
    let file = newest(&mut told, FileState::Completed).await;
    assert_eq!(file.transferred, 2048);

    // It is accepted, and fails.
    let offered = story.offers(102);
    let file = newest(&mut told, asks).await;
    ask::<AnswerFile>(&mut story.caller, &yes(&file, true)).await;
    offered.await.unwrap().unwrap();
    obexd::advance(&story.obexd, 102, "error", 7).await;
    let failed = FileState::Failed(Fault::Failed { ticket: 0 });
    newest(&mut told, failed).await;

    // It is not wanted.
    let offered = story.offers(103);
    let file = newest(&mut told, asks).await;
    ask::<AnswerFile>(&mut story.caller, &yes(&file, false)).await;
    assert!(offered.await.unwrap().is_err());
    newest(&mut told, FileState::Cancelled).await;

    // The other side takes it back.
    let offered = story.offers(104);
    newest(&mut told, asks).await;
    let agent = story.desk.agent();
    agent.call(&story.obexd, "Cancel", &()).await.unwrap();
    assert!(offered.await.unwrap().is_err());
    newest(&mut told, FileState::Cancelled).await;

    // Anybody can stop one that comes, before the answer and after it.
    let offered = story.offers(104);
    let file = newest(&mut told, asks).await;
    ask::<CancelFile>(&mut other, &which(&file)).await;
    assert!(offered.await.unwrap().is_err());
    newest(&mut told, FileState::Cancelled).await;
    let offered = story.offers(104);
    let file = newest(&mut told, asks).await;
    ask::<AnswerFile>(&mut story.caller, &yes(&file, true)).await;
    offered.await.unwrap().unwrap();
    ask::<CancelFile>(&mut other, &which(&file)).await;
    newest(&mut told, FileState::Cancelled).await;
    let over = answer::<CancelFile>(&mut other, &which(&file)).await;
    assert_eq!(over, Err(NOT_KNOWN));
}
