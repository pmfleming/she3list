# What the network daemon does on its socket

The messages are the crate [`nm-api`](../../../api/README.md) in `api/nm`. Its tables `wifi`, `network` and `operations` name every method and stream, and its own text says how to call, how operations end, how a person is asked for a secret, and where secrets travel. This document says what the daemon does for them. How a connection behaves is the same for all daemons: [the connection](../../../framework/contracts/socket-connection.md).

A parameter that breaks a rule is refused with `Invalid`, which names the field and the rule, before anything is done. Whatever NetworkManager says comes back as a [`Problem`](../../../api/nm/src/refusals.rs), and an operation that fails ends with the same `Problem` in a `Failure`. An answer that got lost does not say that nothing happened.

`NoNetworkManager` is said when nobody answered: NetworkManager does not run, was not started, or gave no answer in time. It is also said when NetworkManager answers that it is stopping. To a change of a property, as for `wifi.setEnabled` and `radio.setAirplaneMode`, a stopping NetworkManager answers only that it cannot authenticate it; the daemon then asks it for its devices, and only if that answer says that it is stopping or has gone is it `NoNetworkManager`. Waiting helps with all of these. When it did answer and said no, that is another thing: `NotAllowed`, `NotFound` for what is not there any more, or what the list of problems has. A no that is none of these is `Failed` with a `ticket`, and so is an answer that cannot be read: NetworkManager is there, and waiting would not help. What it said is in the journal under that ticket, as an error. `NotFound` can also come from a NetworkManager that does not have the method or the interface at all, because `UnknownMethod` and `UnknownInterface` are also its names for an object that has gone. The journal has a warning for these two. `UnknownObject` is only ever an object, and is an ordinary `NotFound` without a warning.

## Operations

`wifi.scan`, `wifi.connectTarget`, `wifi.qr.connect`, `wifi.band.set`, `network.statistics.watch`, `hotspot.start` and `vpn.connect` answer `Started` with a `request_id` at once. Their states follow under the number of the same call, to the end. They belong to the connection that began them: no other can watch, ask about or cancel them, and when it ends they are cancelled.

To stop watching does not end an operation. `operation.cancel` does, and the last state says what came of it. A call to NetworkManager that is under way cannot be interrupted, so the end can take a moment.

`operation.status` says to the connection that began an operation whether it is `Running` or `Finished`, for a connect with the last state. The end of a connect is kept for five minutes, in memory and for that connection only. It is `Unknown` after that, after the daemon has started again, and to everybody else. Of the other operations no end is kept. See [what a connect promises](../contracts/wifi-connect-recovery.md).

## What has ended already

A connection can end by itself in the moment before somebody ends it. `wifi.disconnect`, `vpn.disconnect` and `hotspot.stop` then say `Noop`, as they do when there was nothing to end. `network.deactivate` names one connection and has no such word: it refuses with `NotFound`, as it does a moment later.

## Scan scheduling

NetworkManager limits how often it scans, so the daemon owns one scheduler per Wi-Fi device rather than letting each caller ask independently:

- `wifi.scan` and refreshes of the cache share one scan per device. Who comes while one runs waits for its results.
- Before a scan the daemon waits out NetworkManager's interval, measured from whichever is more recent: the device's `LastScan` (CLOCK_BOOTTIME) or the daemon's own previous request for that device. A scan is complete when `LastScan` is at least as late as the request, so an unrelated scan during the wait cannot falsely complete it.
- A rejection that passes, such as `Scanning not allowed immediately following previous scan` or `Device.NotAllowed`, is tried again within the time of the caller. Any other, such as a missing permission, fails immediately.
- A scan that cannot run in the time of the caller ends with `Failed` if the call was `strict`: with `WifiUnavailable` when NetworkManager turned it down all that time because the Wi-Fi device was not ready, and with `TimedOut` otherwise. Without `strict` its states carry a `warning`, and it completes with the access points that NetworkManager knows.
- Cancelling is looked at while waiting for the interval and for the scheduler. To cancel one scan does not cancel those that joined it: they take the scheduler again within their own time.

