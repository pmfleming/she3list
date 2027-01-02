# The user interface

The shell is written with [GPUI](https://crates.io/crates/gpui), Rust and Wayland
layer-shell windows on Hyprland.

| Folder | What it is |
|---|---|
| `design/` | Tokens, icons and the font, and where they come from. |
| `ui/platform` | Everything between GPUI and Hyprland: bars, panels, the keyboard, global shortcuts, monitors. |
| `ui/kit` | The components. Plain data in, events out. All of them are in its `COMPONENTS.md`, how one is written in `WRITING.md`, the words for their fields in `WORDS.md`. |
| `ui/kit-core` | The keyboard engine: every rule about keys, focus, drafts, questions and messages. Pure Rust with nothing else in it, see its `ENGINE.md`; its contracts stand on the code, see `SPECS.md`. |
| `ui/client` | The connection to a daemon: typed requests and events, on `async-io`. No GPUI in it. |
| `ui/client-gpui` | Between that and a panel: answers and events on GPUI's thread. |
| `ui/frame` | Joins the two: `PanelView` is a whole panel in the shared frame. |
| `ui/sample` | A panel about made-up things, in each of the 22 states of the design's shared frame. |
| `ui/panels/media` | The Media panel, the first real one: its `SPECS.md`, its state in `core` without GPUI, and its description to the frame. |
| `ui/panels/time-weather` | The Time and weather panel, in the same three parts. It has the first charts and the first search that asks a daemon. |
| `ui/panels/audio` | The Audio panel, in the same three parts. It has the level that is heard while it is moved, and a page that is one picture with several fields on it. |
| `ui/panels/battery` | The Battery panel, in the same three parts. It has the first chart of two measures, what comes after now, and sliders with several handles. |
| `ui/shell` | The shell process, `she3list`: a bar on every monitor, and the panels. |
| `ui/gallery` | Every component in every state with made-up data, the screenshot tests and the canaries. |
| `ui/nested` | Tests against a real Hyprland that runs without a screen, cut off from the desktop. |

## How the pieces fit

```text
            keys, presses, texts           inputs
   GPUI ─────────────────────────► frame ─────────► kit-core (decides)
    ▲                               │  ◄─────────      │ effects
    │        plain data             │    state         ▼
   kit ◄────────────────────────────┘               the panel (sample, media, time-weather,
    ▲                                               audio, battery): its words, its pictures
    └── design/ by build.rs                            │ what is wanted   ▲ news
                                                       ▼                  │
                                                    media-core, audio-core, … (its record)
                                                       │ asks             ▲ news
                                                       ▼                  │
                                                    a Source: made up, later a daemon

shell ──► frame, sample, the panels, platform ──► GPUI, Hyprland
gallery ► kit, sample, the panels
```

- **The kit does not decide.** It draws what it is given and reports what was
  pressed, pointed at or typed. What a press means, where the focus goes, drafts
  and modes belong to `kit-core`. `ui/kit/src/seam.rs` lists what is
  connected, type by type.
- **A component says what it is in one place.** `Component::describe` in
  `ui/kit/src/declare.rs` turns its data into what kind of thing it is, its name, its
  state, why it sleeps, and what it reports. What assistive technology is told, what a
  press reports and `ui/kit/COMPONENTS.md` all come from there. A picture that only one
  panel has is described the same way, and comes to the frame as a `Pictured`.
- **The frame does not decide either.** It turns GPUI's events into the engine's
  inputs and draws the engine's state. If the screen does something the engine did
  not say, that is a fault in `ui/frame`, and the parity test is there to find it.
  What it adds is what the engine cannot know: the time, the width of words, code
  points for bytes, scrolling, and which text box has GPUI's focus.
- **A panel** implements three traits: the engine's `Host` (draw a state, hear
  what happened) and `Texts` (its words), and the frame's `Looks` (signs, pictures,
  the order of its cards, and which of its sentences are reasons). `ui/panels/media` is
  the example to copy, see below.
- **The shell runs once** for each compositor. It holds a lock on
  `$XDG_RUNTIME_DIR/she3list-<display>.lock` for as long as it lives; the system
  lets go of it whatever way the process ends. A second start says so and ends with
  status 3. `she3list toggle media`, `open media`, `close`, `status` and `quit` ask the
  running one; the other panels are `time-weather`, `audio` and `battery`. One panel is open at a
  time.
  `status` never tells what was typed.
- **No panel is connected to its daemon yet.** What it takes is there, see "Talking to a
  daemon". `ui/shell/src/daemons.rs` says where the connections go.
- **What sleeps says why.** What cannot be used now sleeps, and nothing in the kit can sleep
  without a `Reason` (`ui/kit/src/reason.rs`). `because!("{} is not joined")` makes one and
  does not compile one of more than 8 words. A panel keeps it with `Words::why` and gives the
  engine the label. The engine holds that a thing sleeps and why in two places, so there a
  panel can still forget the reason: the frame then draws "… is not available", and the
  reason says of itself that it is missing. The tests fail on it, and a running shell writes it
  into its log, once for each thing.
- **Nobody takes the keyboard by accident.** A window that wants the keyboard
  needs a `KeyboardPermit`, and that exists only when `SHE3LIST_KEYBOARD=take` is
  set. The unit that starts the finished shell sets it. A program started by hand
  does not have it, and its windows let every key and press through.
