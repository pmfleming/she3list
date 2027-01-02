use std::{collections::HashMap, sync::Arc, time::Duration};

use anyhow::{Context, Result, anyhow, bail, ensure};
use async_trait::async_trait;
use bluer::{
    Adapter, Address, AddressType, Device, Session,
    gatt::remote::{Characteristic, Service},
    l2cap::{
        Security, SecurityLevel, Socket as L2capSocket, SocketAddr as L2capSocketAddr,
        Stream as L2capStream,
    },
    rfcomm::{Profile, ProfileHandle, ReqError, Role},
};
use futures::StreamExt;
use p256::{
    PublicKey,
    ecdh::EphemeralSecret,
    elliptic_curve::{Generate, sec1::ToSec1Point},
};
use rand::{Rng, rand_core::UnwrapErr, rngs::SysRng};
use tokio::time::Instant;
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{Mutex, Notify, RwLock, broadcast, mpsc},
};
use uuid::Uuid;

use bt_api::{
    model::{
        Battery, FastPairFeatures, FastPairMultipoint, FastPairNoiseControl,
        Keyring as KeyringSeen, NoiseMode,
    },
    refusals::Trouble,
};
use shelllist_daemon_core::socket::Secret;
use shelllist_daemon_tokio::frames::say;

use crate::{
    Config,
    backend::OperationProgress,
    identity::DeviceIdentityRegistry,
    keyring::{AccountKey, KEY_TYPE, Kept, Keyring},
    log::peer,
};

mod audio_switch;
mod capabilities;
mod commands;
mod giving;
mod retry;
use giving::{Taker, give_key, too_late};
use retry::RetryPolicy;
mod message;
mod metadata;
use commands::PendingCommands;
use message::{
    BatteryReport, Frame, FrameDecoder, PsmAvailability, crypt_block, decode_address,
    decode_anc_state, decode_audio_switch_capability, decode_fixed, decode_message_stream_psm,
    derive_aes_key, message_mac, nak_reason, noise_control_frame, parse_anti_spoofing_public_key,
};

/// RFCOMM service UUID for the Google Fast Pair Message Stream.
pub const MESSAGE_STREAM_UUID: &str = "df21fe2c-2515-4fdb-8886-f12c4d67927c";
/// Bluetooth-base UUID advertising the Fast Pair service.
pub const FAST_PAIR_SERVICE_UUID: &str = "0000fe2c-0000-1000-8000-00805f9b34fb";
const MESSAGE_STREAM_PSM_UUID: &str = "fe2c1239-8366-4814-8eb0-01de32100bea";
const DEVICE_INFORMATION_GROUP: u8 = 0x03;
const MODEL_ID_CODE: u8 = 0x01;
const BLE_ADDRESS_CODE: u8 = 0x02;
const BATTERY_UPDATED_CODE: u8 = 0x03;
const SESSION_NONCE_CODE: u8 = 0x0a;
const AUDIO_SWITCH_GROUP: u8 = 0x07;
const GET_AUDIO_SWITCH_CAPABILITY_CODE: u8 = 0x10;
const AUDIO_SWITCH_CAPABILITY_CODE: u8 = 0x11;
const SET_MULTIPOINT_CODE: u8 = 0x12;
const AUDIO_SWITCH_NOTIFICATION_CODE: u8 = 0x32;
const HEARABLE_CONTROLS_GROUP: u8 = 0x08;
const GET_ANC_STATE_CODE: u8 = 0x11;
const SET_ANC_STATE_CODE: u8 = 0x12;
const ANC_STATE_CODE: u8 = 0x13;
const ACKNOWLEDGEMENT_GROUP: u8 = 0xff;
const ACK_CODE: u8 = 0x01;
const NAK_CODE: u8 = 0x02;
const KEY_BASED_PAIRING_UUID: &str = "fe2c1234-8366-4814-8eb0-01de32100bea";
const ACCOUNT_KEY_UUID: &str = "fe2c1236-8366-4814-8eb0-01de32100bea";
const MAX_FRAME_PAYLOAD: usize = 4096;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(12);
// ConnectProfile may return successfully without delivering NewConnection.
const STALE_CONNECT: Duration = Duration::from_secs(30);
const RECONCILE_INTERVAL: Duration = Duration::from_secs(10);
/// After a pairing a device takes an account key for this long.
const PAIRING_WINDOW: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Default)]
struct RuntimeReport {
    session_nonce: Option<[u8; 8]>,
    model_id: Option<[u8; 3]>,
    ble_address: Option<Address>,
    multipoint: Option<FastPairMultipoint>,
    noise_control: Option<FastPairNoiseControl>,
    last_switch: Option<bt_api::model::FastPairSwitchEvent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MessageStreamTransport {
    Rfcomm,
    L2cap,
}

fn select_transport(
    rfcomm_available: bool,
    supports_rfcomm: bool,
    supports_l2cap: bool,
) -> Option<MessageStreamTransport> {
    if rfcomm_available && supports_rfcomm {
        Some(MessageStreamTransport::Rfcomm)
    } else if supports_l2cap {
        Some(MessageStreamTransport::L2cap)
    } else {
        None
    }
}

enum LinkState {
    Connecting { attempt: u64, started: Instant },
    Connected(Instant),
}

#[derive(Default)]
struct ConnectionState {
    links: HashMap<Address, LinkState>,
    writers: HashMap<Address, mpsc::Sender<Vec<u8>>>,
    retry: RetryPolicy,
    next_attempt: u64,
}

impl ConnectionState {
    fn begin(&mut self, address: Address, transport: MessageStreamTransport) -> Option<u64> {
        if matches!(self.links.get(&address), Some(LinkState::Connecting { started, .. }) if started.elapsed() >= STALE_CONNECT)
        {
            self.links.remove(&address);
            self.retry.failed(address);
            tracing::warn!(peer = %peer(address), "Fast Pair connection expired without a stream; backing off");
        }
        if self.links.contains_key(&address)
            || !self.retry.ready(address)
            || (transport == MessageStreamTransport::L2cap && !self.retry.l2cap_allowed(address))
        {
            return None;
        }
        self.next_attempt = self.next_attempt.wrapping_add(1);
        let attempt = self.next_attempt;
        self.links.insert(
            address,
            LinkState::Connecting {
                attempt,
                started: Instant::now(),
            },
        );
        Some(attempt)
    }

