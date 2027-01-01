//! Message Stream wire format and the provisioning/authentication primitives
//! it relies on; pure functions, independent of any Bluetooth connection.
use aes::{
    Aes128,
    cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit},
};
use anyhow::{Context, Result, bail, ensure};
use bluer::{
    Address,
    l2cap::{PSM_LE_DYN_START, PSM_LE_MAX},
};
use p256::PublicKey;
use sha2::{Digest, Sha256};

use super::{HEARABLE_CONTROLS_GROUP, MAX_FRAME_PAYLOAD, SET_ANC_STATE_CODE};
use bt_api::model::{Battery, FastPairMultipoint, FastPairNoiseControl};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BatteryReport {
    pub left: Option<u8>,
    pub right: Option<u8>,
    pub case: Option<u8>,
    charging: [bool; 3],
}

impl BatteryReport {
    pub(super) fn from_payload(payload: &[u8]) -> Result<Self> {
        let [left, right, case] = decode_fixed(payload, "battery update")?;
        Ok(Self {
            left: decode_component(left)?,
            right: decode_component(right)?,
            case: decode_component(case)?,
            charging: [left, right, case].map(|value| value & 0x80 != 0),
        })
    }

    pub(super) fn model_batteries(self) -> Vec<Battery> {
        [
            ("fast-pair-left", "Left", "left", self.left),
            ("fast-pair-right", "Right", "right", self.right),
            ("fast-pair-case", "Case", "case", self.case),
        ]
        .into_iter()
        .enumerate()
        .filter_map(|(index, (id, label, component, reading))| {
            reading.map(|percentage| Battery {
                id: id.to_string(),
                label: label.to_string(),
                component: component.to_string(),
                percentage,
                charging: Some(self.charging[index]),
                source: "google-fast-pair-message-stream".to_string(),
                confidence: "high".to_string(),
            })
        })
        .collect()
    }
}

pub(super) fn decode_audio_switch_capability(payload: &[u8]) -> Result<FastPairMultipoint> {
    let [major, minor, flags, _] = decode_fixed(payload, "Audio Switch capability")?;
    let version = u16::from_be_bytes([major, minor]);
    Ok(FastPairMultipoint {
        version,
        supported: version != 0,
        audio_switch_enabled: flags & 0x80 != 0,
        configurable: flags & 0x40 != 0,
        enabled: flags & 0x20 != 0,
    })
}

const ANC_MODES: [(u8, &str); 4] = [
    (0x80, "transparent"),
    (0x40, "adaptive"),
    (0x20, "off"),
    (0x08, "noise-cancelling"),
];

fn anc_modes(flags: u8) -> Vec<String> {
    ANC_MODES
        .into_iter()
        .filter(|(flag, _)| flags & flag != 0)
        .map(|(_, name)| name.to_string())
        .collect()
}

fn anc_mode_flag(mode: &str) -> Result<u8> {
    ANC_MODES.into_iter().find(|(_, name)| *name == mode)
        .map(|(flag, _)| flag)
        .with_context(|| format!(
            "unsupported Fast Pair noise-control mode {mode}; expected transparent, adaptive, off, or noise-cancelling"
        ))
}

pub(super) fn decode_anc_state(payload: &[u8]) -> Result<FastPairNoiseControl> {
    let [version, available, settable, active] = decode_fixed(payload, "ANC state")?;
    let active = anc_modes(active);
    if active.len() != 1 {
        bail!("Fast Pair ANC state must contain exactly one known active mode");
    }
    Ok(FastPairNoiseControl {
        version,
        available_modes: anc_modes(available),
        settable_modes: anc_modes(settable),
        active_mode: active.into_iter().next(),
    })
}

