//! The questions of BlueZ while a device pairs, and who answers them.
use std::sync::Arc;

use bt_api::{
    bluetooth::{AnswerPairing, GetRequests, PairingPrompts},
    params::PairingAnswer,
    refusals::NoRequest,
    requests::{Asks, EndedPrompt, Prompt, PromptEnd, PromptKind, Prompts},
};
use shelllist_daemon_core::{
    field_name,
    socket::{Refused, Rule, Secret},
};
use tokio::task::JoinHandle;

use super::{Caller, KEYBOARD, Story, answer, ask, bluez, path, peer::Watching};

type Asked = JoinHandle<zbus::Result<String>>;

const NOT_KNOWN: Refused<NoRequest> = Refused::Said(NoRequest::NotKnown);
const SERVICE: &str = "0000110b-0000-1000-8000-00805f9b34fb";

fn reply(prompt: &Prompt, accept: bool, value: Option<&str>) -> PairingAnswer {
    PairingAnswer {
        request_id: prompt.request_id.clone(),
        accept,
        value: value.map(|value| Secret::new(value.into())),
    }
}

/// The prompt that is open now, alone.
async fn opened(told: &mut Watching<PairingPrompts>, kind: PromptKind) -> Arc<Prompt> {
    let only = |it: &Prompts| matches!(&it.open[..], [it] if it.asks.kind() == kind);
    let mut prompts = told.until(only).await.unwrap();
    prompts.open.remove(0)
}

/// Nothing is open any more, and this is how the last one ended.
async fn ended(told: &mut Watching<PairingPrompts>, prompt: &Prompt) -> PromptEnd {
    let over = |it: &Prompts| {
        let last = it.ended.last();
        it.open.is_empty() && last.is_some_and(|it| it.request_id == prompt.request_id)
    };
    let prompts = told.until(over).await.unwrap();
    let EndedPrompt {
        device_key,
        kind,
        reason,
        ..
    } = prompts.ended.last().unwrap();
    assert_eq!(
        (device_key, *kind),
        (&prompt.device_key, prompt.asks.kind())
    );
    *reason
}

async fn takes(caller: &mut Caller, answer: &PairingAnswer) {
    ask::<AnswerPairing>(caller, answer).await;
}

#[tokio::test]
async fn a_pin_and_a_passkey_wait_for_one_that_is_right() {
    let mut story = Story::begins().await;
    let mut told = story.caller.watch::<PairingPrompts>(&()).await.unwrap();
    assert!(told.state().await.unwrap().open.is_empty());
    let mut other = story.other().await;
    let device = || (path(bluez::STUDY, KEYBOARD),);

    let wrong = |rule| {
        let field = field_name!("value");
        Refused::Invalid { field, rule }
    };
    // BlueZ counts bytes.
    let (most, too_long) = ("é".repeat(8), format!("{}1", "é".repeat(8)));
    let length = |most| Rule::Length { least: 1, most };
    for (method, kind, refused, value, bluez_hears) in [
        (
            "RequestPinCode",
            PromptKind::PinCode,
            vec![
                (None, Rule::Missing),
                (Some(""), length(16)),
                (Some(&*too_long), length(16)),
                // BlueZ would get only what is before it.
                (Some("12\x0034"), Rule::Form),
                (Some("12\n4"), Rule::Form),
            ],
            &*most,
            &*most,
        ),
        (
            "RequestPasskey",
            PromptKind::Passkey,
            vec![
                (None, Rule::Missing),
                (Some("12x"), Rule::Form),
                (Some("1234567"), length(6)),
            ],
            "000123",
            "123",
        ),
    ] {
        let asked: Asked = story.bluez_asks(method, device());
        let prompt = opened(&mut told, kind).await;
        assert_eq!(prompt.timeout_ms, Some(60_000));
        for (value, rule) in refused {
            let wrong_one = reply(&prompt, true, value);
            let answer = answer::<AnswerPairing>(&mut story.caller, &wrong_one).await;
            assert_eq!(answer, Err(wrong(rule)));
            // It is still open, also for who does not watch.
            let open = ask::<GetRequests>(&mut other, &()).await.pairing.open;
            assert_eq!(open.len(), 1);
            assert_eq!(open[0].request_id, prompt.request_id);
        }
        // Anybody may answer, and the first answer counts.
        takes(&mut other, &reply(&prompt, true, Some(value))).await;
        assert_eq!(asked.await.unwrap().unwrap(), bluez_hears);
        assert_eq!(ended(&mut told, &prompt).await, PromptEnd::Accepted);
        let again = reply(&prompt, true, Some(value));
        let late = answer::<AnswerPairing>(&mut story.caller, &again).await;
        assert_eq!(late, Err(NOT_KNOWN));
    }
}