The interval, retry delay and poll granularity are values of the build, in [`config/timeouts.conf`](../config/timeouts.conf).

`Scanning` is followed by one end: `Complete` with all networks and their `snapshot`, `Failed` or `Cancelled`.

## Networks and their cache

The shell owns the wish to scan or refresh. Refresh while the Wi-Fi page is open, not with a timer of its own. On opening it, call `wifi.networks` with `cached` and `refresh_cache`: it answers at once and warms a cache that is missing or old. A fresh cache needs no scan. For a refresh that a person asked for, call `wifi.scan` with `cache`; do not ask for both on the same action. Refreshes of the cache at the same time are one, and run in the daemon.

Each answer has a `snapshot`: where it is from (`cache`, `network-manager` or `scan`), when, its age, whether it is old, whether a scan runs, and whether a refresh was asked for. The end of a scan has the same, so nobody has to guess how fresh a list is from the time of the call.

The stream `wifi.networks` reads the access points that NetworkManager knows, and never asks for a scan or a refresh. Its first state is `Unavailable` or a delta with `initial`, which has every visible network in `added` and replaces what the caller had. Later deltas have whole entries in `added`, `removed` and `changed`, named by their `key`, and say on which revision of which epoch they stand. That always fits: after something was missed, and when the revisions of an epoch are used up, the stream begins again with `initial`. A change of nothing but the age is not told. The lists of `wifi.networks` and of a scan have no place in this chain.

A network is an exact SSID, a class of security and an interface, so an open and a secured network of the same name, or two adapters, never share a profile or the state of an operation. `security_class` comes from the flags of the access points and not from a label. A sign-in page is a state of the connection and no security: show it for the active network while the connectivity is `portal`.

## Wi-Fi status

`wifi.status` and its stream are [the same observation](../contracts/wifi-status-observation.md). The status has the whole active link:

- `ip4` and `ip6` with every address, `gateway`, DNS servers, `domains`, `searches`, `routes` and the DHCP lease, and for IPv4 also the first address by itself. A default route supplies `gateway` when NetworkManager does not set it.
- `link` with the state of the device and its typed reason, the state of the active connection, and whether it is the primary one and has the default routes.
- `device_path` beside `device_iface`, to address the device, for example for its statistics.
- the radios for Wi-Fi and mobile data, in software and hardware, and airplane mode.

A reason is a `TypedReason`: the number of NetworkManager, a lasting name and a category. Branch on the category and show the name. A number that the daemon does not know is named `unknown` and keeps its number, so a newer NetworkManager cannot silence anything.

## All connections

`network.inventory` has the devices, saved profiles and active connections of every type in one look: Ethernet, VPN, WireGuard, mobile, Bluetooth and virtual ones. `network.devices`, `network.connections` and `network.status` are its parts, the last one with the state of NetworkManager as a whole, the radios, the connectivity and the primary connection.

`network.activateProfile` needs `uuid` or `path`. `device` is a path or the name of an interface; without it the first device that fits the profile is taken. `network.deactivate` needs `path` or `uuid`. Neither is `Invalid`, and one that is not there is `NotFound`.

The stream `network.inventory` tells the whole inventory when it differs. Nothing is asked of NetworkManager for it while nobody watches. Like all continuous streams it is driven by NetworkManager's signals: one loop hears them, takes those that come close together as one, reads each thing once, and tells everybody who watches. Nothing polls per watcher.

## Transfer of a device

NetworkManager counts bytes only while it is asked to, so `network.statistics.watch` is an operation and no stream for everybody. `device` is a path or a name, by default the first device. `interval_ms` is from 200 to 60000, by default 1000.

Each `Sampled` has the bytes and the rates since the one before. The rates are absent in the first sample and after the counters began anew: show "—" and no negative rate.

The daemon sets the rate of NetworkManager when the first one watches a device, and takes it away when the last one stops. Who watches at the same time shares the device at the fastest rate that was asked for, and ending one does not end the others. An operation ends by being cancelled, or with its connection.

## VPN

VPN and WireGuard profiles are ordinary connections, so `network.connections` has them and `network.activateProfile` can start them. `vpn.*` adds what a page for VPNs needs.

