# Architecture

`nm-daemon` has one application model with two doors: the socket, and the command line, which asks the daemon over the socket or does the work itself when there is none. The doors turn messages into work and results into messages; they do not own NetworkManager workflows or cache policy.

```text
Commands ────────┐
                 ├─> Application services ─> NetworkManager D-Bus
Socket handlers ─┘           │               NM-owned credential storage
                             │               systemd-resolved D-Bus
                             │               diagnostic nmcli adapter
                             │               kernel nl80211 telemetry
                             └──────────────> cache repositories

Tokio socket of the framework ─> shared runtime ─> bounded blocking lanes, cancellation, watches
```

## Application boundary

`src/application.rs` is the canonical entry point for frontend operations:

- status and NetworkManager connectivity;
- visible networks, cache selection, and model enrichment;
- scan validation, execution, cache writes, freshness metadata, and typed scan events;
- connect requests and typed state-machine/target events;
- active-profile band discovery and transactional band selection;
- disconnect;
- saved-profile listing and profile mutations;
- on-demand local DNS-SD browsing and resolution through systemd-resolved.

`src/forget.rs` owns the complete disconnect-and-forget vertical slice: in-flight connect cancellation, exact-SSID profile resolution, deactivation confirmation, profile mutation, cache refresh, result construction, and audit persistence.

`src/api.rs` implements the traits `Handler` of the tables of `nm-api`, one function for each method and stream, and the `src/daemon_*.rs` files are the operations behind them. `src/command_line.rs` is the command line: each command names a method, its parameters and the same service for the case without a daemon, and `src/text.rs` prints the result for a person.

Application calls return the types of `nm-api`. Connect states have typed state-machine phases and a target identity containing the original network key, exact SSID bytes, and available interface/device/AP identifiers; presentation code never has to classify progress messages.

## Connection state machine

`src/connect.rs` represents one attempt as explicit transitions:

```text
AlreadyActive
├─ active ------------------------------------------> Done
└─ SavedProfile
   ├─ activated ------------------------------------> Verify
   └─ CreateProfile
      ├─ activated ---------------------------------> Verify
      ├─ not found once -> Rescan -> SavedProfile
      └─ unsupported or failed ---------------------> Error
```

Saved-profile activation delegates credential acquisition to NetworkManager; agent ownership never triggers a pre-activation GetSecrets probe or password replacement. `src/activation.rs` correlates native activation lifetimes with SecretAgent calls by NM owner/profile UUID, preassigning fresh UUIDs to new/volatile profiles. Credential entry shares the original activation deadline with a 15-second authentication reserve; scope retirement fences late submissions, preserves distinct cancellation/expiry/unavailable outcomes, and suppresses credential-timeout AP retries. See [manual-wifi-activation.md](manual-wifi-activation.md).

A successful saved-profile activation or newly created profile enters `Verify`. A missing visible target may trigger one targeted `Rescan` before retrying the D-Bus states. There is no subprocess connection fallback. Failed profiles created during an attempt are cleaned up from one failure path.

Verification requires the selected device to report activation and the exact SSID bytes to match. BSSID and NetworkManager AP object paths remain activation-selection hints because roaming or AP object replacement can legitimately change them during activation. The state machine records `already-active` or `dbus`, updates cache/history on completion, and checks cancellation between transitions and while waiting for activation.

## Transactional Wi-Fi band selection

`wifi.band.status` resolves an active saved profile to its exact Wi-Fi device and reports the current AP band, selected profile constraint, and visible bands for the same exact SSID/interface. `wifi.band.set` runs on the bounded cancellable worker lane. It rejects unavailable bands before mutation, version-fences the public band edit, reactivates the exact profile and verifies the resulting band. Failure/cancellation compensates only the band field on the current profile and requests recovery activation only if another profile has not taken over. A conflicting band change or failed recovery is reported for manual recovery. Whole-profile checkpoints are deliberately not replayed: they could restore obsolete passwords, ACLs or IP settings over unrelated edits.

## Domain model

Internally, states that must be mutually exclusive are enums rather than boolean or string combinations:

- `ConnectionReadiness`: `Ready`, `NeedsPassword`, `NeedsEnterpriseCredentials`, or `Unsupported`;
- typed security, authentication, prompt, connection-engine, and failure-reason enums;
- validated newtypes for SSIDs, BSSIDs, interface names, and NetworkManager object paths.

An SSID owns its exact bytes and display form, so an empty byte vector is not a second input channel. These types are those of the messages, in `api/nm`, and a caller gets the same enums.

## Typed errors

Failures cross internal boundaries as `DomainError`. Each error carries:

- a stable `ErrorCode`;
- the `ErrorOperation` being performed;
- a source category such as validation, D-Bus, I/O, subprocess, NetworkManager, cancellation, serialization, or internal;
- structured details and an optional source error;
- where the caller has a say in it, the refusal or the rule of a field.