    fn is_current_attempt(&self, address: Address, attempt: u64) -> bool {
        matches!(self.links.get(&address), Some(LinkState::Connecting { attempt: current, .. }) if *current == attempt)
    }

    fn note_connection_change(&mut self, address: Address, connected: bool) {
        self.retry.reset_session(address);
        if !connected && matches!(self.links.get(&address), Some(LinkState::Connecting { .. })) {
            self.links.remove(&address);
        }
        // A live reader still owns Connected and its teardown. Do not permit a
        // replacement reader whose state could be removed by the old cleanup.
    }

    fn connect_completed(&mut self, address: Address, attempt: u64) -> bool {
        self.is_current_attempt(address, attempt) && self.mark_connected(address)
    }

    fn ended(&mut self, address: Address) {
        let previous = self.links.remove(&address);
        self.writers.remove(&address);
        if matches!(previous, Some(LinkState::Connected(start)) if start.elapsed() >= Duration::from_secs(60))
        {
            self.retry.reset_session(address);
        }
        self.retry.failed(address);
    }

    fn mark_connected(&mut self, address: Address) -> bool {
        if matches!(self.links.get(&address), Some(LinkState::Connected(_))) {
            return false;
        }
        self.links
            .insert(address, LinkState::Connected(Instant::now()));
        self.retry.connected(address);
        true
    }

    fn connection_failed(&mut self, address: Address, attempt: u64, error: &anyhow::Error) {
        if self.is_current_attempt(address, attempt) {
            self.links.remove(&address);
            self.retry.connection_failed(address, error);
        }
    }
}

#[cfg(test)]
mod connection_tests;

#[derive(Clone, Copy)]
struct FastPairUuids {
    message_stream: Uuid,
    service: Uuid,
    message_stream_psm: Uuid,
    key_based_pairing: Uuid,
    account_key: Uuid,
}

impl FastPairUuids {
    fn parse() -> Result<Self> {
        Ok(Self {
            message_stream: Uuid::parse_str(MESSAGE_STREAM_UUID)?,
            service: Uuid::parse_str(FAST_PAIR_SERVICE_UUID)?,
            message_stream_psm: Uuid::parse_str(MESSAGE_STREAM_PSM_UUID)?,
            key_based_pairing: Uuid::parse_str(KEY_BASED_PAIRING_UUID)?,
            account_key: Uuid::parse_str(ACCOUNT_KEY_UUID)?,
        })
    }
}

/// Owns Fast Pair message streams, battery observations and authenticated controls.
/// Account keys and operator-provisioned metadata are required for privileged actions.
pub struct FastPairBatteryProvider {
    session: Session,
    identities: Arc<DeviceIdentityRegistry>,
    keyring: Arc<Keyring>,
    management: Arc<crate::management::ManagementStore>,
    catalog: metadata::Catalog,
    paired_at: RwLock<HashMap<String, Instant>>,
    reports: RwLock<HashMap<Address, BatteryReport>>,
    runtime: RwLock<HashMap<Address, RuntimeReport>>,
    connections: Mutex<ConnectionState>,
    retry_changed: Notify,
    pending_commands: PendingCommands,
    changes: broadcast::Sender<()>,
    uuids: FastPairUuids,
    rfcomm_available: bool,
    tasks: crate::task::TaskGroup,
}

async fn run_message_stream<S>(
    provider: &Arc<FastPairBatteryProvider>,
    address: Address,
    stream: S,
) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (reader, writer) = tokio::io::split(stream);
    let (frames_tx, frames_rx) = mpsc::channel(32);
    let (writes_tx, writes_rx) = mpsc::channel(16);
    provider.install_writer(address, writes_tx.clone()).await;
    for (group, code) in [
        (AUDIO_SWITCH_GROUP, GET_AUDIO_SWITCH_CAPABILITY_CODE),
        (HEARABLE_CONTROLS_GROUP, GET_ANC_STATE_CODE),
    ] {
        writes_tx
            .send(Frame::encoded(group, code, &[])?)
            .await
            .context("queue Fast Pair capability query")?;
    }
    let reads = async {
        tokio::try_join!(
            read_transport(reader, frames_tx),
            apply_frames(provider, address, frames_rx),
        )?;
        Ok::<_, anyhow::Error>(())
    };
    tokio::select! {
        result = reads => result?,
        result = write_transport(writer, writes_rx) => result?,
    }
    Ok(())
}

async fn write_transport<W>(mut writer: W, mut writes: mpsc::Receiver<Vec<u8>>) -> Result<()>
where
    W: AsyncWrite + Unpin,
{
    while let Some(frame) = writes.recv().await {
        writer
            .write_all(&frame)
            .await
            .context("write Fast Pair Message Stream frame")?;
        writer
            .flush()
            .await
            .context("flush Fast Pair Message Stream frame")?;
    }
    Ok(())
}

async fn read_transport<R>(mut stream: R, frames: mpsc::Sender<Frame>) -> Result<()>
where
    R: AsyncRead + Unpin,
{
    let mut bytes = [0_u8; 512];
    let mut decoder = FrameDecoder::default();
    loop {
        let count = stream
            .read(&mut bytes)
            .await
            .context("read Fast Pair Message Stream transport")?;
        if count == 0 {
            return Ok(());
        }
        tracing::trace!(bytes = count, "read Fast Pair transport chunk");
        for frame in decoder.push(&bytes[..count])? {
            tracing::trace!(
                group = frame.group,
                code = frame.code,
                bytes = frame.payload.len(),
                "decoded Fast Pair frame"
            );
            frames
                .send(frame)
                .await
                .context("forward decoded Fast Pair frame")?;
        }
    }
}

async fn apply_frames(
    provider: &Arc<FastPairBatteryProvider>,
    address: Address,
    mut frames: mpsc::Receiver<Frame>,
) -> Result<()> {
    while let Some(frame) = frames.recv().await {
        // An unsupported/malformed extension message must not tear down an
        // otherwise healthy battery stream and trigger reconnect churn.
        if let Err(error) = apply_frame(provider, address, frame).await {
            tracing::warn!(peer = %peer(address), %error, "ignored invalid Fast Pair message");
        }
    }
    Ok(())
}