- `vpn.list`: with each profile the name of its plugin, which is taken from the profile, so a plugin that was just installed needs no change here. `requires_secrets` and `secret_names` come from the flags of the profile and not from a list, so that it can be said before whether connecting will ask, and for what.
- `vpn.status`: of each active one the state of the plugin, its `banner`, the reason, since when, its devices and the connection that it runs over. WireGuard has no plugin: `vpn_state` is absent and the state of the connection counts.
- `vpn.connect`: waits until the plugin has come to an end. It fails with `SecretRequired` when the plugin needs secrets, `WrongPassword` when the login was turned away, and `NotActivated` otherwise, with the reason of NetworkManager. A disconnect that the person asked for is no failure. To cancel takes the connection back, also one that came up at the same moment. `timeout` is from 1 to 300 seconds, by default 45.
- `vpn.disconnect`: with neither `uuid` nor `path` it means the only active one. When more are active it ends none of them, and is refused as `Invalid`, with the field `uuid` and the rule `Missing`. `Noop` says that nothing was connected.

To import the files of OpenVPN and WireGuard is not implemented; make profiles with the tools of NetworkManager.

## Hotspot

`hotspot.capabilities` always answers, also when none can be started, and says why not: no Wi-Fi device, one that cannot do it, Wi-Fi is off, or the device is busy. `recommended_device` is the first device that can and is not in use.

`hotspot.start` needs nothing:

- `security` is WPA2-Personal or WPA3-Personal. There is no weaker one to fall back to.
- without a `passphrase` the daemon makes one from the random numbers of the kernel, in letters that are not mistaken for each other. It is never logged.
- without an `ssid` the name is made from that of the host.
- a `band` that the device does not have, and a `device` that cannot be an access point, are refused before anything is made.

The profile is volatile, with IPv4 `shared` and IPv6 `ignore`, so the passphrase never reaches the files of NetworkManager. The end `Started` has the passphrase and a code for other devices to join, and goes only to the connection that began it. NetworkManager does not give the secret of a running profile back, so `hotspot.status` has neither: the daemon does not invent them.

When it is cancelled or fails, the profile is deactivated and deleted, and a hotspot that came up at the same moment is stopped: a cancelled start never leaves a radio sending by itself. Whoever cancelled hears nothing more of it, so when NetworkManager does not let the connection or the profile go, the journal has a warning.

`hotspot.stop` ends the hotspot and takes its profile away, with the passphrase in it. When the profile is still there because NetworkManager did not let it go, that is refused with the reason, and not told as `Stopped` or `Noop`. The daemon remembers that profile, and one that a cancelled or failed start left, as long as it and NetworkManager run. It remembers at most 32 of them. When one more is left, it forgets those that have gone by then, and when all 32 are still there, the oldest: that one stays until NetworkManager ends, and the journal has a warning with its path. When no hotspot is active, the next `hotspot.stop` tries to take it away again: it is refused in the same way while the profile is still there, and says `Noop` once it has gone or somebody has saved it. Otherwise it says `Noop` when there was no hotspot, or when it had ended by itself, also while the daemon was reading what it is. When NetworkManager does not let the daemon read whether there is one, `hotspot.status` and `hotspot.stop` are refused with the reason, and do not say that there is none. Only a hotspot whose profile is volatile loses it, whoever made it: NetworkManager keeps such a profile in memory and takes it away itself when its connection ends. `hotspot.start` makes every one volatile, and NetworkManager takes that mark away when somebody saves the profile. A hotspot that a person saved is ended and stays saved, and the answer is `Stopped` as well. What is no hotspot by its own profile is left alone, whatever the device was a moment before.

## Health

`network.health` has what happens to devices, connections and VPNs, with the reason that NetworkManager gives only at that moment. The daemon shows nothing: the shell decides.

Each change has its state and the one before, in the words of its subject, the reason, what kind of step it was, how serious, and who it is about. `user_requested` tells a disconnect that was asked for from a failure. A reason `unknown` in an ordinary activation is no failure. `message` and `suggested_actions` are there only when `notification_recommended` is set.