- **A panel is a layer-shell window, not a GPUI pop-up.** Input methods do not
  work in GPUI's pop-ups on Hyprland.
- **`unsafe` is in one file**, `ui/platform/src/hyprland/foreign.rs`, which says
  why each use is sound.

### No tokio

The shell has no tokio in it. Sockets run on GPUI's executors through `async-net`
and `async-io`, which GPUI's Linux layer uses itself. D-Bus is zbus 6 with its own
runtime (`default-rt`). `platform::events::listen` brings messages to GPUI's
thread. `ui/gallery/tests/no_tokio.rs` checks the dependency tree of every crate
under `ui/`, new ones included. It also checks that nothing is built into `kit-core` and
the cores of the panels (the macro of the contracts is gone after compiling),
and that the daemons and the shell share one version of zbus 6.

The daemons do use tokio, and `cargo build --workspace` merges the features of
all members. What that does to the shell depends on the crate. Each line was tried
on 31 December 2026:

| A member turns on `tokio` in … | `cargo build -p gallery` | `cargo build --workspace` |
|---|---|---|
| zbus 6, as every daemon does | no tokio | tokio is in the shell's binary and never starts. zbus 6 uses it only on a thread inside a tokio runtime, and the shell has none. All tests pass. |
| zbus 5, GPUI's own | no tokio | It builds and works, but GPUI's D-Bus starts a tokio runtime with one thread per core inside the shell. |
| ashpd or oo7 in GPUI's versions | no tokio | It does not compile: "You can't enable both async-io & tokio features at once" ([#828](https://github.com/zed-industries/gpui/issues/828)). |

So three rules for the workspace:

1. The daemons stay on zbus 6 and do not use zbus 5, ashpd 0.13 or 0.14, or oo7
   0.7 with `tokio`. `no_tokio.rs` fails if a member does.
2. What is installed is built per package (`cargo build -p …`), so the shell that
   runs has no tokio in it. The check `ui-beside-daemons` runs the D-Bus tests with
   the features of both merged.
3. The shell's zbus keeps `default-rt`: without tokio, it is the only runtime zbus
   has.

### Never build both together

GPUI turns on `preserve_order` in `serde_json`. In one Cargo call with a daemon it
does so for the daemon too, whose messages then have their keys in another order.
Tried on 31 December 2026: with `-p platform -p shelllist-daemon-tokio`, five tests of
the framework fail that compare messages byte for byte. So a daemon and a crate from
here never go into the same `cargo build` that is installed, nor `cargo test`.

## Talking to a daemon

The daemons move one by one from lines of JSON to the binary socket, where nothing is JSON.
There are two clients until the last has moved, with the same words: `client-gpui` has for a
panel a connection, which the shell starts and keeps, and a line, which the panel's `Source`
holds. Each knows its daemon as a type, so a method of another daemon does not compile.

| The daemon speaks | Connection | Line | Under them |
|---|---|---|---|
| frames: `app` | `FrameDaemon` | `FrameLine` | `client::FrameClient` |
| lines of JSON: all others | `Daemon` | `Line` | `client::Client` |

### Frames

```rust
// In the shell, once for each daemon. The daemons take few connections: share it.
let apps = FrameDaemon::start(AppDaemon, frame_socket(AppDaemon)?, Limits::default(), cx);

// Where the panel's view is made. `tell` is the panel's own function for news.
let line: FrameLine<AppDaemon, News> = FrameLine::new(&apps, tell, cx);

// In the source. None of these waits.
line.watch::<Changed>(&(), |line, update| …);
line.ask::<Query>(&params, Duration::from_secs(5), |answer| Some(News::…));
line.ask_then::<Execute>(&params, patience, |answer| …, |line, update| …);
```

`ui/client-gpui/tests/frames.rs` is a whole panel with such a source, to copy from.

- **The whole state comes by itself**, as an `Event` after each `Began` and each `Missed`. There
  is nothing to read at `Began`.
- **A refusal is a type** of the method, without sentences. The panel writes the words.
- **A daemon of another build** is `Away(Why::Mismatch(_))`, and is not tried again until its
  socket is another one. That is a fault of the installation, so a panel says it in one
  sentence. `Away(Why::NotRunning)` is a daemon that is not there, and is tried again.
- **`ask_then`** is for work that goes on after its answer: what follows comes to the second
  function, and its end too.
- **`another()`** is a second line to the same daemon, with an end of its own. What only a
  visible panel needs is watched with one, and the panel drops it when it is hidden: with
  `applications.resources.changed` that is what makes the daemon read less often.
- **A watch or a request that is dropped ends** in the daemon as well. Only work that changes
  something goes on, and nobody hears of it.

### Lines of JSON

`client::Client` is one connection to one daemon, for any crate in `api/`.

```rust
// In the shell, once for each daemon. The daemons take few connections: share it.
let clipboard = Daemon::start(Options::session(ClipDaemon)?, cx);

// Where the panel's view is made. `tell` is the panel's own function for news.
let view = cx.weak_entity();
let tell = move |news, cx: &mut App| {
    let _ = view.update(cx, |view, cx| panel::tell(view, &news, cx));
};
let line: Line<ClipDaemon, News> = Line::new(&clipboard, tell, cx);

// In the source. Neither waits.
line.follow(&[stream::HISTORY], Event::parse, |line, update| …);
line.ask::<methods::HistoryRevision>(&params, Duration::from_secs(5), |result| Some(News::…));
```

