# bt-daemon

The Bluetooth daemon of the session: adapters, devices, pairing, searches, files, and the
sound and the controls of headphones.

`bt-daemon daemon` serves `$XDG_RUNTIME_DIR/bt-daemon.sock`, and that is its only door: no
interface on the session bus, no lines of JSON, and no command that is a client. Everything
that is said there is a type in [`bt-api`](../../api/bt/src/lib.rs), which also says what a
caller sees of a pairing and how a message may change. Both ends are the same build; another
one is turned away at the opening. `default.target` starts `bt-daemon.service`; nobody starts
it by calling it.

`bt_daemon::run(config, stop)` is the whole daemon, and `stop` ends it at any time, also while
it waits for the bus or for obexd to start; `src/main.rs` is the program around it, and
`src/config.rs` says which folders it uses.

**What belongs to a connection.** An operation on a device, a search and a file that is sent
belong to the connection that began them. Only there can they be followed and stopped, and
when it ends, they end. To stop watching stops nothing. What was told to BlueZ is never undone
and never told again by itself. Prompts of a pairing and files that come in belong to nobody:
everybody sees them, and the first answer counts.

**When the daemon stops,** nobody gets in any more, every watch ends with `Closing`, and a call
that is under way is answered: `Unconfirmed` if nobody knows what became of it. The daemon
gives BlueZ and the devices no new orders by itself: no power after BlueZ came back, no
connection again, no next step of an operation. It only ends what it has begun. What a caller
has asked for and BlueZ has not answered is saved as it was asked, so that the next start does
not undo it. A stop has an end: every wait has a limit, all of them together 30 seconds, and
`TimeoutStopSec` of the unit is 40. What did not end in time is in the log. When the
connection to the session bus is lost, the daemon ends with an error and the unit starts it
again. It never gives up, and waits longer each time, from 2 to 30 seconds
([how](../README.md#when-a-daemon-ends-with-an-error)). `.bt-daemon.sock.lock` stays in the
runtime folder after a stop: without it, two daemons that start at that moment could both
take the socket.

| Process | Runs as | What is in it |
|---|---|---|
| `bt-daemon daemon` | the user, in the session | everything: BlueZ over D-Bus, the pairing agent, PipeWire (a thread), files over obexd, the headphone protocols, the keyring over D-Bus, and the socket |
| `bt-rssi-helper` | the system user `bt-rssi-helper`, with `CAP_NET_ADMIN` and nothing else | the signal strength of connected devices, on the system bus. The daemon asks it and does without if it is not there |

The project uses BlueZ (`bluetoothd`) as its system backend. It uses the official [`bluer`](https://github.com/bluez/bluer) Rust bindings and uses `zbus` for obexd, the keyring, and BlueZ interfaces not covered by BlueR.

## Nix development environment

The framework is in this repository and every daemon uses the same copy. See
[Building and testing the daemons](../README.md). Enter the shell that carries bt's
audio stack:

```sh
direnv allow
# or without direnv, from this directory:
nix develop ../..#bt
```

The shell provides Rust, Cargo, Clippy, rustfmt, rust-analyzer, BlueZ tools, D-Bus development headers, `busctl`, `wpctl`, LLVM coverage tools, and `just`.

Run the development checks:

```sh
just check
just nix-check
```

Ask BlueZ and print the adapters and devices, or run the read-only smoke test, which asks PipeWire too. Both are for people and go past the daemon that runs:

```sh
just probe
just hardware-smoke
```

The tracked interactive hardware matrix and rollout gates are in [`docs/hardware-acceptance.md`](docs/hardware-acceptance.md).

Build or run through Nix:

```sh
nix build ../..#bt-daemon
nix run ../..#bt-daemon -- probe-bluez
```

The Nix package set includes BlueZ 5.87+ and PipeWire 1.6.11+. Building this project
alone does not upgrade running host services. See [audio stack deployment and
acceptance](docs/audio-stack-upgrade.md) for the opt-in NixOS module.

## The keys of Fast Pair

An account key that the daemon has given to a device is in the Secret Service of the session,
the keyring of the system (`org.freedesktop.secrets`), and nowhere else: in no file of ours and
not in the database. In memory there is a copy for as long as the keyring is open.

| The keyring is | What the daemon does |
|---|---|
| open | It finds its keys there, saves new ones, and deletes the one of a device that is removed. |
| locked or away | It says so, in `Snapshot::keyring` and in the journal. Everything that needs no key goes on. A device that has a key, or may have one, is not removed. A keyring that is there and does not answer within five seconds counts as away, and is asked again after a second. |

* **Giving a device a key waits for the keyring**, in the stage `WaitingForKeyring`, for as long
  as the minute after the pairing lasts. Until the keyring is open the device gets nothing: it
  would have a key that nobody else has. The pairing itself does not wait and is not undone.
  The minute holds to the last step: the clock is looked at once more before the device gets it.
* **A device and its key go together.** `Remove` deletes the key first and then has BlueZ remove
  the device. If the key cannot be deleted, that is refused as `KeyringLocked`, `KeyringAway` or
  `KeyLocked`. Nothing is changed then and nothing is remembered for later: the person opens the
  keyring (`OpenKeyring`) and tries again.
* **Also when somebody else removes the device,** with another program: then all that the daemon has
  of it goes, its key, its policy, its history and its address. But only on the word of BlueZ,
  heard by the daemon while it runs, and only of a device that this BlueZ had paired. BlueZ says
  the same of its devices when their adapter is pulled out and when it stops, so its word counts
  only if the device is still missing in two looks five seconds apart, with the same BlueZ and no
  adapter that came or went since. Otherwise the word is forgotten, and not kept for later. If the
  keyring cannot let the key go at that moment, the daemon remembers that the device was removed
  until the keyring opens, and looks once more before it deletes: a device that BlueZ has again by
  then keeps its key, and that it was removed is forgotten. That is remembered in memory only, and
  is gone with the daemon (`src/bluez/gone.rs`).
* **The word of BlueZ is that of BlueZ.** Everybody on the system bus can send the daemon a signal
  that looks like one of BlueZ. So all signals of BlueZ come in at one place, which takes only
  those of the one that has its name on the bus (`src/bluez/signals.rs`). And no signal alone has
  anything written down or deleted: that a device is paired, and that it is gone, is asked of
  BlueZ first.
* **A list that is shorter deletes nothing.** What the daemon remembers and BlueZ does not list is
  never a reason to delete a key, not at the start, not after BlueZ came back, and not after the
  keyring opened: BlueZ may have lost its list. So after `/var/lib/bluetooth` was cleared, on a new
  installation with the same home, and with two systems on one home and one adapter, everything
  stays. The price is that a device which was removed while the daemon did not run keeps its key.
* **What is left over is told,** in `Snapshot::left_over`: every device that the daemon remembers
  and BlueZ does not have, and whether it has a key or may have one. Also one without a key: the
  daemon still has its address and its policy. Also one whose adapter is not there: that may have
  been pulled out for a moment, and then the device is in the list for that time, or it may never
  return. And also one that was just removed, while the daemon is finding out what that means. So
  at no time does the daemon have something of a device that no list speaks of. `Remove` deletes
  the key of such a device and all that is remembered of it. It looks twice as well, so it takes
  five seconds, it does not ask BlueZ to remove anything, and it is refused in the same way while
  the key cannot be deleted. If BlueZ has the device again at one of the looks, it is removed like
  any other. The daemon writes down no names, so the state has none for it, only the kind of
  device, its icon and its address.
* **Only a device that is known to have no key can go without the keyring.** In
  `known-devices.json` the daemon notes beside the opaque key of a device *that* it has an
  account key, or that it has none, and never the key itself. That it has none is known when the
  keyring was open and had none, or when the device is new here. A device that was paired with
  another program is new here too: its opaque key is made when the daemon first sees it, so no
  keyring has anything for it, and it goes whether the keyring is open, locked or away. A
  device waits for the keyring all the same if that finds something for it, which most can do while
  they are locked. That a locked one finds nothing is no proof, because some find nothing at all
  then. If a key could not be saved, the note is again what it was, or stays that there is
  one if the keyring may have it all the same. The rule is in one place, `Keyring::forget`.
* **A device can be left without its key:** the key is deleted, and then BlueZ refuses to remove
  the device, or the removal is given up. It is paired as before and works, but for what needs
  the key. `FastPairFeatures::provisioning` says `NotJustPaired` of it, or `NoMetadata` if the
  model is not known here: pairing it again gives it another key. It can be removed at any time.
* **Only the default collection of the keyring counts,** where the daemon saves. What is in
  another one is neither used nor deleted. Of several keys for one device none is used
  (`SeveralKeys`), nor is one that is locked by itself (`KeyLocked`), and the device is given no
  other. Removing it deletes them all, or none if one of them is locked by itself.
* **What the keyring says of an error is thrown away.** It may repeat what it was sent. The
  journal has the method and a word of our own.
* **The daemon never asks the keyring to open by itself.** That puts a window on the screen. It
  says that the keyring is locked, and in `Snapshot::keys_waiting` how many devices wait for it
  at the moment. A person who wants it open asks for it with `OpenKeyring`, at any time and not
  only while a device waits. Then the keyring shows its window; the password goes from there to
  the keyring, and the daemon does not see it. The answer is that the keyring is open, or why
  not: `Dismissed`, `Away`, or `Late` after two and a half minutes, and then the daemon takes
  the window away. There is one window at a time, and whoever asks meanwhile waits for the same.
  It does not lengthen the minute of a device that waits. When the daemon stops, it takes the
  window away first.
* On the way over the session bus a key is not encrypted (the session is `plain`): the encrypted
  one needs a key exchange and a cipher mode that nothing here has, and a crate that brings them
  is not cheap to fit to the runtime rules of this workspace. Whoever can listen there is the
  same user, who can ask the keyring as well.

What the daemon of the old shell remembered is stranded: this one begins without any device and
without any setting, and learns from BlueZ which devices are paired. `device-identities.json`,
`device-policy.json`, `management-policy.json`, `runtime-state.json` and
`fast-pair-account-keys.json` stay where they are, unread and unchanged, with the devices, their
policies and their keys in them, whatever they say. A key that an old daemon put into the keyring
stays there untouched too, and a device from then has to be paired again to be given a new one.

**What a person sets again, once:**

| What | It begins as |
|---|---|
| Bluetooth at login: as it was, on, or off | as it was |
| Devices are connected again after the machine wakes up | yes |
| A device is trusted when it is paired | yes |
| The preferred adapter | none |
| The list shows devices that are blocked, and devices that were there lately | neither |

Which adapters were on is not known at the first start: they stay as BlueZ has them, and from then
on the daemon remembers it. What one device had of its own is set again with that device.

**Those old keys can be removed by hand only.** This daemon cannot tell whose they are, so it
names them nowhere. Each is an item of the keyring with the attributes `xdg:schema`, which is
`org.laufan.BluetoothDaemon.FastPairAccountKey`, and `device`, the opaque key that the old daemon
had for the device (the right side of `devices` in `device-identities.json`). An application for
passwords and keys such as Seahorse shows them and deletes them. In a terminal, for one device:

```sh
secret-tool clear xdg:schema org.laufan.BluetoothDaemon.FastPairAccountKey device <opaque key>
```

Without `device` and what follows it, that deletes every such key, those of this daemon too, and
`secret-tool search` prints the keys themselves.

The settings of the daemon as a whole and which adapters were on (`management-policy.json`,
`runtime-state.json`) are not about remembered devices, and are read as before.

## What it does

The daemon provides rich adapter/device snapshots, global radio/rfkill state, adapter power/settings, bounded caller-owned discovery, and pair/connect/disconnect/trust/block/wake/rename/reset-name/remove operations. A search ends with the connection of its caller, and an adapter goes on searching while another search needs it. Pair and connect are staged, power-aware workflows with progress events and bounded service resolution; remove disconnects first. Only one mutating operation may run per device, while unrelated devices may be managed concurrently; a file that is sent to a device takes its turn with them. So much goes on at once at most, and one more is refused as `NotDone::Busy`: 16 searches and 64 files that are sent for one program, 64 and 256 for all. Of files that come in, 8 from one device and 32 from all wait for an answer or are on their way; one more is refused to the device, and nobody is asked. The numbers are in `bt_api::requests`. The daemon monitors BlueZ adapter hotplug, adapter properties, device additions/removals, and device properties, then publishes debounced `Changed` states. Snapshots distinguish no-adapter, powered-off, soft-rfkill, hard-rfkill, and operational states. Global power operations update rfkill when permitted and retain adapter-power fallback behavior when soft-blocking is unavailable. Snapshots include adapter discoverability/timeouts and device bonding, service resolution, address type, modalias, UUID/service summaries, battery provenance, RSSI and session last-seen state. Management policy is persisted privately through `UpdateManagement`: login behavior (`Remember`, `Enable`, or `Disable`), reconnect-after-resume, trust-after-pair, preferred adapter, and blocked/recent-device visibility. `UpdateDevicePolicy` adds per-device reconnect, connect-power, service-resolution, preferred-audio-profile, default-output routing, and `fast_pair_controls_enabled` overrides; `Some(None)` restores the global or default behavior. Whether a device is trusted after pairing is no policy of it: that is chosen at the pairing, in `DeviceOperation::Pair`, and a pairing that does not say it takes the setting for every device. Later, trust is changed with `SetTrusted`. Only a paired device has a policy of its own (`NotPaired` otherwise): of one that was only heard nothing is on the disk, and nothing would find the policy again. Before a policy is acknowledged, the identity it is saved under is on the disk. Setting `fast_pair_controls_enabled` to `false` disables ANC and authenticated multipoint commands and automatic Fast Pair provisioning without deleting account keys from the keyring, changing Bluetooth pairing, or stopping read-only mode/battery reporting. Setting it back to `true` reuses the stored key; the default is `true`. The daemon records adapter power and connected opaque device keys, watches logind suspend/resume, restores power, and optionally reconnects devices with bounded attempts. For paired devices, the latest non-empty BlueZ icon, battery reports, Fast Pair model ID, and verified component topology are persisted. Stable presentation metadata is restored immediately after a restart or at the beginning of a connection while live services initialize; stale battery percentages remain hidden while connected. The first reliable semantic device type is retained across transient connection metadata, while stronger evidence (such as left/right component reports identifying earbuds) may refine a generic type; forgetting a device clears this presentation history and its opaque key, and if it is paired again it has another one. Nearby unpaired devices are retained in an in-memory five-minute cache after discovery stops, with their last signal marked non-live; discovery cache entries are never persisted and rotating private addresses are not merged.

For connected devices exposing Google's documented Fast Pair services, an optional backend provider opens either the authenticated RFCOMM Message Stream or the secure BLE L2CAP Message Stream. The stream is bidirectional: the daemon consumes component battery updates, queries Audio Switch/multipoint and Hearable Controls/ANC state, and sends authenticated control messages when it owns an account key. RFCOMM channels are resolved through SDP. For BLE-only providers, the daemon reads the encrypted `FE2C1239-8366-4814-8EB0-01DE32100BEA` GATT characteristic, validates its ready state and dynamic PSM, and opens an LE credit-based L2CAP stream on that PSM. Verified left, right, and case readings replace BlueZ's aggregate value while the stream is live; unknown components are omitted and the aggregate remains the fallback. Device eligibility and transport selection use only standard Fast Pair UUIDs, so no manufacturer, model, address, RFCOMM channel, or L2CAP PSM is hardcoded. Connected BR/EDR devices with the cached Message Stream UUID may reconnect even while BlueZ reports `ServicesResolved=false`: `ConnectProfile` can itself finish service resolution. BLE L2CAP still waits for resolved GATT services before reading its dynamic PSM. Busy failures retain bounded retries/backoff. A pending Fast Pair attempt with no delivered stream expires after 30 seconds on reconciliation and enters failure backoff; disconnect observations also retire pending attempts. Attempt IDs fence late outbound results, and live readers retain ownership of their teardown.

The daemon supports Google's retroactive account-key procedure immediately after traditional pairing. A production Provider's 64-byte anti-spoofing public key must be supplied from trusted Fast Pair model metadata; it cannot be derived from the advertised model ID. The daemon recognizes both the legacy three-byte discoverable Model ID and GFPS 3.3.1 length/type-tagged LE Audio Sharing advertisements in BlueZ service data, without treating account-key-filter advertisements as identities. `fast_pair.advertised_capabilities` reports untrusted `le_audio_sharing` and `factory_new` hints; neither proves ownership or enables sharing. Unknown versions, malformed fields, duplicate known fields, and Model IDs outside the supported 24-bit catalog are rejected. Temporary-session (`0xFF`) keys and full LE Audio Sharing are not implemented; persistent keys remain `0x04` only. Shelllist exposes a Fast Pair setup card and the reason provisioning is unavailable. Install trusted, model-specific metadata in `/etc/bluetooth/fast-pair-models.json` (or set `BT_DAEMON_FAST_PAIR_METADATA` to an operator-controlled file):

```json
{"version":1,"models":{"aabbcc":{"name":"Device model","anti_spoofing_public_key":"<128 hexadecimal characters from trusted model metadata>"}}}
```

This example is a schema, **not a usable key**. Protect the file and its parent directories from other users; group/world-writable files are rejected. Restart the daemon after installing metadata. No production keys are bundled or downloaded. After pairing, the daemon automatically provisions a matching catalog entry; `ProvisionFastPair` without a public key also uses this catalog. A caller can instead give one with `Pair` or with `ProvisionFastPair`. A pairing observed within the last minute is required; already paired devices must be re-paired rather than pretending their retroactive window remains open. Account keys are generated with the required `0x04` type byte, written through the ECDH/AES GATT handshake, and kept in [the keyring](#the-keys-of-fast-pair). Secrets and control MAC material are never logged.

The controls are `SetMultipoint` and `SetNoiseControl` of `OperateDevice`.

ANC follows the current Hearable Controls specification: four-byte control data with no account key, nonce, or MAC requirement. Pairing, a live connection/stream, unblocked state, supported/settable modes, and `fast_pair_controls_enabled` are still required. Multipoint commands continue to require account-key authentication.

Sony headphones (WF-1000XM4 and newer, using the v2 command set) keep noise control off the Fast Pair stream, even when they use it for battery. For connected devices exposing the Sony Headphones Connect RFCOMM service `956c7b26-d49a-4ba8-b03f-b17d393cb6e2`, a second optional provider opens that channel, queries the noise-cancelling/ambient-sound state, follows its state notifications, and maps `Transparent`, `Off`, and `NoiseCancelling` to it; Sony's separate adaptive sound control is not offered. Focus-on-voice and the ambient level are preserved when only the mode changes. Sony noise control is not a Fast Pair control, so `fast_pair_controls_enabled` does not gate it. Like Fast Pair RFCOMM, its connected-device reconciler accepts the cached Sony service UUID without waiting indefinitely for `ServicesResolved`; its existing duplicate-connection guard and busy/failure backoff remain.

Every device snapshot carries vendor-neutral `noise_control` (`source`, `available_modes`, `settable_modes`, `active_mode`) from whichever channel reports it. Sony state is preferred; otherwise it mirrors `fast_pair.noise_control`. `can_set_noise_control` is true when either channel can accept a mode.

There are limits to what goes on at once, in `bt_api::requests` (`MOST_…`): of everybody, and of one program with all its connections (the process that made them). The last quarter of the places is for programs that have none yet, so that a few that take all they may shut nobody out. Every caller is of the same user, and nothing keeps that user from starting nineteen programs that take them all. For operations there are 64 places: each waits for an answer of BlueZ, and the system bus lets one connection wait for 128 at once by its default. What it does not take all the same is told as `Busy`, and only a BlueZ that is not there as `BluezAway`.

Snapshot `fast_pair` state includes the public model ID, extension state, `controls_available` for live policy-enabled controls, and `authenticated_controls` for Audio Switch commands requiring credentials. Capability flags indicate which operations are currently valid. Fast Pair support does not imply that either optional extension is present. Documented multipoint-switch notifications are decoded and logged with direction/reason, and exposed as `fast_pair.last_switch`. Shelllist can explain a reported move to another device. **Full advertisement-driven Audio Switch seeker policy is not implemented**: capability queries are answered with authenticated version zero when credentials are available (otherwise the specified no-response/unsupported behavior applies). `audio_switch_seeker_supported` is false; enabling Provider multipoint does not claim otherwise.

The implementation follows Google's public [Fast Pair BLE Device](https://developers.google.com/nearby/fast-pair/specifications/bledevice#message_stream_PSM), [Message Stream](https://developers.google.com/nearby/fast-pair/specifications/extensions/messagestream), [Audio Switch](https://developers.google.com/nearby/fast-pair/specifications/extensions/sass), [Hearable Controls](https://developers.google.com/nearby/fast-pair/specifications/extensions/hearablecontrols), and [message authentication](https://developers.google.com/nearby/fast-pair/specifications/extensions/mac) specifications. It does not fetch Google model metadata, synchronize account keys with a Google account, or implement the encrypted-advertisement-driven Fast Pair initial/subsequent pairing flows. Onboarding uses traditional BlueZ pairing followed by Google's documented retroactive procedure, not a claim of complete Fast Pair seeker support. Open-source Fast Pair seeker examples for the PSM characteristic were not available during implementation; the socket layer follows [BlueR's official BLE L2CAP client](https://github.com/bluez/bluer/blob/master/bluer/examples/l2cap_client.rs) and Google's Apache-licensed [Nearby BLE L2CAP implementation](https://github.com/google/nearby/tree/main/internal/platform/implementation/apple/Mediums/BLE) patterns.

Operations on devices, searches and files have opaque request IDs, and after the answer that they are begun come their states, to the end. A reader that is too slow hears how many states it missed and then has the whole one. A pairing that is given up ends with BlueZ's `CancelPairing`, and its device is free when BlueZ has answered, or after five seconds. A refusal is one of the words in `bt_api::refusals`; what has no word is in the journal beside a ticket, which the caller gets. If BlueZ is unavailable at startup or disappears later, the socket remains available, says `Seen::Away`, and the daemon builds or rebuilds its BlueZ session, monitors, Fast Pair provider, and pairing agent when BlueZ becomes available (and listens to it before it says so) instead of restarting and losing its connections. The application-specific BlueR pairing agent covers PIN input/display, passkey input/display, numeric confirmation, pairing authorization, service authorization, BlueZ cancellation, and a 60-second prompt timeout without requesting default-agent ownership from Blueman.

## Disconnect diagnostics

`DeviceState::last_disconnect` has a normalized `reason`, a bounded plain-text
`message`, and `observed_at_ms`. This is the last BlueZ
`Device1.Disconnected` report, not an inferred current failure. Remote termination
does not prove multipoint switching, low battery, or a specific remote action.
Reports trigger the existing debounced `Changed` stream. Only the current
BlueZ owner's signals for watched devices are accepted; diagnostics are bounded,
in-memory, cleared on removal/unpairing/adapter removal and backend recovery, and
never change reconnect policy. Older BlueZ versions that do not emit this signal
continue to work without a reason field.

## Connected-link signal readings

The unprivileged daemon polls the optional **`bt-rssi-helper`** system service
for already-connected devices. Only that small, separately confined service gets
**CAP_NET_ADMIN**. It sends Linux Bluetooth management **Get Connection
Information** (`0x0031`), never discovery, connection or mutation commands. The
session daemon has no direct management-socket fallback.

Polling runs every five seconds, with four concurrent calls maximum. BlueZ
enumeration has a separate four-second deadline; helper requests are bounded to
four seconds including authorization, with a two-second kernel deadline and a
five-second client deadline. Batches finish before the next poll, skipping missed
ticks rather than overlapping. Missing helper, authorization, transport and
unsupported-controller failures back off for thirty seconds and preserve cached
readings. Installation, helper restart or session authorization changes recover
without restarting bt-daemon. Snapshot requests never wait for hardware I/O.

The helper accepts only typed adapter/address reads, verifies that BlueZ reports
the target connected, and derives transport type itself. Polkit authenticates the
unique D-Bus caller; the default policy permits active local sessions only, with
no password prompts. It enforces global admission/concurrency and per-target rate
limits. It does not persist or return cached readings. Framework reuse is limited
to generic lifecycle support; the privileged executable, authorization policy and
Bluetooth protocol stay in this repository.

Installation of the user daemon alone grants no capabilities. See
[RSSI helper deployment and security](docs/rssi-helper.md) for the opt-in NixOS
module and non-Nix deployment requirements.

Fresh connected readings take priority; fresh discovery readings are the next
choice, then the most recent available cached sample. Failed reads never clear
or refresh the last successful number. Connected samples become non-live on read
failure, disconnect/removal/suspend, or after twelve seconds without a successful
read. The optional sampler retains samples in memory for up to five minutes;
the ordinary device snapshot cache remains the fallback (including its existing
connected-device retention). No RSSI is persisted across daemon/BlueZ restarts.

`rssi_kind` says what the number means:

- `Dbm`: discovery or connected LE RSSI. `signal_strength` retains the existing
  clamped -100..-40 dBm → 0..100 heuristic; it is not a calibrated link-quality
  percentage.
- `BrEdrRelative`: connected classic Bluetooth RSSI, in dB relative to the
  controller's golden receive-power range. Zero is a valid reading, not unknown
  or 100%. `signal_strength` is `None` because an absolute percentage cannot be
  inferred.

`signal_level` (1–3, `None` without RSSI) is a coarse bar quality for both units.
For `Dbm` it buckets `signal_strength` at 67/34%. For `BrEdrRelative`, at or
above the golden range is 3, down to 10 dB below it is 2, and weaker is 1. It is
a quality hint, not a percentage; Shelllist draws bars from it and labels
relative readings Good/Fair/Weak, keeping the dB value in the label.

An unavailable controller value (127) is never shown as a reading. Cached
fallback preserves the original units, and `signal_live` is false; lack of RSSI
never means that an otherwise connected device has disconnected.

See [hardware acceptance](docs/hardware-acceptance.md#connected-link-rssi) for the
remaining privileged/hardware checks.

## Operational logs

The daemon writes structured lifecycle, operation, transfer, subscription, and error-chain logs to stderr at `debug` level by default. The systemd user service captures them in the journal:

```sh
journalctl --user -u bt-daemon.service -f
RUST_LOG=bt_daemon=trace bt-daemon daemon
```

Request parameters, pairing PINs/passkeys, and the names and paths of files are not logged. Neither are the names and addresses of devices: a device is its opaque `device_key`, or a `peer-…` that stands for its address and means something else after the next start of the daemon. An address in an error of BlueZ, obexd or PipeWire is replaced in the same way. Errors at D-Bus, BlueZ, OBEX, Fast Pair, PipeWire, task, and client boundaries include their operation context and available error chain for later review.

## Sound

`bt-daemon probe-audio` prints what PipeWire has now. The daemon uses the native PipeWire API (not `wpctl` output parsing) to enumerate Bluetooth audio cards, active profiles, available A2DP/HSP/HFP/BAP/ASHA profiles, priorities, availability, codecs, endpoint state, and default-route status. Profile modes distinguish `LeAudio` and `HearingAid`. Codec labels use machine profile identifiers and active `api.bluez5.codec` properties, never translated descriptions. Every endpoint has an opaque key of its own, its kind, codec, state, and default status; the default comes first, and then by session priority and name. Internal component transport nodes are excluded from routable endpoints. Mutations validate current PipeWire object serials, and policy lookup includes the adapter so two controllers cannot target each other's devices. `GetAudio` exposes only daemon-issued device/profile/endpoint keys and sanitized metadata; `SetAudioProfile` resolves profile keys internally and switches profiles through PipeWire SPA parameters, while `SetAudioDefault` writes PipeWire default sink/source metadata using opaque endpoint keys. A persistent native PipeWire monitor subscribes to profile parameters and publishes debounced `AudioChanged` states when cards, nodes, profiles, states, or default routes change. Profile writes wait up to eight seconds for an observed active profile, not merely a synchronization reply; disconnects, removals, and errors fail the operation. A timeout is an uncertain write and must not be automatically replayed. Default-route writes confirm configured metadata separately from policy's effective route: the answer has `configured` and `effective`, so saving a preference is not presented as successful routing. A configured preference can succeed with `effective=false` after the deadline; WirePlumber still owns routing policy.

**File-transfer support boundary:** OBEX is implemented in `bt-daemon`, but **Shelllist does not support file transfers**: there is no send, approval, progress, or cancellation UI. Use Blueman or another transfer client. The incoming authorization agent is disabled by default so it cannot steal transfers and present invisible prompts. Set `BT_DAEMON_OBEX_INCOMING=1` only when something is there that watches `Files` and answers with `AnswerFile`. Outgoing transfers remain available on the socket.

If something else is being done with the device, a file that is sent waits for its turn. The caller is told so at once (`FileState::Waiting`), and can stop it; obexd hears nothing of it before its turn. When its connection ends, it is stopped too. One more incoming file than there may be is refused to the device, and is in the list of files as failed (`Busy`).

Object-push transfers use typed `org.bluez.obex` D-Bus calls. The daemon validates canonical outgoing files, creates/removes OPP sessions, and owns an incoming authorization agent for paired, unblocked devices. Incoming names are sanitized, collision-safe, and confined to the configured download directory. Both directions expose only opaque request/device IDs plus sanitized metadata, stream byte progress, and support cancellation.

Device identities are random opaque IDs persisted in a private, versioned state registry and shared by snapshots, pairing prompts, and operations. They survive daemon and machine restarts for identities resolved by BlueZ, until the device is removed; the same private registry retains non-secret icon and battery presentation state for known devices. Truly unknown, unpaired devices that rotate private addresses cannot be safely correlated and remain separate until BlueZ resolves them. Audio and OBEX hardware/restart coverage remain staged work.

## What is still JSON

`clippy.toml` closes the crate to more of it. Only the last two are dictated by somebody else.
The others are leftovers of our own, each with the job it goes with.

| What | Where | Goes with |
|---|---|---|
| The policies, and the state from before the last stop (`settings.json`, `known-device-policies.json`, `last-seen-state.json`) | `management.rs`, through `state.rs` | job 12, state into the store |
| The opaque keys of the devices, what is remembered of them, and which of them have an account key in the keyring or are known to have none (`known-devices.json`) | `identity/persistence.rs`, through `state.rs` | job 12, state into the store |
| The models that whoever runs the machine trusts (`/etc/bluetooth/fast-pair-models.json`) | `fast_pair/metadata.rs` | stays: a person writes it |
| The default endpoints in the metadata of PipeWire | `audio.rs` | stays: PipeWire has them so |

## Tests

No test touches the real radio, the real session bus or the real keyring: BlueZ, obexd and the
Secret Service are made up, on a private bus without activation (`tests/made_up`,
`src/keyring/made_up.rs`), and no switch of the machine is used when
`DBUS_SYSTEM_BUS_ADDRESS` is set.

| Where | What |
|---|---|
| `tests/socket/` | the real program over its socket: every method and stream with the types of `bt-api`, the refusals, a reader that hangs, a keyring that opens late, starts again or is opened by a person, cancellations at once, and a connection that ends during a pairing |
| `tests/in_process/` | how the daemon starts and stops as a library, and that nothing of it is left |
| `test_support/session_recovery.rs` | BlueZ that is away, comes late and is replaced |
| `tests/startup_signal.rs` | signals before the start and during the stop, and the unit |
