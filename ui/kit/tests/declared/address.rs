use super::*;

pub fn address() -> AddressData {
    AddressData {
        id: 5,
        name: "Its net".into(),
        asleep: None,
        parts: ["192", "0", "2", "700", "24"].map(Into::into),
        network: 24,
        editing: Some(2),
        invalid: Some(3),
    }
}