#[tokio::test]
async fn what_is_confirmed_is_accepted_rejected_or_taken_back() {
    let mut story = Story::begins().await;
    let mut told = story.caller.watch::<PairingPrompts>(&()).await.unwrap();
    let device = || path(bluez::STUDY, KEYBOARD);

    for accept in [true, false] {
        let asked = story.bluez_asks("RequestConfirmation", (device(), 4711_u32));
        let prompt = opened(&mut told, PromptKind::Confirmation).await;
        let Asks::Confirmation { number } = &prompt.asks else {
            unreachable!()
        };
        assert_eq!(number.reveal_secret(), "004711");
        takes(&mut story.caller, &reply(&prompt, accept, None)).await;
        assert_eq!(asked.await.unwrap().is_ok(), accept);
        let end = if accept {
            PromptEnd::Accepted
        } else {
            PromptEnd::Rejected
        };
        assert_eq!(ended(&mut told, &prompt).await, end);
    }

    let asked = story.bluez_asks("AuthorizeService", (device(), SERVICE));
    let prompt = opened(&mut told, PromptKind::ServiceAuthorization).await;
    assert!(matches!(&prompt.asks, Asks::ServiceAuthorization { service } if service == SERVICE));
    takes(&mut story.caller, &reply(&prompt, true, None)).await;
    asked.await.unwrap().unwrap();
    assert_eq!(ended(&mut told, &prompt).await, PromptEnd::Accepted);

    let asked = story.bluez_asks("RequestAuthorization", (device(),));
    let prompt = opened(&mut told, PromptKind::Authorization).await;
    story.bluez_asks("Cancel", ()).await.unwrap().unwrap();
    assert!(asked.await.unwrap().is_err());
    assert_eq!(ended(&mut told, &prompt).await, PromptEnd::CancelledByBluez);

    // Without BlueZ there is nobody who waits for the answer.
    let asked = story.bluez_asks("RequestAuthorization", (device(),));
    let prompt = opened(&mut told, PromptKind::Authorization).await;
    story.bluez.release_name("org.bluez").await.unwrap();
    assert!(asked.await.unwrap().is_err());
    assert_eq!(ended(&mut told, &prompt).await, PromptEnd::BluezAway);
}

#[tokio::test]
async fn what_is_only_shown_needs_no_answer() {
    let mut story = Story::begins().await;
    let mut told = story.caller.watch::<PairingPrompts>(&()).await.unwrap();
    let device = || path(bluez::STUDY, KEYBOARD);

    let shown = story.bluez_asks("DisplayPinCode", (device(), "0420"));
    shown.await.unwrap().unwrap();
    let prompt = opened(&mut told, PromptKind::DisplayPin).await;
    assert_eq!(prompt.timeout_ms, None);
    assert!(matches!(&prompt.asks, Asks::DisplayPin { pin } if pin.reveal_secret() == "0420"));
    let answer = answer::<AnswerPairing>(&mut story.caller, &reply(&prompt, true, None)).await;
    assert_eq!(answer, Err(NOT_KNOWN));
    story.bluez_asks("Cancel", ()).await.unwrap().unwrap();
    assert_eq!(ended(&mut told, &prompt).await, PromptEnd::NotNeeded);

    // Each number takes the place of the one before.
    for entered in [0, 3] {
        let shown = story.bluez_asks("DisplayPasskey", (device(), 42_u32, entered));
        shown.await.unwrap().unwrap();
        let now = |it: &Prompts| match &it.open[..] {
            [prompt] => matches!(&prompt.asks, Asks::DisplayPasskey { passkey, entered: now }
                if *now == entered && passkey.reveal_secret() == "000042"),
            _ => false,
        };
        told.until(now).await.unwrap();
    }
    // A display ends with the next question, so only the question is open.
    let asked = story.bluez_asks("RequestAuthorization", (device(),));
    let prompt = opened(&mut told, PromptKind::Authorization).await;
    takes(&mut story.caller, &reply(&prompt, true, None)).await;
    asked.await.unwrap().unwrap();
}
