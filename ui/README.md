# The user interface

The shell is written with [GPUI](https://crates.io/crates/gpui), Rust and Wayland
layer-shell windows on Hyprland.

| Folder | What it is |
|---|---|
| `design/` | Tokens, icons and the font, and where they come from. |
| `ui/platform` | Everything between GPUI and Hyprland: bars, panels, the keyboard, global shortcuts, monitors. |
| `ui/kit` | The components. Plain data in, events out. |
| `ui/kit-core` | The keyboard engine: every rule about keys, focus, drafts, questions and messages. Pure Rust with nothing else in it, see its `ENGINE.md`; its contracts stand on the code, see `SPECS.md`. |
| `ui/frame` | Joins the two: `PanelView` is a whole panel in the shared frame. |
| `ui/sample` | A panel about made-up things, in each of the 22 states of the design's shared frame. |
| `ui/panels/media` | The Media panel, the first real one: its `SPECS.md`, its state in `core` without GPUI, and its description to the frame. |
| `ui/panels/time-weather` | The Time and weather panel, in the same three parts. It has the first charts and the first search that asks a daemon. |
| `ui/shell` | The shell process, `she3list`: a bar on every monitor, and the panels. |
| `ui/gallery` | Every component in every state with made-up data, the screenshot tests and the canaries. |
| `ui/nested` | Tests against a real Hyprland that runs without a screen, cut off from the desktop. |

## How the pieces fit

```text
            keys, presses, texts           inputs
   GPUI ─────────────────────────► frame ─────────► kit-core (decides)
    ▲                               │  ◄─────────      │ effects
    │        plain data             │    state         ▼
   kit ◄────────────────────────────┘               the panel (sample, media, time-weather):
    ▲                                               its words, its pictures
    └── design/ by build.rs                            │ what is wanted   ▲ news
                                                       ▼                  │
                                                    media-core, time-weather-core (its record)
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
- **The frame does not decide either.** It turns GPUI's events into the engine's
  inputs and draws the engine's state. If the screen does something the engine did
  not say, that is a fault in `ui/frame`, and the parity test is there to find it.
  What it adds is what the engine cannot know: the time, the width of words, code
  points for bytes, scrolling, and which text box has GPUI's focus.
- **A panel** implements three traits: the engine's `Host` (draw a state, hear
  what happened) and `Texts` (its words), and the frame's `Looks` (signs, pictures,
  the order of its cards). `ui/panels/media` is the example to copy, see below.
- **The shell runs once** for each compositor. It holds a lock on
  `$XDG_RUNTIME_DIR/she3list-<display>.lock` for as long as it lives; the system
  lets go of it whatever way the process ends. A second start says so and ends with
  status 3. `she3list toggle media`, `open media`, `close`, `status` and `quit` ask the
  running one; the third panel is `time-weather`. One panel is open at a time.
  `status` never tells what was typed.
- **The daemons are not connected yet.** `ui/shell/src/daemons.rs` says where their
  typed clients go, and by what way their messages reach a panel.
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

## The gallery

```sh
nix run .#gallery               # the names of the scenes
nix run .#gallery -- frame      # shows one; stop it with Ctrl+C
```

The window lets keys and presses through. With `SHE3LIST_KEYBOARD=take` it takes
the keyboard, and Escape or a press outside closes it. The scenes called `state-…`
are the sample panel, `state-media-…` the Media panel and `state-time-…` Time and weather;
with the keyboard they can be used, not only looked at. `charts` and `picker` have what
that panel brought to the kit.

## Tests

```sh
# Everything without a compositor:
./dev cargo test -p frame -p gallery -p kit -p kit-core \
    -p media -p media-core -p platform -p sample -p shell \
    -p time-weather -p time-weather-core
./dev cargo build -p gallery --bins --examples
./dev cargo build -p shell
nix develop .#nested -c ui/nested/run            # against a nested Hyprland, about a minute
# Format, clippy and the tests, as packages:
nix build .#checks.x86_64-linux.ui-{format,clippy,tests,beside-daemons}
```

The flake builds the dependencies by themselves and keeps them. The first
`nix build` took 15 minutes on a busy laptop, and one after a small change in
`ui/kit` 25 seconds.

- **Components** are tested with `#[gpui::test]`: what they report, and all of the
  text field.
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
  `SHE3LIST_REFERENCE_TIME`. Without the variable it says that it was skipped. Keep the folder outside the repository.
- **Nested tests** use the host's Hyprland binary inside a sandbox with its own
  D-Bus, `/tmp`, processes and network. `ui/nested/run panel text` runs only those
  two, `STAND=path` tests another build of the stand and `SHE3LIST=path` one of the
  shell. `shell`, `media`, `time-weather`, `once` and `shell-looks` test the shell itself. The driver that types refuses to run
  outside the sandbox.

## A new panel

`ui/panels/media` is the pattern, and `ui/panels/time-weather` shows it with a search that asks
the daemon, a page that is one picture, and time that is worked out. In this order:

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
4. **The panel**, a crate beside it: `ids.rs` its numbers, `said.rs` every sentence,
   `panel.rs` the `Host`, `face.rs` the `Looks`, `source.rs` the trait behind which the
   daemon stands, `pretend.rs` a made-up one, `scenes.rs` a state for every drawing.
   There is one way from a change to the screen, `Media::after`: send what is asked,
   then `redrawn`, which compares the record with what the engine has and answers with
   `Follow`, `Rows` or `Show`.
5. **What the kit lacks** goes into `ui/kit`, with a scene in the gallery.
6. **The gallery**: a line in `ui/gallery/src/scenes.rs` for its states. Compare them with
   the design's drawings in private (`tests/reference.rs`).
7. **Tests of the panel** (`src/tests.rs`): real keys and a real pointer in front of the
   made-up daemon, and random play after which the record, the engine and the screen
   must say the same.
8. **The shell**: a line in `ui/shell/src/panels.rs`, and a script in `ui/nested/tests`.
9. The workspace finds the crates by their folders. Name them in `ui/default.nix`, in the
   commands of this file and the root `README.md`, and give the core `overflow-checks` in
   both profiles of the root `Cargo.toml`.

What to know about the engine before you begin:

- `Act::Follow` changes rows, values, names and what sleeps, but it cannot add a
  command or a tab, and it leaves the field alone on which the marker is. A value that
  the daemon decides must be put there with `Act::Put` (`Media::truth`).
- A field whose value is not a draft but a request has `acts: true`.
- What a panel answers to an effect that waits for no answer comes after everything
  else. Do not compute it from what may have changed by then.
- A panel is not told of what is typed while there are no rows. Look at
  `Engine::search` when a drawing is shown (`Effect::IsShown`).
- When the record chooses another row by itself, send `Act::Keep` with it, or the
  engine goes on showing the row before.
- A command at a row (`Place::Row`) is seen and works only while the marker is on that row.
  A button that every row has, such as the plus of a found place, is a command of the bar
  with a look that hides it there (`CommandLook`).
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

## Charts

GPUI has none. Ours are in `ui/kit/src/chart`, in three layers, and the two lower ones are
plain functions that are tested without a window.

| Layer | Use it for |
|---|---|
| `Scale`, `extent`, `round_step`, `ticks`, `curves`, `Taken` | Values to pixels and back, round steps, a smooth line through points, places for numbers that do not touch. |
| `Mark`, `Drawing`, `Fitted` | A picture of your own, as a list of areas, lines, words and signs. The list is made by a plain function, so that a test can read what is drawn. `Fitted` shows it smaller where there is no room. |
| `Chart` with `ChartData` | One value over time, ready to use: Battery's history is meant to be this. |

`Chart` can draw: one value along one axis, as a line or as a ground; a smooth line that
never goes beyond the values on either side of it; gaps where nothing is known; colours by
height; guides across and names below; the numbers at the points you name, left out where they would touch;
one marker. It has a name and a value for a screen reader and reports the hand and the pointer;
`ChartData::plan` says which value is under them.

It cannot draw, or does not:

- two lines in one chart, or two scales. `trace` and `Scale` give the lines for a drawing of
  your own;
- bars, except one by one with `low_high`, and no pies or stacked areas;
- axes that are not linear, and dates: the panel chooses what stands at the bottom and what
  it is called;
- zooming, scrolling and values that move by themselves to where they belong;
- colours that flow into each other. Paint comes in bands with sharp edges;
- pictures under a cut (`Mark::Within`), and cuts other than between two heights: GPUI only
  cuts to rectangles;
- a very long history: every point is a piece of the line. It was tried with up to 60
  points; thin out a longer one, or measure it first.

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

## Gaps still open

| Gap | What it needs |
|---|---|
| Closing with Escape from the list | A question for the owner. In the list the engine keeps Escape: it folds the page, and after that does nothing. Only an empty search, or a panel without rows, passes it on to the shell. `shell.sh` has it as a canary. |
| Multi-line editor | A note is shown in lines, and written on one line with `¶` for the ends. The buffer handles one line. Needs wrapped layout, moving by line, and scrolling to the caret. Several times the work of the single-line field. |
| The fans' curve | `ui/sample/src/vents.rs` still draws it by itself. It could be made with `kit::chart`. |
| The Media panel's daemon | It has a made-up one. `ui/panels/media/SPECS.md` says which message becomes what, and what `bar-daemon` lacks. |
| The daemon of Time and weather | Made up too. Its `SPECS.md` has what `bar-daemon` and `bar-location-daemon` lack: the next change of a clock, the offset of a found place, readings that can be missing, errors that can be told apart. |
| Settings of panels | Nobody keeps them. Media forgets "Show short sounds" when the shell ends. |
| Toasts on the screen | The kit draws one (`kit/src/toast.rs`). No window shows it yet. |
| The log of all panels | A panel asks for it with `FrameEvent::OpenLog`; the shell only writes that down. |
| Telling that a draft was lost | `FrameEvent::DraftLost` reaches the shell, which only writes it down. See question 1 in `ui/kit-core/ENGINE.md`. |
| Dragging the scrollbar | The design has an indicator only. |
| Light colours | The design has none. |
| Input methods that read or delete the text around the caret | GPUI does not pass it on (`input_methods_cannot_see_the_text_around`). |
| Wiping secrets from memory | The field keeps them in ordinary strings, and so does GPUI on the way to it. |
| A screen reader | Roles and labels are set. Nobody has tried it. |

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
open. A press outside closes it; so does Escape in the empty search (press Up on
the first row to get there).

1. Work the Media panel and the sample (the first button) by keyboard alone. `ui/kit-core/ENGINE.md` has the rules,
   and its section 14 the questions that only its owner can answer by trying.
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
./dev cargo test --no-fail-fast -p frame -p gallery -p kit -p kit-core \
    -p media -p media-core -p platform -p sample -p shell \
    -p time-weather -p time-weather-core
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