fn noise_control_payload(state: &FastPairNoiseControl, mode: &str) -> Result<[u8; 4]> {
    ensure!(
        matches!(state.version, 1 | 2),
        "unsupported Fast Pair ANC protocol version"
    );
    let mode_flag = anc_mode_flag(mode)?;
    if !state
        .settable_modes
        .iter()
        .any(|candidate| candidate == mode)
    {
        bail!("Fast Pair noise-control mode {mode} is not currently settable");
    }
    let flags = |modes: &[String]| {
        modes.iter().try_fold(0_u8, |flags, mode| {
            Ok::<_, anyhow::Error>(flags | anc_mode_flag(mode)?)
        })
    };
    Ok([
        state.version,
        flags(&state.available_modes)?,
        flags(&state.settable_modes)?,
        mode_flag,
    ])
}

pub(super) fn noise_control_frame(state: &FastPairNoiseControl, mode: &str) -> Result<Vec<u8>> {
    // Hearable Controls removed HMAC/nonce in April 2024. The optional trailing
    // 16 bytes are reserved, not authentication. Audio Switch still uses MACs.
    Frame::encoded(
        HEARABLE_CONTROLS_GROUP,
        SET_ANC_STATE_CODE,
        &noise_control_payload(state, mode)?,
    )
}

pub(super) fn decode_address(payload: &[u8]) -> Result<Address> {
    decode_fixed(payload, "BLE address").map(Address)
}