async fn apply_frame(
    provider: &Arc<FastPairBatteryProvider>,
    address: Address,
    frame: Frame,
) -> Result<()> {
    match (frame.group, frame.code) {
        (DEVICE_INFORMATION_GROUP, _) => {
            apply_device_information(provider, address, frame.code, &frame.payload).await?;
        }
        (AUDIO_SWITCH_GROUP, _) => {
            apply_audio_switch(provider, address, frame.code, &frame.payload).await?;
        }
        (HEARABLE_CONTROLS_GROUP, ANC_STATE_CODE) => {
            let noise_control = decode_anc_state(&frame.payload)?;
            provider
                .update_runtime(address, noise_control, |state| &mut state.noise_control)
                .await;
        }
        (ACKNOWLEDGEMENT_GROUP, _) => {
            apply_acknowledgement(provider, address, frame.code, &frame.payload).await;
        }
        _ => {
            tracing::trace!(peer = %peer(address), group = frame.group, code = frame.code, "ignored Fast Pair frame");
        }
    }
    Ok(())
}

async fn apply_device_information(
    provider: &FastPairBatteryProvider,
    address: Address,
    code: u8,
    payload: &[u8],
) -> Result<()> {
    match code {
        BATTERY_UPDATED_CODE => {
            provider
                .update_report(address, BatteryReport::from_payload(payload)?)
                .await;
        }
        SESSION_NONCE_CODE => {
            let nonce = decode_fixed(payload, "session nonce")?;
            provider
                .update_runtime(address, nonce, |state| &mut state.session_nonce)
                .await;
        }
        MODEL_ID_CODE => {
            let model_id = decode_fixed(payload, "model ID")?;
            provider
                .update_runtime(address, model_id, |state| &mut state.model_id)
                .await;
        }
        BLE_ADDRESS_CODE => {
            let ble_address = decode_address(payload)?;
            provider
                .update_runtime(address, ble_address, |state| &mut state.ble_address)
                .await;
        }
        _ => {}
    }
    Ok(())
}

async fn apply_audio_switch(
    provider: &Arc<FastPairBatteryProvider>,
    address: Address,
    code: u8,
    payload: &[u8],
) -> Result<()> {
    match code {
        GET_AUDIO_SWITCH_CAPABILITY_CODE => {
            let worker = Arc::clone(provider);
            provider.tasks.spawn("fast-pair-seeker-capability", async move {
                if let Err(error) = worker.answer_audio_switch_query(address).await {
                    // Per SASS, no response within 1s also means unsupported.
                    tracing::debug!(peer = %peer(address), %error, "Audio Switch seeker capability unavailable");
                }
            });
        }
        AUDIO_SWITCH_NOTIFICATION_CODE => {
            let event = audio_switch::notification(payload)?;
            tracing::info!(peer = %peer(address), reason = %event.reason, target = %event.target, "Fast Pair audio switched");
            provider
                .update_runtime(address, event, |state| &mut state.last_switch)
                .await;
        }
        AUDIO_SWITCH_CAPABILITY_CODE => {
            let capability = decode_audio_switch_capability(payload)?;
            // SASS Notify Capability is bidirectional and requires an ACK.
            // Provider-to-Seeker notifications do not carry a MAC.
            let ack = [AUDIO_SWITCH_GROUP, AUDIO_SWITCH_CAPABILITY_CODE];
            let frame = Frame::encoded(ACKNOWLEDGEMENT_GROUP, ACK_CODE, &ack)?;
            provider.send_frame(address, frame).await?;
            provider
                .update_runtime(address, capability, |state| &mut state.multipoint)
                .await;
        }
        _ => tracing::trace!(peer = %peer(address), code, "ignored Fast Pair audio switch frame"),
    }
    Ok(())
}

async fn apply_acknowledgement(
    provider: &FastPairBatteryProvider,
    address: Address,
    code: u8,
    payload: &[u8],
) {
    let (group, message, result) = match (code, payload) {
        (ACK_CODE, [group, message, ..]) => (*group, *message, Ok(())),
        (NAK_CODE, [reason, group, message, ..]) => {
            (*group, *message, Err(nak_reason(*reason).to_string()))
        }
        _ => return,
    };
    provider
        .pending_commands
        .resolve((address, group, message), result);
}

async fn resolve_ble_device(adapter: &Adapter, address: Address) -> Result<Device> {
    discover_address(adapter, address).await?;
    let device = adapter
        .device(address)
        .context("open discovered Fast Pair BLE device")?;
    if !device
        .is_connected()
        .await
        .context("read Fast Pair BLE connection state")?
    {
        device
            .connect()
            .await
            .context("connect Fast Pair BLE device for provisioning")?;
    }
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if device
                .is_services_resolved()
                .await
                .context("read Fast Pair BLE service resolution state")?
            {
                return Ok::<_, anyhow::Error>(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .context("Fast Pair BLE service resolution timed out")??;
    Ok(device)
}

async fn discover_address(adapter: &Adapter, address: Address) -> Result<()> {
    if adapter
        .device_addresses()
        .await
        .context("list devices before Fast Pair BLE discovery")?
        .contains(&address)
    {
        return Ok(());
    }
    let events = adapter
        .discover_devices()
        .await
        .context("start discovery for Fast Pair BLE address")?;
    futures::pin_mut!(events);
    tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(event) = events.next().await {
            if matches!(event, bluer::AdapterEvent::DeviceAdded(found) if found == address) {
                return Ok(());
            }
        }
        bail!("Bluetooth discovery ended before the Fast Pair BLE address appeared")
    })
    .await
    .context("Fast Pair BLE address was not discovered")?
}

macro_rules! gatt_lookup {
    ($name:ident, $parent:ty, $child:ty, $items:ident) => {
        async fn $name(parent: &$parent, uuid: Uuid) -> Result<Option<$child>> {
            for item in parent
                .$items()
                .await
                .context(concat!("list Fast Pair GATT ", stringify!($items)))?
            {
                if item.uuid().await.context("read Fast Pair GATT UUID")? == uuid {
                    return Ok(Some(item));
                }
            }
            Ok(None)
        }
    };
}