When NetworkManager tells both of a device that failed and of its connection within three seconds, both are told, and only the one about the device recommends a notification. A failure of a connect that this connection began recommends none, because its operation says so already.

Nothing is asked of NetworkManager for this while nobody watches.

## Sign-in pages

`network.connectivity` has what is needed to act on it: the address that NetworkManager itself asks, whether it checks at all, and the connection that the answer is about. A state `unknown` with `check_available: false` means "not measured" and not "no connection".

Whether a page is to be opened, and by whom, is in [portal intents](portal-intents.md).

## Connect

`wifi.connectTarget` takes the `key` of a network as the list has it, or a `target` with an exact SSID and perhaps an access point. Every state has the target with the key, the exact bytes of the SSID and what is known of the device and the access point, and a `phase` while it runs. Show those; there is no sentence to take apart.

With a key the daemon may try the best access point and one other of the same SSID, security and interface, rather in another band, then by strength. It does so only after an address that did not come, an access point that went away, an activation that failed or took too long. A wrong password, a missing permission, a wrong parameter and cancelling end the connect. A target that names an access point stays with it. A state then has the candidate (`attempt`, `total`, BSSID, band, channel, strength) and why the one before failed, and the result has each attempt and `fallback_used`.

The steps are `AlreadyActive → SavedProfile → CreateProfile → Rescan → Verify`. One scan is allowed for a network that is not seen. A profile that the connect made is deleted when it fails. What counts as connected is the active connection that NetworkManager named, so an older connection that comes back is recognised as a failure at once. The SSID has to be exact; BSSID and access point are wishes that are logged, because NetworkManager may roam.

A connect has one of four ends: `Connected`, `Failed`, `Cancelled` and `Lost`. `Lost` is one whose NetworkManager went away or began anew. Nobody cancelled it, and the daemon does not know what became of it: read how things are now, and ask the person before you connect again. A cancellation, the time limit and the loss of NetworkManager each ask a connect to end, and the first of them that the daemon notices gives it its end. So one that a person cancelled just before stays `Cancelled`, and `timed_out` is set only when the time limit was the first. A wrong password that was found on the way is remembered when the connect failed or was cancelled, and not when it was lost; the same one for the same network is refused with `RetryLater` for a while.

Cancelling wakes what waits and asks NetworkManager to end the activation. Before that the daemon reads the profile of the active connection, and only if its SSID is exactly that of the cancelled connect does it end this one object. If NetworkManager has brought another connection back in the meantime, nothing is ended.

`remember: false` makes a volatile profile that does not connect by itself, beside a saved one that is not touched. To forget a network is how a saved one goes away.

More: [the life of a connect](wifi-operation-lifecycle.md), [connecting by hand](manual-wifi-activation.md).

## Band

`wifi.band.status` has the band that is used, the one that is chosen in the profile, and those in which the same SSID is seen on this interface. `wifi.band.set` refuses one that is not there with `NoSuchBand` before it changes anything. It then changes the profile only if nobody else did, connects it again, and looks at the band. If that fails or is cancelled, it takes back only the band, in the settings as they are then, and keeps passwords and other changes. When the band was changed by someone else, or going back failed, a person has to act. If another profile is active by then, it is left alone.

## Saved profiles

`wifi.profile.operation` with `Details` has everything that can be edited, and with `Update` writes it back. The password is not in `Details`; `RevealSecret` has it. Of a certificate it says the address (`file://` or `pkcs11:`), and of one that is stored in the profile only its size.

`Update` has the plain fields and, in `advanced`, others that may each be absent:

- absent leaves what is saved. An empty text or list takes a restriction away, `mtu: 0` is the automatic one, `channel: 0` no channel, and the band `auto` neither band nor channel. `cloned_mac_address` comes before `mac_address_policy`.
- `mode` has no ad-hoc, which has no security of today, and `eap` only the methods that NetworkManager knows.
- secrets of a company network travel in `secrets`, never in `advanced.enterprise`. `password` sets the first secret of the profile.