Validation, zbus, I/O, serialization, NetworkManager, and command failures are converted where they occur, and never by classifying rendered messages. `src/error.rs` is the one place that turns such an error into what a caller gets: a [`Problem`](../../../api/nm/src/refusals.rs), `Invalid` with the field and the rule, or a ticket. What the error says in words stays in the log, under that ticket.

## Names of methods and streams

The tables in `api/nm/src/wifi.rs`, `network.rs` and `operations.rs` declare each method and stream once, with its types, its policy and an example. A handler that is missing does not compile, and the crate checks that no type carries free JSON. There is no second list to keep up to date.

## Cache and state repositories

`src/cache/storage.rs` owns filesystem mechanics; `src/cache/merge.rs` owns network-domain merging; `src/cache.rs` defines cache records and application-facing operations.

Repository guarantees include:

- private directories/files, no-follow symlink rejection, regular-file checks, and bounded cache reads;
- per-repository advisory file locking around write transactions and read-modify-write operations;
- unique temporary files followed by atomic rename for JSON records;
- explicit `Missing`, `Stale`, `Corrupt`, and `Available` read states;
- frontend snapshot metadata carrying source, original update time, age, policy staleness, scan state, and refresh intent;
- status-only cache mutations preserve the original scan timestamp, so a connection-state update cannot make old AP scan data appear fresh;
- serialized append/rotation for connection history.

Runtime scan/status data lives under `$XDG_RUNTIME_DIR/nm-daemon` (with a per-user temporary fallback). Persistent connection history lives under `$XDG_STATE_HOME/nm-daemon`, or `~/.local/state/nm-daemon`. `connects.jsonl` rotates at 512 KiB and keeps three older generations.

## Local discovery boundary

`src/discovery.rs` validates local DNS-SD queries and calls `org.freedesktop.resolve1.Manager.ResolveRecord` for DNS-SD PTR enumeration, followed by `ResolveService` for each instance, over the existing system-bus connection. systemd-resolved remains the sole mDNS packet engine; `nm-daemon` only converts PTR, SRV, address, and TXT results into a frontend-safe typed snapshot. The domain is fixed to `local`, arbitrary TXT bytes are preserved as hexadecimal data, and no discovery result is treated as trusted input. Saved Wi-Fi profiles use NetworkManager's `connection.mdns` as the single default-off Cast preference; enabled uses resolve-only mode without advertising the local hostname. `src/cast_policy/` implements the separate privileged `nm-cast-policy` system companion: a no-argument system D-Bus reconciliation method reads saved/applied NM policy and atomically updates its own nftables table, blocking mDNS/SSDP and supported Cast TCP ports on disabled Wi-Fi interfaces, including established flows. Dispatcher hooks, NM signals and expiring permission leases cover lifecycle changes. The user daemon synchronously reconciles before/after mDNS-only live reapply and surfaces partial failures. The companion does not implement Cast control commands or modify browser caches. See [installation and limitations](mdns-discovery.md).

## External command boundary

All subprocess execution goes through the injectable `CommandRunner` in `src/command.rs`. Requests specify the operation and timeout, capture stdout/stderr, preserve exit status, and honor cancellation by terminating the child. No remaining command accepts secrets in argv.

The typed `Nmcli` adapter is query-only. Its shared device parser supplies both status enrichment and diagnosis, rather than each caller interpreting command text. Connections use NetworkManager D-Bus exclusively.

The shared `Nm` instance also retains the fixed NetworkManager root and Settings proxies. Object-specific device, AP, active-connection, and saved-connection proxies remain short-lived because their paths change with NetworkManager state.

Directional transmit and receive link rates bypass the command gateway. `src/nl80211.rs` queries the kernel's `nl80211` generic-netlink family for associated-station information and converts its typed bitrate attributes into Mbps. Failure remains best-effort and does not prevent status responses.

`nmcli` remains a diagnostic and best-effort status-enrichment escape hatch, not a mutation or connection engine.

## Daemon runtime

The process uses Tokio for the socket, the operations, what watches NetworkManager, and shutdown. The daemon creates one shared blocking `Nm` instance and therefore one NetworkManager system-bus connection. Keeping this domain boundary blocking is deliberate: NetworkManager workflows already provide cancellation and rollback semantics, while Tokio prevents them from blocking frontend transport work.

`DaemonRuntime` owns task registration, cancellation, admission policy, and orchestration. `src/daemon_runtime/lanes.rs` owns bounded blocking execution without depending on NetworkManager or watches; jobs capture their domain context at admission. `src/daemon_runtime/operations.rs` keeps the operations and the last state of each, and `src/daemon_runtime/shared.rs` what is read once for all who watch.

Together these provide:

