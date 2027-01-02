use super::{Completed, Enrichment, Ticket};
use crate::media::{
    Found, source,
    youtube::{Fetcher, Metadata},
};
use bar_api::status::media::{LookedUp, MediaPlayer, PlaybackStatus};
use std::sync::Arc;

fn player(id: &str, video: &str) -> Found {
    let player = MediaPlayer {
        id: id.into(),
        playback_status: PlaybackStatus::Playing,
        can_control: true,
        can_play: true,
        can_pause: true,
        can_seek: true,
        source: super::super::source::resolve(
            Some(&format!("https://youtube.com/watch?v={video}")),
            None,
        )
        .source,
        ..MediaPlayer::default()
    };
    let owner = ":1.42".into();
    Found { owner, player }
}
fn enabled() -> Enrichment {
    Enrichment {
        fetcher: Some(Fetcher::new().unwrap()),
        ..Enrichment::default()
    }
}
fn result(state: &Enrichment, Found { player, .. }: &Found) -> Completed {
    Completed {
        video: source::youtube_video_id(&player.source.as_ref().unwrap().url).unwrap(),
        tickets: vec![Ticket {
            player: player.id.clone(),
            generation: state.sessions[&player.id].generation,
        }],
        metadata: Some(Arc::new(Metadata {
            title: "Provider title".into(),
            artist: "Channel".into(),
            artwork: Some(tempfile::NamedTempFile::new().unwrap()),
        })),
    }
}

// These current-thread tests never yield to spawned fetches. JoinSet aborts them
// on drop: no test contacts YouTube or the user's D-Bus/media session.
#[tokio::test]
async fn disabled_is_offline_and_success_fills_only_missing_fields_with_provenance() {
    let raw = player("browser", "RQzh-xnLRlM");
    let mut players = vec![raw.clone()];
    let mut disabled = Enrichment::default();
    disabled.prepare(&mut players);
    assert!(disabled.tasks.is_empty());
    assert_eq!(players[0], raw);
    let mut state = enabled();
    players[0].player.title = "Browser title".into();
    let original = players[0].clone();
    state.prepare(&mut players);
    assert_eq!(state.tasks.len(), 1);
    assert_eq!(
        players[0], original,
        "immediate publication never waits for HTTP"
    );
    let completed = result(&state, &players[0]);
    let path = completed
        .metadata
        .as_ref()
        .unwrap()
        .artwork
        .as_ref()
        .unwrap()
        .path()
        .to_owned();
    players[0].player.position_us = 1_000_000;
    players[0].player.can_pause = false;
    state.prepare(&mut players); // Timing/capability signals must not invalidate the ticket.
    state.complete(completed, &mut players);
    let (shown, raw) = (&players[0].player, &raw.player);
    assert_eq!(shown.title, "Browser title");
    assert_eq!(shown.artist, "Channel");
    assert!(shown.art_url.starts_with("file:"));
    assert_eq!(shown.looked_up, [LookedUp::Artist, LookedUp::Artwork]);
    assert_eq!(shown.source, raw.source);
    assert_eq!(shown.id, raw.id);
    assert_eq!(shown.playback_status, raw.playback_status);
    assert!(shown.can_seek);
    state.cache.clear();
    assert!(path.exists(), "current artwork outlives cache eviction");
    drop(state);
    assert!(
        !path.exists(),
        "temporary artwork is not persisted as watch history"
    );

    let mut state = enabled();
    let mut supplied = original;
    supplied.player.artist = "Browser channel".into();
    supplied.player.art_url = "https://browser.example/cover.jpg".into();
    let before = supplied.clone();
    state.prepare(std::slice::from_mut(&mut supplied));
    assert!(state.tasks.is_empty(), "complete metadata needs no request");
    assert_eq!(supplied, before);
}

#[tokio::test]
async fn late_results_cannot_follow_owner_content_generation_or_removal() {
    for change in [
        "url", "owner", "title", "album", "length", "clear", "removed", "aba",
    ] {
        let original = player("browser", "RQzh-xnLRlM");
        let mut players = vec![original.clone()];
        let mut state = enabled();
        state.prepare(&mut players);
        let completed = result(&state, &players[0]);
        match change {
            "url" | "aba" => players[0] = player("browser", "abcdefghijk"),
            "owner" => players[0].owner = ":1.99".into(),
            "title" => players[0].player.title = "New browser metadata".into(),
            "album" => players[0].player.album = "New album".into(),
            "length" => players[0].player.length_us = 1_000_000,
            "clear" => players[0].player.source = None,
            "removed" => players.clear(),
            _ => unreachable!(),
        }
        state.prepare(&mut players);
        if change == "aba" {
            players = vec![original];
            state.prepare(&mut players);
        }
        state.complete(completed, &mut players);
        assert!(
            players
                .iter()
                .all(|it| it.player.art_url.is_empty() && it.player.artist.is_empty()),
            "{change}"
        );
    }
}