With `expected_version`, the `version` of `Details`, an update is refused with `Changed` if the profile was changed since. Without it the last one wins. The version is made of the saved settings, without the time of the last connection, which NetworkManager writes by itself, and never of a secret.

`casting_enabled`, also as `SetCasting`, sets the mDNS of the profile and the firewall of the system service `nm-cast-policy`. On is resolving only, and lets discovery and casting through. Off blocks mDNS, SSDP and the ports of receivers on that interface, also for connections that stand. A profile that says nothing counts as off, and connecting writes that down instead of taking the default of the system. An inactive profile has the change with its next activation; an active one at once, by changing only its mDNS and the firewall. When that is missing or fails, the answer is `SavedNotApplied`: the profile has the change and the connection has not. See [casting](mdns-discovery.md).

`Forget` with a `request_id` of the caller cancels connects to this network, waits for them, finds every saved profile with exactly this SSID, turns their automatic connecting off, disconnects an active one, waits until that is done, and deletes them. Its answer says what of that happened, and with what it did not. It does not take back what a hotel has allowed this device: `portal_session_reset` is false. The log has the `request_id` at every step.

`SetRemember` is [keeping a profile or not](profile-retention.md).

## Codes of a network

The camera belongs to the shell, and nothing outside the shell connects from a code through the daemon. `wifi.qr.parse` looks at what it read: the SSID, the security, whether it is hidden and whether there is a password. It takes the escapes of the format, and the quotes of older codes of NetworkManager around values in hexadecimal digits. Refused are:

- a text that does not begin with `WIFI:` or has no SSID, or one that is too long;
- a password for WPA that is not 8 to 63 characters or 64 hexadecimal digits, and a WEP key of a wrong length;
- an open network with a password, and a secured one without;
- a company network, which needs more than a code has;
- an escape without a character, and a field without a name.

**The text of a code is never logged and is in no refusal.** `parse` says that there is a password and not which, and a refusal names the field. The log has the SSID, the security and whether there was a password.

`wifi.qr.connect` looks in the same way, and then is an ordinary connect. `wifi.qr.render` makes the picture of a code, in memory; its answer has the password.

## Secrets

The daemon is NetworkManager's agent for secrets on the system bus, at `/org/freedesktop/NetworkManager/SecretAgent`, and asks those who watch `wifi.secret` at that moment. Only who was asked may answer. What each message means, and that no prompt has an owner, is in [the crate](../../../api/nm/src/lib.rs).

**What an answer means.** An answer has to have every value that the prompt names and the profile does not have yet. `password` stands for the one that the prompt calls `primary_secret_key`, and a value that is empty is none: with both, the password fills it. A value that is there counts before the password. An answer that is still empty after that, or has only some of the values, is refused with `NotDelivered::Incomplete`, and the prompt stays open for everyone. To say no is `cancel: true`. `Accepted` says that the daemon has it. `Delivered` says that NetworkManager was given it, and not that it was right: that is said only by the connection. `Persistence` says whether NetworkManager wrote it to disk. A confirmation that failed can also mean that nobody knows. Everyone who was asked gets one event that closes the prompt, `Delivered` or `Cancelled`: also when somebody else said no, and when NetworkManager had no place for what was answered.

**Saving.** NetworkManager is the only one that keeps secrets; the daemon keeps none, and never looks into, unlocks or writes the keyring. A prompt with `save_required` belongs to a profile whose secret NetworkManager keeps: an answer with `save: false` is refused with `NotDelivered::SaveRequired` and the prompt stays open, because NetworkManager could save it all the same. Connect with `remember: false` for a single use. A profile that leaves its secrets to an agent, or only some of them, has to be moved first (`MigrationRequired`). A secret that the profile says is not to be saved is not saved, whatever the answer says. The [gates of the migration](networkmanager-credential-migration.md) stand before the use on a real system.

The confirmation waits until the activation stands, looks again at the owner, policy, permissions and secrets, and then asks NetworkManager to write the profile, unchanged, and only if nobody has changed it. Nothing is changed and no secret is asked for while NetworkManager waits for its answer. At most eight confirmations wait; one that is cancelled, runs out of time or has no place never counts as saved.