- a bounded Tokio long-work queue for cancellable scan/connect/band-selection jobs;
- separate bounded Tokio read and serialized fast queues for read-only calls, mutations, shared refreshes, and target-guarded activation aborts;
- fixed concurrency semaphores for both lanes, with admitted jobs executed by `spawn_blocking` and panic containment around every job;
- cancellable scan/connect task registrations;
- coalesced status/connectivity refreshes shared by all who watch;
- coalesced background cache refreshes.

The socket belongs to the framework: its order, its limits, and that an operation is told under the number of the call that began it. An operation belongs to the connection that began it: no other can watch, ask about or cancel it, and when the connection ends, `release` cancels what is left. Continuous streams are signal-driven, not one polling task per watch. Each refresh is computed once for everybody who watches, and duplicate invalidations are coalesced without losing the final change. `operation.cancel` marks a task, wakes activation waits, and queues a best-effort activation abort for connect cancellation. The task registration retains the requested SSID bytes; the abort resolves the current active-connection object and its profile, deactivates that captured object path only when the profile still matches those bytes, and otherwise returns a no-op. This closes the race where a failed target hands control back to NetworkManager and a late cancel could otherwise disconnect the healthy profile NetworkManager restored.

SIGINT and SIGTERM follow a bounded shutdown path: the socket closes, task cancellation flags are set, NetworkManager waiters are woken, watches end, queue dispatchers stop, and admitted blocking jobs receive a fixed interval to finish. Queued work is rejected or discarded rather than extending shutdown indefinitely.

## SecretAgent and NetworkManager storage

The daemon registers one NetworkManager SecretAgent and keeps pending requests in one registry keyed consistently by request id and connection/setting key. A registration guard removes pending entries when a request completes, is cancelled, times out, or unwinds; poisoned mutexes are recovered rather than terminating the daemon.

`src/nm/settings/profile_secrets.rs` owns saved-profile secret classification, reveal, validation, and replacement so general NetworkManager settings parsing does not duplicate security-specific rules. `wifi.secret.provide` accepts requested named values or explicit cancellation and reports whether the daemon received the response; a separate `Delivered` follows GetSecrets reply dispatch, not successful activation. Secret prompts go only to connections that already watch `wifi.secret`, and the pending registry accepts a response only from one of those. With `save: true`, its immediate `persistence_status` is `Pending`; a later `Persistence` says whether it was stored (confirmation failure can mean unknown durability). Advanced saved-profile reveal/update uses the same named-secret model: WPA/WEP/LEAP values live in `802-11-wireless-security`, while enterprise password/private-key-password/PIN values correctly live in `802-1x`; `password` stands for the profile's primary secret. The generic agent also recognizes NetworkManager 1.60's `wifi-p2p.wps-pin`, independently of nm-daemon's infrastructure-Wi-Fi operation surface.

Normal networking never accesses Secret Service. `daemon_secret/session.rs` retains a bounded, expiring, owner/path/UUID-scoped one-shot handoff for agent-owned passwords supplied by NM; SaveSecrets rejects every durable agent-save acknowledgement, including opaque values; NM retains its own system-owned credentials. `daemon_secret/persistence.rs` serializes bounded, cancellable confirmation work after reply dispatch. `daemon_secret/storage.rs` also waits for the captured activation to become ACTIVATED, verifies current policy/permissions/secrets, and performs a version-fenced empty Update2 TO_DISK. It neither recursively requests secrets while NM awaits the callback nor treats dispatch, activation or Unsaved=false as disk-write acknowledgement.

System-owned native replies cannot opt out of NM persistence: `save: false` is refused without consuming the prompt. One-time use must start a separate volatile connection. NOT_SAVED fields remain transient; agent-owned saving requires explicit migration, and mixed ownership fails closed. DeleteSecrets cancels pending work/handoff without touching legacy keyring items or recursively changing NM. Expiry tells `Cancelled` with the reason `Expired`; late replies get `Unavailable`.

Capabilities name NetworkManager as the provider of the storage. Unattended reconnection depends on verified NM keyfiles, not unlocking the login keyring. GNOME Keyring for unrelated applications and login/sudo authentication remain untouched. The user chose explicit legacy disposal without import. Implementation is complete for that scope; coordinated deployment, fresh password entry and hardware acceptance remain separate [rollout gates](networkmanager-credential-migration.md).

## Tests and contract ownership

The types of `api/nm` are the contract, and the compiler holds both ends to it. What a method does, refuses and says when it is half done is tested on these types, over the socket, in `src/daemon/session_tests/`: each test runs the whole daemon in a process of its own, on a private bus with a made-up NetworkManager.

Boundary coverage also includes:

- the operations and their cancellation in the runtime, without a socket;
- SecretAgent completion/cancellation timing and a fake Secret Service prompt path;
- command-runner timeout, cancellation, capture, and typed failure behavior;
- concurrent cache readers, writers, transactions, atomic replacement, and history rotation.

These fakes sit at the NetworkManager, Secret Service, and subprocess boundaries. Application and daemon code under test remains production code.