gatt_lookup!(find_service, Device, Service, services);
gatt_lookup!(
    find_characteristic,
    Service,
    Characteristic,
    characteristics
);

fn provisioning_request(
    anti_spoofing_key: &str,
    remote_address: Address,
    local_address: Address,
) -> Result<(AccountKey, Vec<u8>)> {
    let provider_key = parse_anti_spoofing_public_key(anti_spoofing_key)?;
    let ephemeral = EphemeralSecret::generate_from_rng(&mut UnwrapErr(SysRng));
    let seeker_public = PublicKey::from(&ephemeral).to_sec1_point(false);
    let shared = ephemeral.diffie_hellman(&provider_key);
    let shared_key = Secret::new(derive_aes_key(shared.raw_secret_bytes()));
    let mut request = [0_u8; 16];
    request[0] = 0x00;
    request[1] = 0x10;
    request[2..8].copy_from_slice(&remote_address.0);
    request[8..14].copy_from_slice(&local_address.0);
    UnwrapErr(SysRng).fill_bytes(&mut request[14..]);
    crypt_block(shared_key.reveal_secret(), &mut request, true);
    let mut write = request.to_vec();
    write.extend_from_slice(&seeker_public.as_bytes()[1..]);
    Ok((shared_key, write))
}

async fn provisioning_characteristics(
    device: &Device,
    uuids: FastPairUuids,
) -> Result<(Characteristic, Characteristic)> {
    let service = find_service(device, uuids.service)
        .await?
        .context("Fast Pair GATT service is unavailable for account-key provisioning")?;
    let pairing = find_characteristic(&service, uuids.key_based_pairing)
        .await?
        .context("Fast Pair key-based pairing characteristic is unavailable")?;
    let account_key = find_characteristic(&service, uuids.account_key)
        .await?
        .context("Fast Pair account key characteristic is unavailable")?;
    Ok((pairing, account_key))
}

async fn complete_key_pairing(
    pairing: &Characteristic,
    request: &[u8],
    shared_key: &AccountKey,
    device_address: Address,
) -> Result<()> {
    let notifications = pairing
        .notify()
        .await
        .context("subscribe to Fast Pair key-based pairing response")?;
    futures::pin_mut!(notifications);
    pairing.write(request).await.map_err(|error| {
        anyhow!(
            "write Fast Pair retroactive key-based pairing request: BlueZ says {}",
            kind_of(&error)
        )
    })?;
    let response = tokio::time::timeout(Duration::from_secs(5), notifications.next())
        .await
        .context("Fast Pair key-based pairing response timed out")?
        .context("Fast Pair key-based pairing notification stream ended")?;
    let mut response = decode_fixed(&response, "key-based pairing response")?;
    crypt_block(shared_key.reveal_secret(), &mut response, false);
    ensure!(
        response[0] == 0x01,
        "Fast Pair provider returned an invalid key-based pairing response"
    );
    ensure!(
        response[1..7] == device_address.0,
        "Fast Pair provider response did not match the paired Bluetooth device"
    );
    Ok(())
}

/// Whether an account key can be given to a device with this, see
/// [`bt_api::params::DeviceOperation::ProvisionFastPair`].
pub(crate) fn is_public_key(text: &str) -> bool {
    message::parse_anti_spoofing_public_key(text).is_ok()
}

fn new_account_key() -> AccountKey {
    let mut key = [0_u8; 16];
    UnwrapErr(SysRng).fill_bytes(&mut key);
    key[0] = KEY_TYPE;
    Secret::new(key)
}

/// What BlueZ says to something secret, in words of our own.
fn kind_of(error: &bluer::Error) -> &'static str {
    match error.kind {
        bluer::ErrorKind::NotAuthorized | bluer::ErrorKind::NotPermitted => "it is not allowed",
        bluer::ErrorKind::NotSupported => "it cannot be done",
        bluer::ErrorKind::InProgress => "something else is under way",
        bluer::ErrorKind::NotReady | bluer::ErrorKind::NotAvailable => "it is not ready",
        _ => "no",
    }
}

async fn write_account_key(
    characteristic: &Characteristic,
    shared_key: &AccountKey,
) -> Result<AccountKey> {
    let account_key = new_account_key();
    let mut encrypted = *account_key.reveal_secret();
    crypt_block(shared_key.reveal_secret(), &mut encrypted, true);
    characteristic
        .write(&encrypted)
        .await
        // Only the kind: the text of the error may repeat what was written.
        .map_err(|error| {
            anyhow!(
                "write encrypted Fast Pair account key: BlueZ says {}",
                kind_of(&error)
            )
        })?;
    Ok(account_key)
}

struct PairedDevice<'a> {
    provider: &'a FastPairBatteryProvider,
    adapter: &'a Adapter,
    device: &'a Device,
    anti_spoofing_key: &'a str,
}

#[async_trait]
impl Taker for PairedDevice<'_> {
    type Ready = (Characteristic, AccountKey, [u8; 3]);

    async fn prepare(&self) -> Result<Self::Ready> {
        let Self {
            provider,
            adapter,
            device,
            anti_spoofing_key,
        } = self;
        let (model_id, ble_address) = provider
            .wait_for_provisioning_metadata(device.address())
            .await?;
        let ble_address = ble_address.unwrap_or_else(|| device.address());
        let ble_device = resolve_ble_device(adapter, ble_address).await?;
        let (pairing, account_key) =
            provisioning_characteristics(&ble_device, provider.uuids).await?;
        let local_address = adapter
            .address()
            .await
            .context("read local address for Fast Pair provisioning")?;
        let (shared_key, request) =
            provisioning_request(anti_spoofing_key, ble_address, local_address)?;
        complete_key_pairing(&pairing, &request, &shared_key, device.address()).await?;
        // The keyring will have the key under this name.
        let identities = &provider.identities;
        identities.promote_device(device.adapter_name(), device.address());
        identities.flush().await?;
        Ok((account_key, shared_key, model_id))
    }

    async fn take(
        &self,
        (characteristic, shared_key, model_id): Self::Ready,
    ) -> Result<AccountKey> {
        let key = write_account_key(&characteristic, &shared_key).await?;
        tracing::info!(
            peer = %peer(self.device.address()),
            model_id = %hex::encode(model_id),
            "the device took an account key"
        );
        Ok(key)
    }
}

