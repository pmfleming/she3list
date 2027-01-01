use super::*;

pub fn tiles(reporter: &Reporter) -> Tiles {
    let tile = |id, name: &'static str| TileData {
        id,
        name: name.into(),
        strip: Strip {
            cover: Cover::Sign(Sign::Play),
            buttons: Vec::new(),
        },
        asleep: None,
    };
    Tiles {
        id: 8,
        name: "Buttons".into(),
        asleep: None,
        tiles: vec![tile(1, "Tracks"), tile(2, "Seconds")],
        chosen: Some(2),
        editing: false,
        reporter: reporter.clone(),
    }
}