What NetworkManager wants an agent to save is turned down. The value is kept for one use by the same profile, until the time for a secret is over, for at most 32 profiles, and is gone when it is turned down, cancelled, deleted or NetworkManager starts anew. What NetworkManager wants deleted ends such work, and deletes nothing in the keyring.

**What is asked.** The names come from NetworkManager's setting and hints: for its own settings those of its schema (`psk`, `wep-key0` to `3`, `leap-password`; `password`, `private-key-password`, `pin`; `wps-pin` for Wi-Fi Direct; `password` and `pin` for mobile data). For `vpn` and `wireguard` the names belong to the plugin and are taken as they come, without NetworkManager's prefixes (`vpn.secrets.`, `peers.<public-key>.`), so a plugin with its own secrets needs no change here. The daemon registers for these hints, and without them where an older NetworkManager refuses. `flag_details` says whether the person asked for it and whether what was there was wrong.

**Time.** `timeout_ms` is what is left. For a connect of this daemon that is the time of the activation less 15 seconds for the login, so do not take a fixed time for a form. An answer after that has `accepted: false`. `Cancelled` with `activation-finished` closes the form and says nothing of the connect. A form that was cancelled makes the connect `Cancelled`; one that ran out of time makes it fail with `TimedOut`, and no other access point is tried; without anybody to ask it is `SecretUnavailable`.

## Services on the local network

`discovery.services` lets systemd-resolved look: the daemon opens no port for mDNS and has no engine of its own. Without `name` it lists the services of a type, with it it resolves one. The domain is `local`. `interface_index` is every link if absent. NetworkManager has no part in it: without it the answer is the same, and without systemd-resolved it is the refusal `NoResolver`.

The result has the interface, priority, weight, port, addresses and the TXT records. `raw_hex` of a record is what was sent; `key` and `value` are there as well if it is text. A device on the network says what it likes, so there is an end to what is taken: 8 places (SRV) and 4096 bytes of text for one service, and for a list no more than an answer over the socket can carry. What is beyond that is left out, and `warnings` of the answer says so. It is one look on demand, and no protocol of Google Cast or others. See [casting](mdns-discovery.md).

## Commands

They print plain text for people. With the daemon they go through its socket, and without it, or with `--direct` or `NM_DAEMON_DIRECT=1`, they do the same work themselves. `debug` never goes through it, except `debug logs`, which asks for its log.

```text
nm-daemon wifi status | saved | disconnect
nm-daemon wifi networks [--cached] [--refresh-cache] [--refresh-timeout <seconds>]
nm-daemon wifi scan [--cache] [--quiet] [--strict] [--timeout <seconds>] [--ifname <iface>] [--ssid <ssid>...]
nm-daemon wifi connect <ssid> [--password-stdin] [--bssid <bssid>] [--hidden] [--key-mgmt <hint>] [--wep-key-type key|phrase]
nm-daemon wifi profile delete|share <path>
nm-daemon wifi profile autoconnect|casting|mac-randomization|send-hostname <path> true|false
nm-daemon network connectivity | status | devices | connections | inventory
nm-daemon network activate --uuid <uuid> | --path <path> [--device <iface-or-path>]
nm-daemon network deactivate --path <active-path> | --uuid <uuid>
nm-daemon hotspot capabilities | status | stop
nm-daemon hotspot start [--ssid <ssid>] [--passphrase-stdin] [--security wpa-psk|sae] [--band auto|2.4|5|6] [--channel <n>] [--hidden] [--device <iface-or-path>]
nm-daemon vpn list | status
nm-daemon vpn connect --uuid <uuid> | --path <path> [--timeout <seconds>]
nm-daemon vpn disconnect [--uuid <uuid>] [--path <path>]
nm-daemon debug diagnose
nm-daemon debug logs [--since <minutes>] [--level <level>] [--grep <text>] [--limit <n>] [--follow]
```

A secret comes on stdin and never as an argument. Company networks, fixed IP settings, and everything else of a profile that is not in this list are reached over the socket.