impl FastPairBatteryProvider {
    pub async fn start(
        session: Session,
        identities: Arc<DeviceIdentityRegistry>,
        management: Arc<crate::management::ManagementStore>,
        keyring: Arc<Keyring>,
        changes: broadcast::Sender<()>,
        config: &Config,
    ) -> Result<Arc<Self>> {
        let uuids = FastPairUuids::parse().context("parse fixed Fast Pair UUIDs")?;
        let catalog = metadata::Catalog::configured(config).unwrap_or_else(|error| {
            tracing::warn!(%error, "trusted Fast Pair metadata unavailable; battery monitoring remains enabled");
            metadata::Catalog::default()
        });
        let profile = Profile {
            uuid: uuids.message_stream,
            name: Some("Shelllist Fast Pair battery provider".to_string()),
            role: Some(Role::Client),
            require_authentication: Some(true),
            require_authorization: Some(false),
            auto_connect: Some(false),
            ..Default::default()
        };
        let requests = match session.register_profile(profile).await {
            Ok(requests) => Some(requests),
            Err(error) => {
                tracing::warn!(%error, "Fast Pair RFCOMM transport is unavailable; BLE L2CAP remains enabled");
                None
            }
        };
        let provider = Arc::new(Self {
            session,
            identities,
            keyring,
            management,
            catalog,
            paired_at: RwLock::new(HashMap::new()),
            reports: RwLock::new(HashMap::new()),
            runtime: RwLock::new(HashMap::new()),
            connections: Mutex::new(ConnectionState::default()),
            retry_changed: Notify::new(),
            pending_commands: PendingCommands::default(),
            changes,
            uuids,
            rfcomm_available: requests.is_some(),
            tasks: crate::task::TaskGroup::default(),
        });
        if let Some(requests) = requests {
            Self::spawn_request_handler(Arc::clone(&provider), requests);
        }
        Self::spawn_reconciler(Arc::clone(&provider));
        Ok(provider)
    }

    pub(crate) fn abort(&self) {
        self.tasks.abort();
        self.pending_commands.clear();
    }

    pub async fn shutdown(&self) {
        self.tasks.shutdown().await;
        *self.connections.lock().await = ConnectionState::default();
        self.pending_commands.clear();
        self.runtime.write().await.clear();
        self.reports.write().await.clear();
    }

    pub async fn batteries(&self, address: Address) -> Vec<Battery> {
        self.reports
            .read()
            .await
            .get(&address)
            .copied()
            .map(BatteryReport::model_batteries)
            .unwrap_or_default()
    }

    /// `service_data` is the device's BlueZ `ServiceData`, read by the caller
    /// with the rest of the snapshot rather than per device.
    pub async fn features(
        &self,
        adapter: &str,
        address: Address,
        service_data: Option<&HashMap<Uuid, Vec<u8>>>,
        connected: bool,
    ) -> Option<FastPairFeatures> {
        let reported = self.runtime.read().await.get(&address).cloned();
        let has_report = reported.is_some();
        let mut runtime = reported.unwrap_or_default();
        let advertisement = service_data.and_then(|data| {
            data.get(&self.uuids.service)
                .and_then(|data| metadata::advertisement(data))
        });
        if runtime.model_id.is_none() {
            runtime.model_id = advertisement.as_ref().map(|data| data.model_id);
        }
        let advertised_capabilities = advertisement
            .filter(|data| Some(data.model_id) == runtime.model_id)
            .and_then(|data| data.capabilities);
        let device_key = self.identities.device_key(adapter, address);
        let kept = self.keyring.kept(&device_key);
        let has_key = matches!(kept, Some(Kept::Key(_)));
        if !has_report && runtime.model_id.is_none() && kept.is_none() {
            return None;
        }
        let model = runtime
            .model_id
            .as_ref()
            .and_then(|id| self.catalog.get(id));
        let recent = self
            .paired_at
            .read()
            .await
            .get(&device_key)
            .is_some_and(|start| start.elapsed() < PAIRING_WINDOW);
        let controls_available = connected
            && self.controls_enabled(&device_key)
            && self.connections.lock().await.writers.contains_key(&address);
        Some(FastPairFeatures {
            advertised_capabilities,
            controls_available,
            authenticated_controls: controls_available
                && runtime.session_nonce.is_some()
                && has_key,
            ..capabilities::describe(
                runtime,
                kept.as_ref(),
                self.keyring.seen(),
                model.map(|model| model.name.as_str()),
                recent,
            )
        })
    }

    pub async fn note_connection_change(&self, address: Address, connected: bool) {
        // Observe real transitions, including cycles shorter than reconciliation.
        // Retire pending attempts without letting late completions affect a new one.
        self.connections
            .lock()
            .await
            .note_connection_change(address, connected);
        self.retry_changed.notify_one();
    }

    pub async fn note_pairing(&self, adapter: &str, address: Address, paired: bool) {
        let key = self.identities.device_key(adapter, address);
        let mut windows = self.paired_at.write().await;
        windows.retain(|_, start| start.elapsed() < PAIRING_WINDOW);
        if paired {
            if let std::collections::hash_map::Entry::Vacant(entry) = windows.entry(key) {
                entry.insert(Instant::now());
                let changes = self.changes.clone();
                self.tasks.spawn("fast-pair-pairing-window", async move {
                    tokio::time::sleep(PAIRING_WINDOW).await;
                    let _ = changes.send(());
                });
            }
        } else {
            windows.remove(&key);
        }
        let _ = self.changes.send(());
    }

    pub async fn provision_from_catalog(
        &self,
        adapter: &Adapter,
        device: &Device,
        progress: &OperationProgress,
    ) -> Result<()> {
        let (model_id, _) = self
            .wait_for_provisioning_metadata(device.address())
            .await?;
        let model = self.catalog.get(&model_id).ok_or_else(|| {
            say(
                Trouble::NoMetadata,
                "fast-pair-models.json says nothing of this model",
            )
        })?;
        self.provision_account_key(adapter, device, &model.anti_spoofing_public_key, progress)
            .await
    }

