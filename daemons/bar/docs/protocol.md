# bar-api, version 2

The messages are types in `api/bar`, with their fields and limits; this file has what the
types do not say. Every method answers with its result or with a refusal. A refusal has a
stable `code` (`ErrorCode`) and a `message` for a person, whose words may change.

`power-daemon`, `activity-daemon` and `notification-daemon` speak no JSON any more: their methods and streams are on the [binary socket](../README.md#the-sockets). [`battery.md`](battery.md) and [`power-sleep.md`](power-sleep.md) say what the first one does, [`notifications.md`](notifications.md) what the last one does, and what the second one does is [below](#the-state-of-activity-daemon).

## JSONL transport

Requests accepted by `bar-daemon client`:

```json
{"op":"call","id":"1","method":"bar.snapshot","params":{}}
{"op":"subscribe","id":"2","streams":["audio.changed"]}
{"op":"cancel","id":"3","request_id":"subscription-1"}
{"op":"shutdown","id":"4"}
```

The client emits correlated `response` records and asynchronous `event` records. Stream events carry the embedded versioned event envelope under `event`. A daemon restart emits `transport-error`; supervisors must restart the client and restore calls and subscriptions.

## Methods

- `bar.snapshot`
- `workspace.focus`
- `media.operation`
- `audio.adjust`
- `audio.setMuted`
- `audio.setInputMuted`
- `brightness.adjust`
- `brightness.set`
- `updates.refresh`

The `example` of every method is in `api/bar`; `bar-daemon debug protocol-registry` prints them. `media.operation` accepts `play-pause`, `play`, `pause`, `stop`, `next`, `previous`, `cycle`, `seek`, `select`, `automatic`, and `set-mode`. `cycle` selects the next discovered MPRIS player without invoking playback. `seek` requires a nonzero `offset_seconds` between -86400 and 86400 and calls the MPRIS relative `Seek` method. Playback and seek operations target `player_id` when supplied and otherwise use the daemon's current active-player policy.

`select` requires a currently discovered `player_id` and pins it without invoking
playback. `automatic` clears the pin. `set-mode` requires a current `player_id`
and `mode` of `automatic`, `tracks` or `seek`; it also invokes no playback.
`media` state adds nullable `pinned_player`; players add `control_mode` and
`content_type` (`unknown`, `music`, `podcast`, `audiobook`, `video`). Players also
carry nullable `source: {url, service}` and `content_type_source`
(`unknown`, `mpris`, `url`). The source URL is validated player-supplied metadata,
not a fetch/open instruction; service keys are nullable presentation hints.
See [media source metadata](media.md)
for recognition rules, URL privacy and compatibility. Unknown mode values and
disappeared player IDs are rejected.

Automatic selection tracks observed transitions into playing, not list order:
newest currently playing first, then newest retained player, then deterministic
initial fallback. It cannot infer playback starts preceding discovery. Pins last
until Automatic or player exit. Overrides are per MPRIS ID, daemon-session-local,
and removed on exit; they are not disk preferences. Explicit content metadata
takes precedence over conservative URL classification (Spotify tracks/episodes,
YouTube/Vimeo videos).
Other recognized service URLs need not imply a content kind. Audio MIME type
and player identity alone remain unknown; clients should use ±30-second seek for
unknown/video/podcast content unless explicitly overridden. Capabilities remain
independent of mode.

## Compositor preferences

`bar.snapshot` includes `compositor: {available, revision, animations_enabled, error}`;
`compositor.changed` publishes the same state on subscription and changes.
`revision` increases only on changes within the daemon lifetime; clients reject
older snapshot replies and reset their revision fence after transport loss.
`animations_enabled` is null until a successful native Hyprland observation.
Errors mark the state unavailable and retain the last known boolean rather than
silently enabling motion. One shared worker refreshes on startup, config reloads
and event-socket reconnect/disconnect, using the existing Hyprland event listener.
Healthy values are not polled while event delivery is connected; failed reads
or disconnected event delivery retry after five seconds or the next invalidation.
Requests use the framework's bounded native socket transport, never `hyprctl`
subprocesses. This is independent of display-control permissions.

UI environment overrides, animation choice and scoped layer-window rules remain
frontend-owned. Deploy the framework, daemon and frontend together for the new
additive stream; clients must not fall back to their own compositor-option parser.

## Streams

- `compositor.changed`

- `workspaces.changed`
- `media.changed`
- `audio.changed`
- `brightness.changed`
- `osd-hardware.changed`
- `updates.changed`

`power-sleep.changed` includes systemd-logind capabilities, current inhibitors, and the live `PreparingForSleep` state. Inhibitors refresh on logind property changes as well as the recovery poll. Only `what` containing the colon-delimited `sleep` token is relevant to explicit sleep actions; `delay` handlers are normal preparation, not blockers. Lock/sleep requests reject concurrent operations, and Suspend/Hibernate reject a system already preparing to sleep. Confirmed screen locking is still required before invoking sleep; failure responses retain the underlying error chain. `osd-hardware.changed` publishes native LED-class state for Caps Lock, Num Lock, keyboard backlight, and microphone/camera privacy indicators; presentation and timeout policy remain owned by Shelllist.

A subscription first receives `subscribed` with the current complete domain state. Later events are `changed`; a slow subscriber receives `lagged` and should request `bar.snapshot` to recover all domains atomically.

`workspaces.changed` includes the focused monitor, monitor/workspace summaries, and an optional normalized `active_window` object with title, class, workspace, fullscreen, and floating state. `media.changed` player entries include artwork plus MPRIS duration, observed position, observation time, and playback rate. Optional YouTube enrichment adds a default-empty `metadata_sources` map identifying only filled fields (`title`, `artist`, `art_url`) as `youtube-oembed`; supplied MPRIS values are never overwritten. Enriched artwork is a private temporary local-file URL, not a remote fetch instruction. See [media metadata](media.md) for opt-in and cache lifetimes. Clients can animate progress between observations while playing; `Seeked` and property changes publish corrected observations.

## The state of `activity-daemon`

`activity.changed` includes `lunar`: an optional, UTC-instant-based mean-synodic-month estimate with a semantic phase ID, fraction, age, rounded illumination percent, evaluation timestamp, method and `approximate: true`. It is refreshed on activity publication (normally once per minute), independently of weather availability. Null means unavailable; clients must not substitute a local estimate.

Each weather record includes optional `solar_noon`: the approximate sunrise/sunset midpoint for the current **IANA-zone local date**, with Unix milliseconds, evaluation timestamp, local date, timezone, offset at the midpoint, method and approximation flag. Missing/polar, invalid, reversed, cross-date and stale-day provider times yield null. Cached weather is revalidated at publication; neither estimate is an ephemeris. Clients retain localized labels, disc masks, arc geometry and time formatting (using the supplied solar-noon offset).

The `display` of each available weather record also describes the daylight or night span that contains the publication instant. It is resolved from the provider's daily sunrise/sunset list, so it stays correct after sunset and across a cached day. `sky_available` is false for polar days, gaps and data that ends before the next sunrise or sunset. When true, the record also carries:

- `sky_phase` (`day` or `night`) and `sky_progress` (0–1 through the span, 4 decimals).
- Local `sky_start`, `sky_mid` and `sky_end` labels, plus `sky_remaining` and `sky_length` duration labels.
- `sky_start_clock_fraction`, `sky_end_clock_fraction` and `now_clock_fraction`: local time of day as a fraction of 24 hours, for a dial.
- `sky_approximate`. Before the first fetched sunrise, the previous sunset is not fetched and is estimated as that day's sunset minus 24 hours; then this is true.

Whenever coordinates are valid, `sun_altitude`, `sun_altitude_degrees` and `sun_peak_altitude` give the approximate solar altitude now and at today's solar noon. The labels never go below `0°`; the degrees value does. `daylight` remains today's sunrise-to-sunset length. The former `daylight_fraction` and the clamped `sun_progress` are replaced by these fields.

`activity.changed` and each location also carry `subsolar`: the approximate latitude/longitude where the sun is overhead (NOAA fractional-year series, 0.01°), with evaluation timestamp, method and `approximate: true`. It is refreshed with the minute clock so clients can shade the night side of a map. Null means unavailable.

`activity.changed` is a compact summary containing source health, counts, next event, and world-clock metadata. Clients query event/todo collections with `activity.queryRange`; large collections are intentionally not in the state.

A to-do with a date and no time is in `activity.queryRange` when its date overlaps the half-open range in the time zone of the computer; partial days and the change of the clocks are handled. One with a time is compared by its time.

A store that cannot be read is told in `ActivityState::error`, and its items are neither given nor changed (`Unavailable`). The file is not overwritten. Repair it or put it back: a refresh tries again. A file that is missing at the first start is an empty store.
