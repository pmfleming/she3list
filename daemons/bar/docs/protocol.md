# What the messages do not say themselves

The messages are types in `api/bar`, with their fields, their limits and the words of every refusal.
How a daemon is asked is in [the sockets](../README.md#the-sockets), and how states reach their
callers in [`event-domains.md`](event-domains.md).

[`battery.md`](battery.md) and [`power-sleep.md`](power-sleep.md) say what `power-daemon` does,
[`notifications.md`](notifications.md) what `notification-daemon` does,
[`display-layouts.md`](display-layouts.md) and [`display-focus.md`](display-focus.md) with
[the two sections](#workspaces) here what `compositor-daemon` does, and what `activity-daemon` does
is [below](#the-state-of-activity-daemon). The rest is `bar-daemon`.

## Media

`media.operation` asks one player to do something: the one with `player_id`, or else the active one.
A seek is from where it is, by at most a day either way, and never by nothing. It is the relative
`Seek` of MPRIS.

`media.choose` says which player the bar shows, and no player hears of it: one of those that are
there, the next one, or `Automatic`, which takes the choice back. `media.setMode` says what the
buttons beside the play button do for one player. Both refuse a player that is gone with `NoPlayer`.

The source URL of a player is metadata that it gave and that was checked, and no instruction to open
or fetch anything. See [media source metadata](media.md) for what is recognized, and for privacy.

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

## Workspaces

`workspaces.changed` has the focused display, a summary of every display and workspace, and the
active window with its title, class, workspace, fullscreen and floating state. `strip` is what a bar
shows: the workspaces of each display in their order, with a landing pad, those that were lent for a
launch and those somebody made.

## Compositor preferences

`compositor.changed` says whether the compositor is set to animate.
`animations_enabled` is `None` until a successful native Hyprland observation.
Errors mark the state unavailable and retain the last known boolean rather than
silently enabling motion. One shared worker refreshes on startup, config reloads
and event-socket reconnect/disconnect, using the existing Hyprland event listener.
Healthy values are not polled while event delivery is connected; failed reads
or disconnected event delivery retry after five seconds or the next invalidation.
Requests use the framework's bounded native socket transport, never `hyprctl`
subprocesses. This is independent of display-control permissions.

UI environment overrides, animation choice and scoped layer-window rules remain
frontend-owned. Clients must not fall back to their own compositor-option parser.

## Sleep and the lights of the keyboard

`power-sleep.changed` has what logind can do, the inhibitors there are, and whether the computer is
about to sleep. The inhibitors are read again when logind says that something changed, and by the
recovery poll. Only `what` with the word `sleep` between its colons matters for sleep. Those with
`delay` are normal preparation and block nothing. Lock and sleep refuse to run side by side, and
suspend and hibernate refuse a system that is already about to sleep. The screen has to be locked,
and the compositor has to say so, before sleep is asked for.

`osd-hardware.changed` has what the LED class of the kernel says about Caps Lock, Num Lock, the
light of the keyboard and the privacy lights of microphone and camera. How long something of it is
shown is for the shell.

## Media metadata

A player of `media.changed` has its artwork, the duration, the observed position, when that was, and the playback rate. What the optional lookup at YouTube filled in is named in `looked_up`; what the player gave is never overwritten. Artwork from there is a private temporary local-file URL, not a remote fetch instruction. See [media metadata](media.md) for opt-in and cache lifetimes. Clients can animate progress between observations while playing; `Seeked` and property changes publish corrected observations.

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