    pub async fn auto_provision(
        &self,
        adapter: &Adapter,
        device: &Device,
        progress: &OperationProgress,
    ) -> Result<()> {
        if self.catalog.is_empty() {
            return Ok(());
        }
        let key = self
            .identities
            .device_key(device.adapter_name(), device.address());
        if !self.controls_enabled(&key) || self.keyring.kept(&key).is_some() {
            return Ok(());
        }
        let uuids = device.uuids().await?.unwrap_or_default();
        if !uuids.contains(&self.uuids.message_stream) && !uuids.contains(&self.uuids.service) {
            return Ok(());
        }
        let (model_id, _) = self
            .wait_for_provisioning_metadata(device.address())
            .await?;
        if let Some(model) = self.catalog.get(&model_id) {
            self.provision_account_key(adapter, device, &model.anti_spoofing_public_key, progress)
                .await?;
        }
        Ok(())
    }

    async fn answer_audio_switch_query(&self, address: Address) -> Result<()> {
        // Version zero is deliberate. Multipoint/ANC controls are implemented,
        // but encrypted-advertisement-driven Audio Switch seeker policy is not.
        // Never advertise 0x0102 just because the Provider supports that version.
        for name in self.session.adapter_names().await? {
            let adapter = self.session.adapter(&name)?;
            if adapter.device_addresses().await?.contains(&address) {
                return self
                    .send_authenticated(
                        &adapter.device(address)?,
                        AUDIO_SWITCH_GROUP,
                        AUDIO_SWITCH_CAPABILITY_CODE,
                        &[0, 0, 0, 0],
                    )
                    .await;
            }
        }
        bail!("Audio Switch peer disappeared")
    }

    pub async fn set_multipoint(&self, device: &Device, enabled: bool) -> Result<()> {
        let can_be_set = self
            .runtime
            .read()
            .await
            .get(&device.address())
            .and_then(|state| state.multipoint)
            .is_some_and(|it| it.supported && it.configurable);
        if !can_be_set {
            return Err(say(
                Trouble::NoControl,
                "the device has no multipoint that can be set",
            ));
        }
        self.send_authenticated(
            device,
            AUDIO_SWITCH_GROUP,
            SET_MULTIPOINT_CODE,
            &[u8::from(enabled)],
        )
        .await
    }

    pub async fn set_noise_control(&self, device: &Device, mode: NoiseMode) -> Result<()> {
        self.validate_control(device).await?;
        let frame = {
            let runtime = self.runtime.read().await;
            let state = runtime
                .get(&device.address())
                .and_then(|state| state.noise_control.as_ref())
                .ok_or_else(|| {
                    say(
                        Trouble::NoControl,
                        "the device has not reported a noise control",
                    )
                })?;
            noise_control_frame(state, mode)?
        };
        self.pending_commands
            .execute(
                (
                    device.address(),
                    HEARABLE_CONTROLS_GROUP,
                    SET_ANC_STATE_CODE,
                ),
                self.send_frame(device.address(), frame),
            )
            .await
    }

    /// Gives the device an account key, and the keyring the same one. If the keyring cannot
    /// take one, this waits for it as long as the device would take one.
    pub async fn provision_account_key(
        &self,
        adapter: &Adapter,
        device: &Device,
        anti_spoofing_key: &str,
        progress: &OperationProgress,
    ) -> Result<()> {
        if !device.is_paired().await? {
            return Err(say(Trouble::NotPaired, "only a paired device takes a key"));
        }
        if device.is_blocked().await? {
            return Err(say(Trouble::Blocked, "a blocked device takes no key"));
        }
        let key = self
            .identities
            .device_key(device.adapter_name(), device.address());
        self.keyring.has_none(&key)?;
        let paired_at = self.paired_at.read().await.get(&key).copied();
        let until = paired_at.ok_or_else(too_late)? + PAIRING_WINDOW;
        let taker = PairedDevice {
            provider: self,
            adapter,
            device,
            anti_spoofing_key,
        };
        give_key(&self.keyring, &key, until, progress, &taker).await?;
        tracing::info!(peer = %peer(device.address()), "Fast Pair account key provisioned");
        let _ = self.changes.send(());
        Ok(())
    }

    /// As if it had said it over its connection.
    #[cfg(test)]
    pub(crate) async fn says_its_model(&self, address: Address, model_id: [u8; 3]) {
        self.update_runtime(address, model_id, |state| &mut state.model_id)
            .await;
    }

