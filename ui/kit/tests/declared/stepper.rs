use super::*;

pub fn stepper() -> StepperData {
    StepperData {
        id: 4,
        name: "Sleeps in".into(),
        asleep: None,
        value: "15".into(),
        unit: " min".into(),
        invalid: false,
        editing: false,
        fresh: false,
    }
}
