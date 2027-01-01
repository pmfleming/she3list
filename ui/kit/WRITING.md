# How a component is written

A component takes plain data, draws it, and reports what was pressed. It decides nothing.
What it is, it says in one place, `describe`, and everything else that is known of it is
read from there: what assistive technology is told, what a press reports, and
[COMPONENTS.md](COMPONENTS.md).

## In this order

1. Look into [COMPONENTS.md](COMPONENTS.md) whether there is one already that does it.
2. Take the file from the table below and copy how it is made. Its parts always come in
   this order: the data, the component, `new`, `impl Component`, `impl RenderOnce`.
3. Name the fields after [WORDS.md](WORDS.md). Every public thing has a comment. The one
   over the component begins with a sentence that says what it is for.
4. Write `describe`, its parts first and itself last. It is a pure function: no window, no
   time, nothing that the data does not say.
5. In `render`, take what it says before the data is used up, and put it on what answers to
   the hand: `said.put_on(element, Some(&self.reporter))`. A part is found with
   `said.at(Part::…)`.
6. Add it to `components()` in [declare.rs](src/declare.rs). A file without a component
   goes to `NO_COMPONENTS` there, with what it holds.
7. Show it in a scene of `ui/gallery/src/scenes.rs`, with data that is made up, and name
   the scene in `SCENES`. `GALLERY_KEEP=1 ./dev cargo test --locked -p gallery --test
   screenshots` takes its picture. Look at it.
8. Test what it says in `tests/declared.rs`, and what it reports in `tests/components.rs`.
9. Write COMPONENTS.md again:
   `KIT_KEEP=1 ./dev cargo test --locked -p kit --test documents`

## Which one to copy

| It is … | Kind | Copy |
|---|---|---|
| something that is pressed | `Button` | [button.rs](src/button.rs). For most it is enough to use `Button`. |
| on or off | `Switch` | [switch.rs](src/switch.rs) |
| one of several | `Choice`, with an `Option` for each | [choice.rs](src/choice.rs), or [tiles.rs](src/tiles.rs) if each is a picture |
| a value that is dragged | `Slider` | `Slider` in [slider.rs](src/slider.rs) |
| a number with buttons | `Number` | [stepper.rs](src/stepper.rs) |
| several fields that are one value | `Address`, with its parts | [address.rs](src/address.rs) |
| a text that is typed | `Text` | None: use `TextField`. |
| a line of a page | `Field` | None: put the value into a `FieldRow`. |
| a picture that says something | `Picture` | `Chart` in [chart/graph.rs](src/chart/graph.rs) if the hand is used on it, `Artwork` in [picture.rs](src/picture.rs) if not |
| something that comes up by itself | `Message` | [toast.rs](src/toast.rs) |
| words to read | `Words` | `ReadLine` in [lines.rs](src/lines.rs) |
| a place for other things | `Holder` | `Shelf` in [page.rs](src/page.rs) |
| only to be seen | `Ornament` | [ring.rs](src/ring.rs) |

There is one list, one line of tabs, one question and one status line in a panel, and the
kit has them. If nothing fits, `Kind` gets a new one. It holds everything that has to be
known of such a thing, and `Kind::role` says what it is for assistive technology. The
compiler then names every place that has to know it.

## The rules, and what holds them

| Rule | Test |
|---|---|
| Every component is declared, and every other file says what it holds. | `every_component_is_declared` in `tests/rules.rs` |
| Role, name and state are told only by `declare.rs`, and so is a press. | `only_declare_rs_says_what_a_thing_is`, the same file |
| A component describes itself in `describe` and nowhere else. | `a_component_says_all_of_itself_in_describe`, the same file |
| Fields keep to WORDS.md, with the type that is there. | `fields_keep_to_the_words`, the same file |
| Every component has a test. | `every_component_has_a_test`, the same file |
| Every component has a scene, and the scene is there. | `every_component_has_a_scene` in `ui/gallery/tests/components.rs` |
| COMPONENTS.md is what the sources say, and each component says what it is for. | `components_md_is_what_the_sources_say` in `tests/documents.rs` |
| Nothing sleeps without a reason. | No test: what can sleep holds an `Option<Reason>`, and nothing else for it. |
| A reason has at most 8 words. A name that is filled in counts as one. | No test: `because!` in [reason.rs](src/reason.rs) does not compile a longer one. |
| A reason is made with `because!`. | `a_reason_is_made_with_because_only` in `tests/rules.rs` |
| The reason is the panel's own, and short enough also if it is made of two sentences. | `what_sleeps_in_a_scene_says_why` in `ui/gallery/tests/told.rs`. The tests of each panel ask the same after every step, with `frame::unsaid::nothing_unsaid`. |
| Everything in a panel that assistive technology is told of has a name. | `everything_in_a_panel_has_a_name` in `ui/gallery/tests/told.rs` |
| A scene looks as it did. | `ui/gallery/tests/screenshots.rs` |

A failure says which file it is about and what to do. The tests read the sources as
`cargo fmt` lays them out.

## What goes wrong easily

- **Two things with one id.** GPUI stops a debug build when two things that assistive
  technology is told of have the same id in the same place. Put the `id` of the data into
  the id of the element: `.id(("option", option.id))`.
- **A component inside another** is no part of it. A button on a row describes itself. A
  part is what the component draws by itself, such as the tick of a row.
- **What sleeps still reports presses.** What a press on it does is for the engine to say. So
  never leave `.reports(…)` away because something sleeps.
- **A reason comes from above.** The kit has no sentence of its own for it, and there is none
  that says nothing. Whoever puts a thing to sleep knows why:
  `asleep: Some(because!("Nothing is chosen").into())`, or
  `Reason::new(because!("{} is not joined"), &[name])`. A panel gives the engine a label
  instead, made with `Words::why` or `Words::why_of`.
- **What is in a field sleeps with it.** A value that is drawn in a field takes the reason of
  the field, also if a part of it has one of its own.
- **A name is told even if it is not drawn.** A button that is only a sign has one.
- **A secret** is described with its dots, and `Kind::Text` says that it is one. Nobody
  passes the value on.
- **A press goes to the uppermost thing only**, the pointer is told to all that lie under
  it. `put_on` sees to both, so no component listens by itself.
- **Assistive technology is not told of `Words`, `Holder` and `Ornament`.** GPUI also cannot
  say that something sleeps: the reason is told as its description.

What the engine expects of a panel is another matter: see "What to know about the engine
before you begin" in [ui/README.md](../README.md#a-new-panel).