fn decode_component(value: u8) -> Result<Option<u8>> {
    let percentage = value & 0x7f;
    if percentage == 0x7f {
        return Ok(None);
    }
    if percentage > 100 {
        bail!("invalid Fast Pair battery percentage {percentage}");
    }
    Ok(Some(percentage))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PsmAvailability {
    Unknown,
    Ready(u16),
    Unavailable,
}

pub(super) fn decode_message_stream_psm(value: &[u8]) -> Result<PsmAvailability> {
    let [state, low, high] = decode_fixed(value, "Message Stream PSM value")?;
    match state {
        0x00 => Ok(PsmAvailability::Unknown),
        0x01 => {
            let psm = u16::from_le_bytes([low, high]);
            if !(PSM_LE_DYN_START..=PSM_LE_MAX).contains(&psm) {
                bail!("Fast Pair Message Stream PSM is out of range: 0x{psm:04x}");
            }
            Ok(PsmAvailability::Ready(psm))
        }
        0x02 => Ok(PsmAvailability::Unavailable),
        state => bail!("invalid Fast Pair Message Stream PSM state: 0x{state:02x}"),
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Frame {
    pub group: u8,
    pub code: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    pub(super) fn encoded(group: u8, code: u8, payload: &[u8]) -> Result<Vec<u8>> {
        let length: u16 = payload
            .len()
            .try_into()
            .context("Fast Pair frame payload exceeds the protocol length")?;
        let mut frame = Vec::with_capacity(4 + payload.len());
        frame.extend_from_slice(&[group, code]);
        frame.extend_from_slice(&length.to_be_bytes());
        frame.extend_from_slice(payload);
        Ok(frame)
    }
}

pub(super) fn message_mac(
    account_key: &[u8; 16],
    session_nonce: &[u8; 8],
    message_nonce: &[u8; 8],
    message: &[u8],
) -> [u8; 8] {
    let mut inner_key = [0x36_u8; 64];
    let mut outer_key = [0x5c_u8; 64];
    for index in 0..account_key.len() {
        inner_key[index] ^= account_key[index];
        outer_key[index] ^= account_key[index];
    }
    let mut inner = Sha256::new();
    inner.update(inner_key);
    inner.update(session_nonce);
    inner.update(message_nonce);
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_key);
    outer.update(inner);
    let digest = outer.finalize();
    let mut mac = [0; 8];
    mac.copy_from_slice(&digest[..8]);
    mac
}

pub(super) fn derive_aes_key(shared_secret: &[u8]) -> [u8; 16] {
    let digest = Sha256::digest(shared_secret);
    let mut key = [0; 16];
    key.copy_from_slice(&digest[..16]);
    key
}

pub(super) fn crypt_block(key: &[u8; 16], block: &mut [u8; 16], encrypt: bool) {
    let cipher = Aes128::new(key.into());
    let block = block.into();
    if encrypt {
        cipher.encrypt_block(block);
    } else {
        cipher.decrypt_block(block);
    }
}

pub(super) fn parse_anti_spoofing_public_key(encoded: &str) -> Result<PublicKey> {
    let bytes = hex::decode(encoded).context("decode Fast Pair anti-spoofing public key")?;
    let encoded = match bytes.len() {
        64 => {
            let mut point = Vec::with_capacity(65);
            point.push(0x04);
            point.extend_from_slice(&bytes);
            point
        }
        65 if bytes[0] == 0x04 => bytes,
        length => bail!(
            "Fast Pair anti-spoofing public key has {length} bytes; expected 64-byte X/Y coordinates"
        ),
    };
    PublicKey::from_sec1_bytes(&encoded).context("parse Fast Pair anti-spoofing public key")
}

#[derive(Default)]
pub(super) struct FrameDecoder {
    buffered: Vec<u8>,
}

impl FrameDecoder {
    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<Vec<Frame>> {
        self.buffered.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let mut consumed = 0;
        while self.buffered.len() - consumed >= 4 {
            let bytes = &self.buffered[consumed..];
            let payload_len = usize::from(u16::from_be_bytes([bytes[2], bytes[3]]));
            if payload_len > MAX_FRAME_PAYLOAD {
                self.buffered.clear();
                bail!("Fast Pair frame payload is too large: {payload_len}");
            }
            let frame_len = 4 + payload_len;
            if bytes.len() < frame_len {
                break;
            }
            frames.push(Frame {
                group: bytes[0],
                code: bytes[1],
                payload: bytes[4..frame_len].to_vec(),
            });
            consumed += frame_len;
        }
        self.buffered.drain(..consumed);
        Ok(frames)
    }
}

pub(super) fn decode_fixed<const N: usize>(payload: &[u8], label: &str) -> Result<[u8; N]> {
    payload.try_into().map_err(|_| {
        anyhow::anyhow!(
            "Fast Pair {label} has {} bytes instead of {N}",
            payload.len()
        )
    })
}

pub(super) fn nak_reason(reason: u8) -> &'static str {
    match reason {
        0x00 => "not supported",
        0x01 => "device busy",
        0x02 => "not allowed in the current state",
        0x03 => "message authentication failed",
        0x04 => "redundant device action",
        _ => "unknown provider rejection",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BatteryReport, crypt_block, decode_anc_state, derive_aes_key, noise_control_payload,
    };
    use crate::fast_pair::{audio_switch, commands};

    #[test]
    fn message_payloads_preserve_valid_readings_and_reject_untrusted_data() {
        let reports = BatteryReport::from_payload(&[0xe4, 0x32, 0x4e])
            .unwrap()
            .model_batteries();
        assert_eq!(
            reports
                .iter()
                .map(|b| (b.component.as_str(), b.percentage, b.charging))
                .collect::<Vec<_>>(),
            [
                ("left", 100, Some(true)),
                ("right", 50, Some(false)),
                ("case", 78, Some(false))
            ]
        );
        assert_eq!(
            BatteryReport::from_payload(&[100, 50, 0xff])
                .unwrap()
                .model_batteries()
                .len(),
            2
        );
        for invalid in [&[1, 2][..], &[1, 2, 3, 4][..], &[0x7e, 50, 0xff][..]] {
            assert!(BatteryReport::from_payload(invalid).is_err());
        }

        let state = decode_anc_state(&[2, 0xe8, 0xa8, 0x20]).unwrap();
        assert_eq!(state.active_mode.as_deref(), Some("off"));
        assert_eq!(
            state.available_modes,
            ["transparent", "adaptive", "off", "noise-cancelling"]
        );
        assert_eq!(
            noise_control_payload(&state, "transparent").unwrap(),
            [2, 0xe8, 0xa8, 0x80]
        );
        for unavailable in ["adaptive", "wind"] {
            assert!(noise_control_payload(&state, unavailable).is_err());
        }
        for invalid in [
            &[2, 0xa8, 0xa8][..],
            &[2, 0xa8, 0xa8, 0xa0][..],
            &[2, 0xa8, 0xa8, 0][..],
        ] {
            assert!(decode_anc_state(invalid).is_err());
        }
        for version in [0, 3, 255] {
            let unsupported = decode_anc_state(&[version, 0x20, 0x20, 0x20]).unwrap();
            assert!(noise_control_payload(&unsupported, "off").is_err());
        }

        for (name, expected) in [
            ("\n\u{202e}Buds".into(), Some("Buds".into())),
            (
                format!("Buds{}", "x".repeat(200)),
                Some(format!("Buds{}", "x".repeat(124))),
            ),
            ("é".repeat(200), Some("é".repeat(128))),
            ("\0\n\u{2066}".into(), None),
        ] {
            let payload = [vec![1, 2], name.into_bytes()].concat();
            let event = audio_switch::notification(&payload).unwrap();
            assert_eq!(
                (event.reason.as_str(), event.target.as_str()),
                ("media", "another-device")
            );
            assert_eq!(event.target_name, expected);
        }
        for invalid in [&[1][..], &[1, 2, 0xff][..]] {
            assert!(audio_switch::notification(invalid).is_err());
        }
    }

    #[test]
    fn anc_uses_four_byte_control_data_without_credentials() {
        for version in [1, 2] {
            let state = decode_anc_state(&[version, 0xe8, 0xe8, 0x08]).unwrap();
            assert_eq!(
                super::noise_control_frame(&state, "transparent").unwrap(),
                [8, 0x12, 0, 4, version, 0xe8, 0xe8, 0x80]
            );
            assert_eq!(
                super::noise_control_frame(&state, "adaptive").unwrap(),
                [8, 0x12, 0, 4, version, 0xe8, 0xe8, 0x40]
            );
            let mut unavailable = state;
            unavailable.settable_modes.clear();
            assert!(super::noise_control_frame(&unavailable, "off").is_err());
        }
    }

    #[test]
    fn provisioning_and_authenticated_commands_match_independent_crypto_vectors() {
        let frame =
            commands::authenticated_frame(8, 0x12, &[1], &[4; 16], &[0x11; 8], &[0x22; 8]).unwrap();
        assert_eq!(&frame[..5], &[8, 0x12, 0, 17, 1]);
        assert_eq!(&frame[5..13], &[0x22; 8]);
        // Independent Python hmac/SHA-256 reference: session || nonce || message.
        assert_eq!(hex::encode(&frame[13..]), "13cfdae51949437e");
        let shared =
            hex::decode("9dade4f86ac3488bbac2ac34b5fe68a0ee5a6706f543d9061ad57889498ae6ba")
                .unwrap();
        assert_eq!(
            hex::encode(derive_aes_key(&shared)),
            "b07f1f17c236cbd33523c515f350ae57"
        );
        let key = hex::decode("a0baf0bb951ff7b6cf5e3f4561c3321d").unwrap();
        let mut key_bytes = [0_u8; 16];
        key_bytes.copy_from_slice(&key);
        let input = hex::decode("f30f4e786c59a7bbf3873b5a49ba97ea").unwrap();
        let mut block = [0_u8; 16];
        block.copy_from_slice(&input);
        crypt_block(&key_bytes, &mut block, true);
        assert_eq!(hex::encode(block), "ac9a16f0953a3f223dd10cf536e09e9c");
        crypt_block(&key_bytes, &mut block, false);
        assert_eq!(block.as_slice(), input);
    }
}
