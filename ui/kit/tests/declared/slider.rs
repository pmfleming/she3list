use super::*;

pub fn slider() -> SliderData {
    SliderData {
        id: 1,
        name: "Loudness".into(),
        asleep: None,
        share: 0.5,
        shares: vec![0.2, 0.5],
        value: "50%".into(),
        editing: true,
    }
}

pub fn pair() -> PairData {
    PairData {
        id: 2,
        name: "Charge".into(),
        asleep: None,
        lower: 0.2,
        upper: 0.8,
        values: ["20%".into(), "80%".into()],
        least: 0.3,
        forbidden: 0.,
        editing: Some(End::Lower),
        ticks: Vec::new(),
    }
}
