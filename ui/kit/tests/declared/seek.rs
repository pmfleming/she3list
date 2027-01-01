use super::*;

pub fn seek(mark: SeekMark) -> SeekData {
    SeekData {
        id: 3,
        name: "Place".into(),
        asleep: None,
        value: "1:20".into(),
        length: Some("4:00".into()),
        share: Some(0.3),
        mark,
        moving: true,
        ticks: Vec::new(),
    }
}