`ui/client-gpui/tests/source.rs` is a whole panel with such a source, to copy from.
Reading, JSON and types are worked on in the background; only `news` and the panel run on
GPUI's thread. A flood of events leaves time for everything else there.

**Only the daemon's own methods** go down a line. `declare_api!` writes down for each method
who answers it (`CallTo`), and `ask` and `Client::call` take no other:

```rust
line.ask::<clip_api::methods::HistoryRevision>(&params, wait, |_| None);
// error[E0277]: `BarDaemon` does not answer the method `clip_api::methods::HistoryRevision`
```

The daemons of `bar` that still speak lines share one protocol and are four types:
`bar_api::BarDaemon`, `NotificationDaemon` and so on. Streams are names, not types: the daemon refuses one of another
daemon while the program runs (`Update::Refused`).

**A subscription** says everything a panel has to know, in this order:

| `Update` | What it means | What the panel does |
|---|---|---|
| `Began` | The daemon has taken the subscription, for the first time or after it was away. | Read the state. What was known is out of date. |
| `Event` | An event. Some daemons say only that something has changed. | As its `api` crate says. A daemon's own `gap` event is one of these and means the same as `Missed`. |
| `Missed` | So many events were lost: more than 256 or 4 MiB were unread, or one could not be read. | Read the state. The events that follow are newer. |
| `Away` | There is no daemon, with the reason. | Show "down". Nothing to do: the client goes on trying. |
| `Refused` | The daemon does not give this stream. It is asked again after 1 to 60 seconds. | Show "down". |

Ask for the state at `Began` and not before, or a change in between is lost.

### Both

**A request** has a deadline and ends once. It is never sent twice.

| `Error` | What it means |
|---|---|
| `NotSent` | It was certainly not done: no daemon, too many requests, too large, the time was up before its turn, or the daemon turned it away unread. |
| `Unknown` | It may have been done: the time was up, or the connection went after it was sent. Read the state before anything is repeated. |
| `Refused` | The daemon says no: with a type of the method, and on lines of JSON with a code that the `api` crate knows. |
| `Unreadable` | It was answered, but the answer does not fit the type. |

Without a daemon a request fails at once. Dropping a request takes it back if it is not
sent yet; otherwise nobody hears the answer, and with lines of JSON the daemon goes on with
it. When a connection ends, a daemon also ends the operations that were started on it, and
nobody can ask for their status afterwards.

**When the daemon is away** the client tries again after 0.1 seconds, then 0.2, up to
every 10, and starts from the first pause only after a connection that held for 10
seconds. `Line::hurry` tries soon; call it when the panel opens. A restart therefore shows
as `Away` for a moment. A daemon of another version is `Away` too. With lines of
JSON the client keeps the connection without using it, and notices by its end that another
daemon has come; with frames it looks for another socket.

**Limits** are in `client::Limits`: 8 requests with the daemon (more are turned away
there), 64 waiting, 1 MiB for a request, 32 MiB for a line of JSON. In frames each
method has limits of its own. The client always goes on reading, whatever the panels do,
because a daemon ends a connection that is not read for 5 seconds.

**To test a panel against a real daemon**, build the daemon in a call of its own and tell
the test where it is. `ui/client/tests/real_daemon.rs` makes a session for it: a temporary
folder, a private bus and a played Hyprland. Never point a test at the sockets in the real
`$XDG_RUNTIME_DIR`.

```sh
nix develop -c cargo build --locked --profile store -p app-daemon
SHE3LIST_APP_DAEMON=$PWD/target/store/app-daemon \
    ./dev cargo test --locked -p client --test real_daemon -- --nocapture
nix build .#checks.x86_64-linux.ui-client-real-daemon    # the same in the build sandbox
```

The daemon of the package has a wrapper, which puts the real launchers before the one that the
test plays. So give the test the program from `target`, as above.

A test without a daemon plays one on a thread: `ui/client/tests/frames.rs` and
`ui/client-gpui/tests/frames.rs` with frames, `ui/client/tests/fake.rs` and
`ui/client-gpui/tests/source.rs` with lines of JSON. For the next
daemon, add its `api` crate to `[dev-dependencies]` there and to `common` in
`ui/default.nix`.

## The gallery

```sh
nix run .#gallery               # the names of the scenes
nix run .#gallery -- frame      # shows one; stop it with Ctrl+C
```

The window lets keys and presses through. With `SHE3LIST_KEYBOARD=take` it takes
the keyboard, and Escape or a press outside closes it. The scenes called `state-…`
are the sample panel, `state-media-…` the Media panel, `state-time-…` Time and weather,
`state-audio-…` Audio and `state-battery-…` Battery; with the keyboard they can be used, not only
looked at. `low-battery-…` is Battery on a screen that is 720 high. `charts` and `picker` have what
Time and weather brought to the kit, `fans`, `seats` and `doubts` what Audio did, and `histories`,
`levels` and `lanes` what Battery did.

## Tests

```sh
# Everything without a compositor:
./dev cargo test -p audio -p audio-core -p client -p client-gpui -p frame -p gallery \
    -p kit -p kit-core -p media -p media-core -p platform -p sample -p shell \
    -p time-weather -p time-weather-core -p battery -p battery-core
./dev cargo build -p gallery --bins --examples
./dev cargo build -p shell
nix develop .#nested -c ui/nested/run            # against a nested Hyprland, about a minute
# Format, clippy and the tests, as packages:
nix build .#checks.x86_64-linux.ui-{format,clippy,tests,beside-daemons,client-real-daemon}
```