    async fn wait_for_provisioning_metadata(
        &self,
        address: Address,
    ) -> Result<([u8; 3], Option<Address>)> {
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if let Some(metadata) = self
                    .runtime
                    .read()
                    .await
                    .get(&address)
                    .and_then(|runtime| Some((runtime.model_id?, runtime.ble_address)))
                {
                    return metadata;
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await
        .map_err(|_| {
            say(
                Trouble::Late,
                "the device did not say in time what model it is",
            )
        })
    }

    fn controls_enabled(&self, device_key: &str) -> bool {
        self.management
            .device_policy(device_key)
            .fast_pair_controls_enabled
    }

    async fn validate_control(&self, device: &Device) -> Result<String> {
        if !device.is_paired().await? {
            return Err(say(Trouble::NotPaired, "controls need a paired device"));
        }
        if device.is_blocked().await? {
            return Err(say(
                Trouble::Blocked,
                "controls need a device that is not blocked",
            ));
        }
        if !device.is_connected().await? {
            return Err(say(Trouble::NoControl, "controls need a connected device"));
        }
        let key = self
            .identities
            .device_key(device.adapter_name(), device.address());
        if !self.controls_enabled(&key) {
            return Err(say(
                Trouble::ControlsOff,
                "the controls of Fast Pair are switched off for this device",
            ));
        }
        Ok(key)
    }

    async fn send_authenticated(
        &self,
        device: &Device,
        group: u8,
        code: u8,
        message: &[u8],
    ) -> Result<()> {
        let device_key = self.validate_control(device).await?;
        let address = device.address();
        let session_nonce = self
            .runtime
            .read()
            .await
            .get(&address)
            .and_then(|state| state.session_nonce)
            .ok_or_else(|| say(Trouble::NoControl, "the device has begun no session"))?;
        let account_key = match (self.keyring.kept(&device_key), self.keyring.seen()) {
            (Some(Kept::Key(key)), _) => key,
            (kept, seen) => {
                let why = match (kept, seen) {
                    (Some(Kept::Several), _) => Trouble::SeveralKeys,
                    (Some(_), _) => Trouble::KeyLocked,
                    (None, KeyringSeen::Open) => Trouble::NoControl,
                    (None, KeyringSeen::Locked) => Trouble::KeyringLocked,
                    (None, KeyringSeen::Away) => Trouble::KeyringAway,
                };
                return Err(say(why, "there is no account key to use for this device"));
            }
        };
        let mut message_nonce = [0_u8; 8];
        UnwrapErr(SysRng).fill_bytes(&mut message_nonce);
        let frame = commands::authenticated_frame(
            group,
            code,
            message,
            account_key.reveal_secret(),
            &session_nonce,
            &message_nonce,
        )?;
        self.pending_commands
            .execute((address, group, code), self.send_frame(address, frame))
            .await
    }

    fn spawn_request_handler(provider: Arc<Self>, mut requests: ProfileHandle) {
        let owner = Arc::clone(&provider);
        owner.tasks.spawn("fast-pair-rfcomm-requests", async move {
            while let Some(request) = requests.next().await {
                let address = request.device();
                let newly_connected = provider.connections.lock().await.mark_connected(address);
                if !newly_connected {
                    request.reject(ReqError::Rejected);
                    continue;
                }
                match request.accept() {
                    Ok(stream) => {
                        tracing::debug!(peer = %peer(address), transport = "RFCOMM", "Fast Pair Message Stream connected");
                        Self::spawn_reader(Arc::clone(&provider), address, "RFCOMM", stream);
                    }
                    Err(error) => {
                        tracing::warn!(peer = %peer(address), %error, "could not accept Fast Pair Message Stream");
                        provider.connection_ended(address).await;
                    }
                }
            }
            tracing::warn!("Fast Pair profile request stream ended");
        });
    }

    fn spawn_reader<R>(provider: Arc<Self>, address: Address, transport: &'static str, stream: R)
    where
        R: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let owner = Arc::clone(&provider);
        owner.tasks.spawn("fast-pair-reader", async move {
            tracing::info!(peer = %peer(address), %transport, "Fast Pair battery stream started");
            let result = crate::task::catch(
                "Fast Pair message stream",
                run_message_stream(&provider, address, stream),
            )
            .await;
            if let Err(error) = result {
                tracing::warn!(peer = %peer(address), %transport, error = %error, error_chain = %format!("{error:#}"), "Fast Pair battery stream failed");
            } else {
                tracing::info!(peer = %peer(address), %transport, "Fast Pair battery stream closed");
            }
            provider.connection_ended(address).await;
        });
    }

    fn spawn_reconciler(provider: Arc<Self>) {
        let mut changes = provider.changes.subscribe();
        let owner = Arc::clone(&provider);
        owner.tasks.spawn("fast-pair-reconciler", async move {
            let mut interval = tokio::time::interval(RECONCILE_INTERVAL);
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                let deadline = provider.connections.lock().await.retry.next_deadline();
                tokio::select! {
                    _ = interval.tick() => {}
                    _ = retry::wait_for_deadline(deadline) => {}
                    // Re-arm the timer when a worker schedules a retry. Notify
                    // retains a permit if the failure races with this select.
                    _ = provider.retry_changed.notified() => continue,
                    result = changes.recv() => if !crate::task::settle_changes(result, &mut changes, Duration::from_millis(100)).await {
                        break;
                    }
                }
                // Consume due deadlines even if a device vanished or its
                // services are no longer ready, avoiding an expired-timer spin.
                provider.connections.lock().await.retry.clear_due();
                provider.reconcile().await;
            }
        });
    }

    async fn reconcile(self: &Arc<Self>) {
        let adapter_names = match self.session.adapter_names().await {
            Ok(names) => names,
            Err(error) => {
                tracing::warn!(%error, "could not list adapters for Fast Pair battery provider");
                return;
            }
        };
        for adapter_name in adapter_names {
            if let Err(error) = self.reconcile_adapter(&adapter_name).await {
                tracing::warn!(%adapter_name, error = %error, error_chain = %format!("{error:#}"), "Fast Pair adapter reconciliation failed");
            }
        }
    }

    async fn reconcile_adapter(self: &Arc<Self>, adapter_name: &str) -> Result<()> {
        let adapter = self
            .session
            .adapter(adapter_name)
            .context("open Fast Pair adapter")?;
        let addresses = adapter
            .device_addresses()
            .await
            .context("list Fast Pair adapter devices")?;
        for address in addresses {
            if let Err(error) = self.reconcile_device(&adapter, address).await {
                tracing::warn!(peer = %peer(address), error = %error, error_chain = %format!("{error:#}"), "Fast Pair device reconciliation failed");
            }
        }
        Ok(())
    }

    async fn reconcile_device(self: &Arc<Self>, adapter: &Adapter, address: Address) -> Result<()> {
        let device = adapter.device(address).context("open Fast Pair device")?;
        if !device
            .is_connected()
            .await
            .context("read Fast Pair device connection state")?
        {
            self.remove_report(address).await;
            self.connections
                .lock()
                .await
                .note_connection_change(address, false);
            return Ok(());
        }
        let Some(uuids) = device
            .uuids()
            .await
            .context("read Fast Pair device services")?
        else {
            return Ok(());
        };
        if let Some(transport) = select_transport(
            self.rfcomm_available,
            uuids.contains(&self.uuids.message_stream),
            uuids.contains(&self.uuids.service),
        ) {
            // Cached BR/EDR UUIDs suffice for ConnectProfile, which can itself
            // complete service resolution. Waiting for ServicesResolved here
            // deadlocks some reconnects. Busy failures retain bounded backoff.
            // BLE still needs resolved GATT services to read its dynamic PSM.
            if transport == MessageStreamTransport::L2cap
                && !device
                    .is_services_resolved()
                    .await
                    .context("read Fast Pair GATT readiness")?
            {
                return Ok(());
            }
            self.ensure_connected(device, transport).await;
        }
        Ok(())
    }

