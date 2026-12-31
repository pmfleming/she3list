# The user interface

The shell is written with [GPUI](https://crates.io/crates/gpui), Rust and Wayland
layer-shell windows on Hyprland.

| Folder | What it is |
|---|---|
| `design/` | Tokens, icons and the font, and where they come from. |
| `ui/platform` | Everything between GPUI and Hyprland: bars, panels, the keyboard, global shortcuts, monitors. |
| `ui/kit` | The components. Plain data in, events out. |
| `ui/gallery` | Every component in every state with made-up data, the screenshot tests and the canaries. |
| `ui/nested` | Tests against a real Hyprland that runs without a screen, cut off from the desktop. |
| `checks/neighbour` | Stands in for the daemons until they are in the workspace. Then delete it. |

## How the pieces fit

```text
design/ ──build.rs──► kit ──events──► kit-core (decides) ──plain data──► kit
                       │
gallery, shell ────────┼──► platform ──► GPUI, Hyprland
```

- **The kit does not decide.** It draws what it is given and reports what was
  pressed, pointed at or typed. What a press means, where the focus goes, drafts
  and modes belong to `kit-core`. `ui/kit/src/seam.rs` lists what has to be
  connected, type by type.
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
here, so a new crate under `ui/` must be added to its list.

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
   runs has no tokio in it. `--workspace` is for checking.
3. The shell's zbus keeps `default-rt`: without tokio, it is the only runtime zbus
   has.

## The gallery

```sh
nix run .#gallery               # the names of the scenes
nix run .#gallery -- frame      # shows one; stop it with Ctrl+C
```

The window lets keys and presses through. With `SHE3LIST_KEYBOARD=take` it takes
the keyboard, and Escape or a press outside closes it.

## Tests

```sh
./dev cargo test -p kit -p platform -p gallery   # everything without a compositor
./dev cargo build -p gallery --bins --examples
nix develop .#nested -c ui/nested/run            # against a nested Hyprland, about a minute
nix flake check                                  # format, clippy and the tests, as packages
```

The flake builds the dependencies by themselves and keeps them. The first
`nix build` took 15 minutes on a busy laptop, and one after a small change in
`ui/kit` 25 seconds.

- **Components** are tested with `#[gpui::test]`: what they report, and all of the
  text field.
- **Screenshots** need no compositor and no graphics card. GPUI draws each scene
  on the processor (Mesa's lavapipe, chosen by the flake) and the test compares it
  with `ui/gallery/pictures`. After a change that is meant to be seen:
  `GALLERY_KEEP=1 ./dev cargo test -p gallery --test screenshots`, then look at the
  pictures that changed before you commit them. A new Mesa may move a few pixels.
  `nix flake check` has no fonts but ours, so it also finds a character that
  Roboto Flex lacks.
- **Nested tests** use the host's Hyprland binary inside a sandbox with its own
  D-Bus, `/tmp`, processes and network. `ui/nested/run panel text` runs only those
  two, `STAND=path` tests another build. The driver that types refuses to run
  outside the sandbox.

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
| A text field, a scrollbar, tabs | `kit/src/{text_field,buffer,scroll,tabs}.rs` | `no_new_elements` |

One thing is Hyprland's: it offers the same global shortcut to two programs and
sends each press to both, though the protocol promises an error (`shortcuts.sh`,
"the second copy"). The shell must see to it that it runs once.

These have no test, so look at them when GPUI moves:

- Each surface joins the focus grab in its own commit, the panel first, after two
  drawn frames (`panel.rs`, `grab.rs`). Otherwise the panel may not get the keyboard.
- Focus events reach only the active window, so the text field notices by itself
  while drawing that it lost the focus (`was_focused`).
- GPUI hands over Tab as text when nobody used the key; the field ignores it.

## Gaps still open

| Gap | What it needs |
|---|---|
| Multi-line editor | The buffer handles one line. Needs wrapped layout, moving by line, and scrolling to the caret. Several times the work of the single-line field. |
| Charts, ring gauges | Nothing in GPUI. Draw with `canvas`, as `Work::Running` does. |
| Slider, number stepper, segmented choice, icon picker | Not built. Rows, buttons and the scroll area are there to build them from; the seam already has the parts `Less`, `More` and `Option`. |
| Contents of questions and sheets, toasts | Only the place is there: `Frame::over`. |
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
hyprctl eval 'hl.bind("SUPER + F9", hl.dsp.global("she3list-stand:panel"))'
SHE3LIST_KEYBOARD=take target/debug/examples/stand run
```

The panel now takes the keyboard while it is open. Escape closes it.

1. Type with the real keyboard, also dead keys and an input method if you use one.
2. Press outside. The window there gets the keyboard back.
3. Plug a monitor in and out. It gets a bar, and loses it.
4. Plug a mouse in. Its first press counts.
5. Lock and unlock the screen. The bar still answers, and `top` shows the program idle.
6. Suspend and wake. Look for black or garbled windows.
7. Look at the text at the laptop's own scale.

Then `target/debug/examples/stand quit` and
`hyprctl eval 'hl.unbind("SUPER + F9")'`.

## Upgrading

The project follows upstream. `Cargo.toml` has ordinary requirements; `Cargo.lock`
and `flake.lock` record what was built.

```sh
nix flake update                   # the newest stable Rust, Hyprland tools, Mesa
./dev cargo update                 # the newest versions the requirements allow
./dev cargo test -p kit -p platform -p gallery --no-fail-fast
./dev cargo build -p gallery --bins --examples
nix develop .#nested -c ui/nested/run
```

For a new GPUI release with breaking changes, raise `gpui` and `gpui_platform` in
the top `Cargo.toml` first, and `rust-version` with the Rust version GPUI asks for.

What a failure means:

| Fails | Meaning |
|---|---|
| Compiling `platform` | GPUI's window or platform interface changed. |
| Compiling `kit` | GPUI's elements, text or input handling changed. |
| `canary`, or a nested check called "canary" | Good news: a workaround has become unnecessary. |
| `screenshots` | Something looks different. Compare the pictures in `target/tmp/gallery`. |
| `no_tokio` | A dependency brought tokio in. |
| `bus` with `--workspace` only | A daemon's features reached the shell's zbus. |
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