The flake builds the dependencies by themselves and keeps them. The first
`nix build` took 15 minutes on a busy laptop, and one after a small change in
`ui/kit` 25 seconds.

- **Components** are tested with `#[gpui::test]`: what they report, what they say of
  themselves, what a screen reader hears of it, and all of the text field.
- **The rules of the kit** are held by the compiler, by Clippy and by tests.
  `ui/kit/WRITING.md` lists them. `ui/clippy.toml` says what only one place may call, and binds
  every crate below `ui`, and no daemon.
- **What is drawn** writes itself down while a test watches (`ui/kit/src/drawn.rs`). In every
  scene, and after every step in a panel, the tests compare that with what a screen reader
  is told, and look whether all that sleeps has a proper reason, seen or not.
- **`ui/kit/COMPONENTS.md`** is written from what the components say. After a change there:
  `KIT_KEEP=1 ./dev cargo test --locked -p gallery --test components`.
- **Parity** (`ui/frame/tests/parity`) puts a panel into a GPUI window and works it
  with real keys, a real pointer and GPUI's clock, with the bare engine beside it.
  After every step both engines must be the same down to their private state, must
  have told their panel the same things in the same order, and what is drawn must
  be what the engine says. It runs all tables of `kit-core`'s own checks, a set for
  the mouse, and random play. A failure names the step.
- **The panels** (`ui/panels`): the promises of each core, one test each, and
  random events; and the panel in a window with random play. `SHE3LIST_ROUNDS=5000,200` plays
  other rounds: from which, and how many in each of the four parts.