    async fn ensure_connected(self: &Arc<Self>, device: Device, transport: MessageStreamTransport) {
        let address = device.address();
        let Some(attempt) = self.connections.lock().await.begin(address, transport) else {
            return;
        };
        let provider = Arc::clone(self);
        self.tasks.spawn("fast-pair-connect", async move {
            let result = crate::task::catch("Fast Pair connection", async {
                tokio::time::timeout(CONNECT_TIMEOUT, provider.connect_transport(&device, transport))
                    .await
                    .context("Fast Pair connection timed out")?
            }).await;
            match result {
                Ok(Some(stream)) if provider.connections.lock().await.connect_completed(address, attempt) => {
                    tracing::debug!(peer = %peer(address), ?transport, "Fast Pair Message Stream connected");
                    Self::spawn_reader(Arc::clone(&provider), address, "BLE L2CAP", stream);
                }
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(peer = %peer(address), ?transport, error = %error, error_chain = %format!("{error:#}"), "Fast Pair connection failed");
                    provider.connections.lock().await.connection_failed(address, attempt, &error);
                    provider.retry_changed.notify_one();
                }
            }
        });
    }

    async fn connect_transport(
        &self,
        device: &Device,
        transport: MessageStreamTransport,
    ) -> Result<Option<L2capStream>> {
        match transport {
            // RFCOMM's stream is delivered to the registered profile handler.
            MessageStreamTransport::Rfcomm => device
                .connect_profile(&self.uuids.message_stream)
                .await
                .context("Fast Pair profile connection failed")
                .map(|()| None),
            MessageStreamTransport::L2cap => self.connect_l2cap(device).await.map(Some),
        }
    }

    async fn connect_l2cap(&self, device: &Device) -> Result<L2capStream> {
        let psm = match self.read_message_stream_psm(device).await? {
            PsmAvailability::Ready(psm) => psm,
            PsmAvailability::Unknown => {
                self.connections
                    .lock()
                    .await
                    .retry
                    .psm_unknown(device.address());
                bail!("Fast Pair Message Stream PSM is not ready (bounded retry)")
            }
            PsmAvailability::Unavailable => {
                // Google BLE Device specification: do not use this component
                // again in this connection session; this is not a transient I/O error.
                self.connections
                    .lock()
                    .await
                    .retry
                    .psm_unavailable(device.address());
                bail!("Fast Pair Message Stream PSM is unavailable for this connection")
            }
        };
        let address_type = device
            .address_type()
            .await
            .context("read Fast Pair BLE address type")?;
        if address_type == AddressType::BrEdr {
            bail!("Fast Pair L2CAP requires a Bluetooth LE address");
        }
        let adapter = self
            .session
            .adapter(device.adapter_name())
            .context("open Fast Pair BLE adapter")?;
        let local_address = adapter
            .address()
            .await
            .context("read Fast Pair BLE adapter address")?;
        let socket = L2capSocket::<L2capStream>::new_stream()
            .context("create Fast Pair BLE L2CAP socket")?;
        socket
            .set_security(Security {
                level: SecurityLevel::Medium,
                key_size: 0,
            })
            .context("secure Fast Pair BLE L2CAP socket")?;
        socket
            .bind(L2capSocketAddr::new(
                local_address,
                AddressType::LePublic,
                0,
            ))
            .context("bind Fast Pair BLE L2CAP socket")?;
        socket
            .connect(L2capSocketAddr::new(device.address(), address_type, psm))
            .await
            .context("connect Fast Pair BLE L2CAP socket")
    }

    async fn read_message_stream_psm(&self, device: &Device) -> Result<PsmAvailability> {
        let service = find_service(device, self.uuids.service)
            .await?
            .context("Fast Pair GATT service is unavailable")?;
        let characteristic = find_characteristic(&service, self.uuids.message_stream_psm)
            .await?
            .context("Fast Pair Message Stream PSM characteristic is unavailable")?;
        let value = characteristic
            .read()
            .await
            .context("read Fast Pair Message Stream PSM")?;
        decode_message_stream_psm(&value)
    }

    async fn install_writer(&self, address: Address, writer: mpsc::Sender<Vec<u8>>) {
        self.connections
            .lock()
            .await
            .writers
            .insert(address, writer);
        self.runtime.write().await.entry(address).or_default();
        let _ = self.changes.send(());
    }

    async fn send_frame(&self, address: Address, frame: Vec<u8>) -> Result<()> {
        let writer = self
            .connections
            .lock()
            .await
            .writers
            .get(&address)
            .cloned()
            .context("Fast Pair Message Stream is not connected")?;
        tokio::time::timeout(Duration::from_secs(1), writer.send(frame))
            .await
            .context("Fast Pair Message Stream writer is stalled")?
            .context("Fast Pair Message Stream writer ended")
    }

    async fn update_runtime<T: PartialEq>(
        &self,
        address: Address,
        value: T,
        field: fn(&mut RuntimeReport) -> &mut Option<T>,
    ) {
        {
            let mut reports = self.runtime.write().await;
            let target = field(reports.entry(address).or_default());
            if target.as_ref() == Some(&value) {
                return;
            }
            *target = Some(value);
        }
        let _ = self.changes.send(());
    }

    async fn update_report(&self, address: Address, report: BatteryReport) {
        let changed = self.reports.write().await.insert(address, report) != Some(report);
        if changed {
            tracing::debug!(
                peer = %peer(address),
                left = ?report.left,
                right = ?report.right,
                case = ?report.case,
                "Fast Pair component battery updated"
            );
            let _ = self.changes.send(());
        }
    }

    async fn remove_report(&self, address: Address) {
        if self.reports.write().await.remove(&address).is_some() {
            let _ = self.changes.send(());
        }
    }

    async fn connection_ended(&self, address: Address) {
        self.connections.lock().await.ended(address);
        self.retry_changed.notify_one();
        self.pending_commands.disconnect(address);
        let runtime_changed = self.runtime.write().await.remove(&address).is_some();
        self.remove_report(address).await;
        if runtime_changed {
            let _ = self.changes.send(());
        }
    }
}