- **Screenshots** need no compositor and no graphics card. GPUI draws each scene
  on the processor (Mesa's lavapipe, chosen by the flake) and the test compares it
  with `ui/gallery/pictures`. After a change that is meant to be seen:
  `GALLERY_KEEP=1 ./dev cargo test -p gallery --test screenshots`, then look at the
  pictures that changed before you commit them. A new Mesa may move a few pixels.
  The check `ui-tests` has no fonts but ours, so it also finds a character that
  Roboto Flex lacks.
- **The design's own pictures** cannot be here: its pages were drawn with real data.
  Whoever has them can compare. `tests/reference.rs` describes the folder.
  `SHE3LIST_REFERENCE=folder ./dev cargo test -p gallery --test reference -- --nocapture`
  prints how much of each state differs and draws where, into that folder. For the
  Media panel the variable is `SHE3LIST_REFERENCE_MEDIA`, for Time and weather
  `SHE3LIST_REFERENCE_TIME`, for Audio `SHE3LIST_REFERENCE_AUDIO`, for Battery
  `SHE3LIST_REFERENCE_BATTERY`. Without the variable it says that it was skipped. Keep the folder
  outside the repository.
- **Nested tests** use the host's Hyprland binary inside a sandbox with its own
  D-Bus, `/tmp`, processes and network. `ui/nested/run panel text` runs only those
  two, `STAND=path` tests another build of the stand and `SHE3LIST=path` one of the
  shell. `shell`, `media`, `time-weather`, `audio`, `battery`, `once` and `shell-looks` test the
  shell itself. The driver that types refuses to run
  outside the sandbox.

## A new panel

`ui/panels/media` is the pattern, and `ui/panels/time-weather` shows it with a search that asks
the daemon, a page that is one picture, and time that is worked out. `ui/panels/audio` has values that
are asked for while the hand still moves them. `ui/panels/battery` shows fields that lie on a
picture, pages that fit a low screen, and a daemon that may be away for a second. In this order:

1. **`SPECS.md`**: every state, row, control and key; for each thing it shows or asks
   for, which message of the daemon has it, by name, or that none has; how anything is
   worked out that the daemon does not tell; what the panel promises, one sentence each;
   and what the owner has to decide. The gaps found here are work for the daemon.
2. **`core`**, a crate without dependencies, in the restricted Rust that `ENGINE.md`
   lists. `seam.rs` has the types of what the daemon tells and is asked. `Model::hear`
   takes news, `Model::wish` what the person wants, `Model::pass` that time has passed;
   each gives back what to ask and what to say. `Model::why` is the one place that knows
   when something cannot be done. `show.rs` works out what is to be seen. The time is an
   argument everywhere. `Model::due` says when to call `pass`
   next. After a call nothing may be due any more, whatever the state, also while the daemon
   is gone; otherwise the panel wakes a thousand times a second and nobody sees it. Have
   `chance.rs` check that after every event.
3. **Tests of the core**: `promises.rs` has one for every promise, by its name, and
   `chance.rs` checks them after random events.
4. **The panel**, a crate beside it: `ids.rs` its numbers, `said.rs` every sentence, the
   reasons among them with `because!`, `panel.rs` the `Host`, `face.rs` the `Looks`,
   `source.rs` the trait behind which the daemon stands, `pretend.rs` a made-up one,
   `scenes.rs` a state for every drawing. A page that is a picture gets a file of its own,
   with its geometry in plain functions.
   There is one way from a change to the screen, `Media::after`: send what is asked,
   then `redrawn`, which compares the record with what the engine has and answers with
   `Follow`, `Rows` or `Show`.
5. **What the kit lacks** goes into `ui/kit`, with a scene in the gallery, as
   [`ui/kit/WRITING.md`](kit/WRITING.md) says. Look into `ui/kit/COMPONENTS.md` first. What
   no other panel will have is drawn in the panel: see
   [A panel's own picture](kit/WRITING.md#a-panels-own-picture).
6. **The gallery**: a line in `ui/gallery/src/scenes.rs` for its states. Compare them with
   the design's drawings in private (`tests/reference.rs`).
7. **Tests of the panel** (`src/tests.rs`): real keys and a real pointer in front of the
   made-up daemon, and random play after which the record, the engine and the screen
   must say the same. Call `frame::unsaid::watch` before the panel is opened. After every step
   `frame::unsaid::nothing_unsaid` says what sleeps without a proper reason, and `tree::apart`
   (`ui/kit/tests/tree`) what is told and was not put on, or the other way round.
8. **The shell**: a line in `ui/shell/src/panels.rs`, and a script in `ui/nested/tests`.
9. The workspace finds the crates by their folders. Name them in `ui/default.nix`, in the
   commands of this file and the root `README.md`, and give the core `overflow-checks` in
   both profiles of the root `Cargo.toml`.

What to know about the engine before you begin:

- `Act::Follow` changes rows, values, names and what sleeps, but it cannot add a
  command, a field or a tab, and it leaves the field alone on which the marker is: its name,
  its help and whether it can be used stay as they were drawn, too. A value that
  the daemon decides must be put there with `Act::Put` (`Media::truth`). For everything else
  the panel compares what it draws now with what the engine has and asks for a new drawing
  with `Act::Go` (`Drawn` in `ui/panels/battery/src/panel.rs`).
- `Follow` cannot add a hint to the bar either. Have all of them there from the start, those that
  mean nothing now with `Chord::None`.
- `Field::wait` is read when Enter is pressed, and stays as it was when the field was opened.
  A panel that must wait answers `Effect::Save` with `Act::Edit` and a sentence instead.
- Enter on a value that cannot be closes the edit (`Effect::Invalid`). `Act::Edit` opens it
  again, if it is to stay in the hand.
- `Act::Quiet` ends what a daemon had to say, `Act::KeyUsed` only good news. Another sentence is
  replaced by saying something, for a millisecond if need be.
- Whatever has `asleep` or `off` also has `why`. The type does not ask for it, the tests do.
  The engine says the reason of a command, a field and a tab when it is pressed. It
  does not say that of a tab without a key (`Chord::None`), whose press it ignores while it
  sleeps, nor that of an option or of the search box. Those are told by the kit, in a tip and
  to assistive technology. Whether the button of the settings sleeps it does not ask: it opens
  them.
- What may not be used at all, such as a row that was shut out, or can only be read has `locked`
  with a reason of the same kind. The engine knows nothing of it. The kit says it in a tip.
- A reason is kept with `Words::why` or `Words::why_of`. One that is kept with `Words::label`
  compiles and is drawn, and it is a missing one. That is found only once the scenes of the
  panel are in the gallery, and its own tests ask `nothing_unsaid` after each step. So look at
  both when a panel arrives that was written before there was the rule. If the panel draws the
  data of a component with a function of its own, that has to call `said` and `put_on`.
- A panel written before an amount from 0 to 1 was called `share` does not compile until its
  names are changed: in `SliderData` `at` is `share` and `several` is `shares`, in `SeekData`
  `now` is `share`, and in `StatusData` and `ToastData` `left` is `share`. `FieldLook::several`
  holds values and keeps its name.
- A field whose value is not a draft but a request has `acts: true`.
- What a panel answers to an effect that waits for no answer comes after everything
  else. Do not compute it from what may have changed by then. A press on a button closes an
  open field first, so its `Discarded` comes before the `Command` and is answered after it.
  If the answer has to be a drawing, give back an `Act::Put` with a value of your own, and draw
  when that comes back as `Effect::Changed` (`Audio::later`, `Battery::lets_go`).
- `Act::Follow` adds and removes no field either, and does not change which are off. If the
  record does that, `Act::Go(Goto::State(state))` draws the state anew; a field that is open
  and still there stays open. Nor does it touch the field that has the marker: if its name or its
  help has changed, that too needs a new drawing (`Audio::redrawn`).
- A gesture remembers its field by its place in the list. Fields that can come and go
  while the hand is on another one have to stand after it.
- The number of a level, a command that says why it sleeps, and the switch over the list
  stand in different places and must agree. Ask the core for all of them, once.
- A panel is not told of what is typed while there are no rows. Look at
  `Engine::search` when a drawing is shown (`Effect::IsShown`).
- When the record chooses another row by itself, send `Act::Keep` with it, or the
  engine goes on showing the row before.
- The frame keeps the first press on a button for two seconds after news has changed what it
  does (`ui/frame/src/buttons.rs`). By itself it takes another command in the large button and
  another chosen row for such a change. A panel that knows better says with `Looks::asks` what a
  press asks for, and nothing for one that does no harm; with `Looks::lost` it says in its own
  words why nothing was done, and keeps keys as well.
- A command at a row (`Place::Row`) is seen and works only while the marker is on that row.
  A button that every row has, such as the plus of a found place, is a command of the bar
  with a look that hides it there (`CommandLook`).
- `Block::Stage` is a page that is one picture with fields and buttons on it, each with its
  place. A button there is a command like any other: its name and its reason come from it.
  `Looks::scene` draws what lies under them, and tells it in words. It gets smaller as a whole on a
  low screen; what the hand reports has to be measured against the size it was drawn for.
- In the narrow list the letter of a command of the page first opens the page and names
  the command. Only the second press does it.
- Escape and Tab in an open field both end it with `Discarded`. A panel cannot tell them
  apart. After an edit the marker stays on the field, whichever way it ended.
- Settings that are left with an arrow or the pointer say nothing. What they had open has to
  be closed when another drawing is shown (`Effect::IsShown`).
- An edit that waits behind the settings is dropped without a word when a row or the
  search is used there.
- A panel hears nothing of the page being folded, the marker moving, or being opened
  again. The frame tells the first two with `Looks::seen`, the shell the last by the
  function in `panels.rs`.

A level that is asked for while it moves needs four things, all of them in `audio-core`'s
`hand.rs`: what was there before, so that Escape can bring it back; at most one request on
its way, and the last value after its answer; deafness to what the daemon tells meanwhile; and
a value of its own for "nobody knows", which is never 0.

## Charts

GPUI has none. Ours are in `ui/kit/src/chart`, in three layers, and the two lower ones are
plain functions that are tested without a window.

| Layer | Use it for |
|---|---|
| `Scale`, `extent`, `round_step`, `ticks`, `curves`, `Taken` | Values to pixels and back, round steps, a smooth line through points, places for numbers that do not touch. |
| `Mark`, `Drawing`, `Fitted` | A picture of your own, as a list of areas, lines, words and signs. The list is made by a plain function, so that a test can read what is drawn. `Fitted` shows it smaller where there is no room. |
| `Chart` with `ChartData` | One value over time, ready to use, with a second measure as bars and with what comes: Battery's history. |

`Chart` can draw: one value along one axis, as a line or as a ground; a smooth line that
never goes beyond the values on either side of it; gaps where nothing is known; colours by
height; guides across and ticks below; the numbers at the points you name, left out where they would touch;
one mark. It has a name and a value for a screen reader and reports the hand and the pointer;
`ChartData::plan` says which value is under them.

For Battery it learned: a second measure as bars that go up and down from the middle, with a
scale of its own at the right (`Bars`); what comes after now, as one straight dotted way to one
end, with signs on it that never touch (`Ahead`), in the scale of the past or, if it does not
fit, in one of its own behind a break; straight pieces between the points and upright ones
where time has no width; and a place somebody looks at (`Looked`).

It cannot draw, or does not:

- two lines in one chart. `trace` and `Scale` give the lines for a drawing of your own;
- a second measure other than bars around the middle, bars beside each other, and no pies or
  stacked areas;
- a way ahead that bends, has a band of doubt or more than one end;
- axes that are not linear, and dates: the panel chooses what stands at the bottom and what
  it is called;
- zooming, scrolling and values that move by themselves to where they belong;
- colours that flow into each other. Paint comes in bands with sharp edges;
- pictures under a cut (`Mark::Within`), and cuts other than between two heights: GPUI only
  cuts to rectangles;
- a very long history: every point is a piece of the line. It was tried with 675 points, a
  week of the battery (`state-battery-pastweek`); thin out a longer one, as
  `battery_core::past::thinned` does, or measure it first.

## Sliders with several handles

| Part | What it is |
|---|---|
| `kit::vessel` | A battery that stands upright (`Vessel`), with limits and levels at their heights and a thread from each handle to its row, and the places where the hand takes one field of it (`Grips`). `unit_in` makes it lower. |
| `kit::lane` | A stretch of time (`Lane`) with up to two handles, on a line that is not even (`Ruler`), as the times are minutes and days. |

Under both are plain functions from a value to a place and back; the panel has the numbers, the
rules and the keys. Handles never share a place for the hand: those at one height stand beside
each other. The hand takes a line, not only its knob, keeps its distance to it, and lets go far
to the side.

They cannot do other shapes or directions, more than five handles (no more were tried), more than two
handles on a lane, or colours that flow into each other. A handle does not stop at its
neighbour by itself: that is a rule of the panel's core. A screen reader gets the field with its
value in words, not each handle.

A drawing has no tips of its own; `Tip::over` lays one over a part of it, for a name that was
cut. Nor is a screen reader told of the words in it. A panel that draws words on a
`Block::Board` says them with a `Pictured` for each place, and gives all of them back with
`Pictured::several`, as Battery does in `face.rs` (`told`, `ground`).

## Remove when upstream has …

Every workaround has a canary: a test that passes while GPUI lacks something and
fails once it has it. The failure names the code to remove. A canary reads GPUI's
source or watches its behaviour, so also check that the new thing does what we need.

| GPUI lacks | Ours | Canary |
|---|---|---|
| A focus grab for layer-shell windows | `platform/src/hyprland/{grab,foreign}.rs` | `no_focus_grab` |
| Global shortcuts on Wayland | `platform/src/shortcuts.rs`, `hyprland/shortcuts.rs` | `no_global_shortcuts` |
| Changing the layer, anchor, margin or keyboard mode of an open window | `Change::Reopen` in `platform/src/surface.rs` | `layer_options_stay_fixed` |
| Monitor names | Matching by UUID in `platform/src/monitors.rs` | `monitors_keep_their_names_private` |
| The right monitor size at a fractional scale (960×600 instead of 1536×960 at 1.25) | Sizes from Hyprland's socket, same file | `scale.sh` |
| Weights of a variable font | `design/font/instances.sh` and the six files it cuts | `variable_weights_are_still_ignored` |
| Clipping to round corners | `Status::rounded_right` and the frame's own corners in `kit/src/frame.rs` | `clipping_is_square` |
| Telling an input method that a field is a password | `accepts_text_input` in `kit/src/text_field.rs` switches the method off | `input_methods_are_not_told_about_passwords` |
| Input methods in its pop-ups | We do not use its pop-ups | `popup.sh` |
| Hover reports only when the pointer moves | `Reporter::attach` in `kit/src/seam.rs` and `on_hand` in `frame/src/view.rs` | `what_is_drawn_under_a_resting_pointer_is_hovered` |
| A character for the field that a key has just opened | `TextField::take_key`, called by `on_key` in `frame/src/view.rs` | `a_character_goes_to_the_field_that_was_drawn_with_the_focus` |
| Mirrored pictures | `design/icons/art/bud-right.svg` | `pictures_cannot_be_mirrored` |
| A text field, a scrollbar, tabs | `kit/src/{text_field,buffer,scroll,tabs}.rs` | `no_new_elements` |

One thing is Hyprland's: it offers the same global shortcut to two programs and
sends each press to both, though the protocol promises an error (`shortcuts.sh`,
"the second copy"). So the shell sees to it that it runs once (`once.sh`).

These have no test, so look at them when GPUI moves:

- Each surface joins the focus grab in its own commit, the panel first, after two
  drawn frames (`panel.rs`, `grab.rs`). Otherwise the panel may not get the keyboard.
- Focus events reach only the active window, so the text field notices by itself
  while drawing that it lost the focus (`was_focused`).
- A tooltip stands at the pointer. The design has it under the button.
- GPUI hands over Tab as text when nobody used the key; the field ignores it.

## Decided for every panel

The owner decided these on 31 December 2026, the last one on 1 January 2027. They are not
built unless a line says so, and where. The full list is in `docs/decisions.md`.

- **A daemon that goes away:** the panel keeps its last data for about a second and
  only then says that the data is not available, so a quick restart is not seen. Audio
  (`LOST_MS` in its core) and Battery (`GONE_MS`, `Model::go_away`) do this.
- **Escape** in a panel's list closes the panel. Built: it folds an open page away first.
- **A warning** has an amber ground and words in their normal colour. That is what a
  panel gets; Audio and Battery do. Media and Time and weather still ask for amber words with
  `Looks::amber`, which can go then. The kit still draws the words of a countdown in amber, and
  the end of a row has a colour but no ground.
- **A long title** is cut after two lines; a tip shows it whole. A panel gets
  this with `Looks::brief`; Audio does, and Battery does it in its pictures (`board::in_two`). A
  row of the list is still cut after one line, without a tip.
- **A low screen:** a panel's picture gets smaller so that its controls stay in sight.
  Time and weather, Audio and Battery do this; Media has to. The frame tells a panel how high its
  page is before it draws (`Looks::room`).
- **Dark only** for version 1. A light set of colours can follow; the colours are tokens.
- **Shortcuts:** Super I opens the Tray, Super O Audio, Super F1 Messages, Super comma
  goes to a pop-up. The shell offers `she3list:audio`, and the nested tests bind it to Super
  O; the line in the desktop's own configuration comes with the change to the new shell.
- **A database that cannot be opened:** the shell tells the person and offers to restore
  the last snapshot, to start empty, or to wait.
- **What cannot be used now** says why, in at most 8 words, a name that is filled in counted
  as one. Built.

## Gaps still open

| Gap | What it needs |
|---|---|
| Multi-line editor | A note is shown in lines, and written on one line with `¶` for the ends. The buffer handles one line. Needs wrapped layout, moving by line, and scrolling to the caret. Several times the work of the single-line field. |
| The fans' curve | `ui/sample/src/vents.rs` still draws it by itself. It could be made with `kit::chart`. |
| The Media panel's daemon | It has a made-up one. `ui/panels/media/SPECS.md` says which message becomes what, and what `bar-daemon` lacks. |
| The daemon of Time and weather | Made up too. Its `SPECS.md` has what `bar-daemon` and `bar-location-daemon` lack: the next change of a clock, the offset of a found place, readings that can be missing, errors that can be told apart. |
| The daemon of Audio | Made up too. `bar-daemon` knows the output and the microphone in use, two mutes and steps of the output's level. Its `SPECS.md` lists the rest: all devices, exact levels, programs, and codes for errors. |
| The Bluetooth panel | Audio has a button for it. `audio::Source::open_bluetooth` says that nobody can open it yet. |
| Settings of panels | Nobody keeps them. Media forgets "Show short sounds" when the shell ends, and Audio "Show empty sockets". |
| Battery's daemon | Made up too. Its `SPECS.md` marks what the daemons lack. `bar-daemon`: whether there is no battery or it could not be read, when it was read, reading again, the mode that was picked, one switch for a level, that sleeping waits for a password, which way the flow went at a point of the history, a point each minute of the last day, the strongest flow there ever was, and the way that the charge will go. `app-daemon`: that the energy is still being added up. |
| Toasts on the screen | The kit draws one (`kit/src/toast.rs`). No window shows it yet. |
| The log of all panels | A panel asks for it with `FrameEvent::OpenLog`; the shell only writes that down. |
| Telling that a draft was lost | `FrameEvent::DraftLost` reaches the shell, which only writes it down. See question 1 in section 15 of `ui/kit-core/ENGINE.md`; that question is still with the owner. |
| Two places for the hand with one id | Two pictures whose places have the same full element id lose presses, and nothing finds it. Proposed: a debug build stops when `attach::places` draws the same full id twice in one drawing. |
| Dragging the scrollbar | The design has an indicator only. |
| Light colours | The design has none. Decided: dark only for version 1. |
| Input methods that read or delete the text around the caret | GPUI does not pass it on (`input_methods_cannot_see_the_text_around`). |
| Wiping secrets from memory | The field keeps them in ordinary strings, and so does GPUI on the way to it. |
| A screen reader | Roles, names, states and reasons are set, and a press by it reaches the engine. Nobody has tried it. It is not told where the marker of the keyboard is: that is the engine's, and GPUI's focus does not go with it. |

## Known risks upstream

Open issues of [GPUI](https://github.com/zed-industries/gpui). We have not seen
any of them; the nested tests cannot provoke them.

| Issue | What we would see |
|---|---|
| [#130](https://github.com/zed-industries/gpui/issues/130) | Reported on GNOME. After locking and unlocking the screen, the shell uses one full processor core and answers slowly or not at all. |
| [#205](https://github.com/zed-industries/gpui/issues/205) | With a second seat, for example from a remote desktop program, keys and presses are lost. |
| [#64](https://github.com/zed-industries/gpui/issues/64) | After suspending or a driver reset, the bar stays black, frozen or garbled until the shell is restarted. |

## To check by hand

Needs a person at the real keyboard. In a terminal, with a free key:

```sh
./dev cargo build -p shell
hyprctl eval 'hl.bind("SUPER + F9", hl.dsp.global("she3list:media"))'
SHE3LIST_KEYBOARD=take target/debug/she3list
```

A strip with a button for each panel now lies over the lower edge of every monitor, and over a
bar that is there. It moves no window. The panel takes the keyboard while it is
open. A press outside closes it; so does Escape in the list, once its page is
folded, and in the empty search.

1. Work the Media panel and the sample (the first button) by keyboard alone. `ui/kit-core/ENGINE.md` has the rules,
   and its section 15 the questions that only its owner can answer by trying.
2. Type with the real keyboard, also dead keys and an input method if you use one.
3. Press outside. The window there gets the keyboard back.
4. Plug a monitor in and out. It gets a bar, and loses it.
5. Plug a mouse in. Its first press counts.
6. Lock and unlock the screen. The bar still answers, and `top` shows the program idle.
7. Suspend and wake. Look for black or garbled windows.
8. Look at the text at the laptop's own scale.
9. Pull the sliders with the mouse and the touchpad, and turn the wheel over lists.
10. Hold Alt: the keys light up, and go out when it is let go or another window is
    chosen.

Then `target/debug/she3list quit` and
`hyprctl eval 'hl.unbind("SUPER + F9")'`.

## Upgrading

The project follows upstream. `Cargo.toml` has ordinary requirements; `Cargo.lock`
and `flake.lock` record what was built.

```sh
nix flake update                   # the newest Rust overlay, Hyprland tools, Mesa
./dev cargo update                 # the newest versions the requirements allow
./dev cargo test --no-fail-fast -p audio -p audio-core -p battery -p battery-core -p client \
    -p client-gpui -p frame -p gallery -p kit -p kit-core -p media -p media-core -p platform \
    -p sample -p shell -p time-weather -p time-weather-core
./dev cargo build -p gallery --bins --examples
./dev cargo build -p shell
nix develop .#nested -c ui/nested/run
```

For a new GPUI release with breaking changes, raise `gpui` and `gpui_platform` in
the top `Cargo.toml` first, and `rust-version` with the Rust version GPUI asks for.
The compiler itself is named in `rust-toolchain.toml`. Both updates also move the
daemons, so run their tests too.

What a failure means:

| Fails | Meaning |
|---|---|
| Compiling `platform` | GPUI's window or platform interface changed. |
| Compiling `kit` | GPUI's elements, text or input handling changed. |
| `canary`, or a nested check called "canary" | Good news: a workaround has become unnecessary. |
| `parity` | The way of an event from GPUI to the engine changed, or what is drawn after it. |
| `screenshots` | Something looks different. Compare the pictures in `target/tmp/gallery`. |
| `no_tokio` | A dependency brought tokio in. |
| `bus` in `ui-beside-daemons` only | A daemon's features reached the shell's zbus. |
| Nested tests | Keyboard, monitors or input methods behave differently, or Hyprland does. |

### What the next GPUI will change

Tried on 31 December 2026 with GPUI's `main` at `941d56ef`, on the branch
`experiment/gpui-main`:

- `platform`, `kit`, the gallery program and the test stand compile unchanged, and
  all nested tests pass, their canaries included.
- `variable_weights_are_still_ignored` fails: the cut font files can go.
- `no_new_elements` fails for nothing: `div.rs` was split.
- Only test code breaks. `HeadlessAppContext` became `TestAppContext::builder()`,
  `allow_parking` moved to a trait, and the test contexts changed how they handle
  the clipboard, monitors, events and `add_window_view`. GPUI's release notes
  describe each step.
- Screenshots work as they do on 0.3.0. The coloured pictures get slightly
  different edges, so those have to be stored again.
