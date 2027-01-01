# How a component is written

A component takes plain data, draws it, and reports what was pressed. It decides nothing.
What it is, it says in one place, `describe`, and everything else that is known of it is
read from there: what assistive technology is told, what it reports, what the tests see of
it, and [COMPONENTS.md](COMPONENTS.md).

## In this order

1. Look into [COMPONENTS.md](COMPONENTS.md) whether there is one already that does it.
2. Take the file from the table below and copy how it is made. Its parts always come in
   this order: the data, the component, `new`, `impl Component`, `impl RenderOnce`.
3. Name the fields after [WORDS.md](WORDS.md). Every public thing has a comment. What
   the component is for is a sentence in its `PURPOSE`.
4. Write `describe`, its parts first and itself last. It is a pure function: no window, no
   time, nothing that the data does not say. What it reports is said there too:
   `.reports(Reports::Press(Part::…))`, and `.with_line(id)` or `.with_picture(id)` for what
   the hand drags on. If several fields lie on one picture, each place where the hand takes
   one of them is a `Kind::Track` that reports a `Reports::Piece`.
5. In `render`, ask `Self::said(&data)` before the data is used up, and put it on the
   element: `said.put_on(element, Some(&self.reporter))`. What is told of or reports something
   needs an element with an id. All else goes through `said.put_plain(element)`. A part is
   found with `said.at(Part::…)` or `said.part(…)`, and `said.track(&reporter)` is laid over
   the line that is dragged.
6. Add it to `components()` in [declare.rs](src/declare.rs). A file without a component
   goes to `NO_COMPONENTS` there, with what it holds.
7. Show it in a scene of `ui/gallery/src/scenes.rs`, with data that is made up, and name
   the scene in `SCENES`. `GALLERY_KEEP=1 ./dev cargo test --locked -p gallery --test
   screenshots` takes its picture. Look at it.
8. Test what it says in `tests/declared.rs`, and what it reports in `tests/components.rs`.
9. Write COMPONENTS.md again:
   `KIT_KEEP=1 ./dev cargo test --locked -p gallery --test components`

A function of a panel that draws the data of a component by itself does step 5 as well, with
`Slider::said(&data)` or whichever it is. Then it is told and tested as the component is.

## Which one to copy

| It is … | Kind | Copy |
|---|---|---|
| something that is pressed | `Button` | [button.rs](src/button.rs). For most it is enough to use `Button`. |
| on or off | `Switch` | [switch.rs](src/switch.rs) |
| one of several | `Choice`, with an `Option` for each | [choice.rs](src/choice.rs), or [tiles.rs](src/tiles.rs) if each is a picture |
| a value that is dragged | `Slider` | `Slider` in [slider.rs](src/slider.rs), or `Grips` in [vessel.rs](src/vessel.rs) if its picture has other fields on it too |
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
compiler then names the places that have to know it. Look at `put_on` by hand: a value or a
position is told there.

## The rules, and what holds them

| Rule | What holds it |
|---|---|
| Every component is declared, and every other file says what it holds. | `every_component_is_declared` in `tests/rules.rs` |
| Fields keep to WORDS.md, with the type that is there. | `fields_keep_to_the_words`, the same file |
| Every component has a test. | `every_component_has_a_test`, the same file |
| Only `declare.rs` gives an element a role, a name and a press. | Clippy, with `ui/clippy.toml` |
| A component draws only parts that it described. | `Described::part` and `Described::at` stop a debug build. |
| A component names scenes that are there and show it. | `every_component_has_a_scene` and `a_component_is_in_each_scene_that_it_names` in `ui/gallery/tests/components.rs` |
| COMPONENTS.md is what the components say. | `the_index_says_what_the_components_say`, the same file |
| Nothing sleeps without a reason. | The compiler: what can sleep holds an `Option<Reason>`, and nothing else for it. |
| A reason has at most 8 words. A name that is filled in counts as one. | The compiler: `because!` in [reason.rs](src/reason.rs) takes no longer one. What is put together while the program runs, the next test finds. |
| A reason is made with `because!`. | The compiler, and Clippy for what the macro and the frame call. |
| The reason is the panel's own, and a proper one. | `what_sleeps_in_a_scene_says_why` in `ui/gallery/tests/told.rs`. The tests of each panel ask the same after every step, with `frame::unsaid::nothing_unsaid`. |
| What is told is what was put on, and nothing else. | `what_is_told_is_what_was_put_on`, the same file, and `tree::apart` after every step of a panel's tests |
| Everything that is told has a name, and no two in a scene have the same. | `everything_has_a_name_of_its_own`, the same file |
| A scene looks as it did. | `ui/gallery/tests/screenshots.rs` |

A failure says which file it is about and what to do. What a component says while it is drawn,
the tests read from [drawn.rs](src/drawn.rs). Nothing is kept there unless a test watches.

## What goes wrong easily

- **Two things with one id.** GPUI stops a debug build when two things that assistive
  technology is told of have the same id in the same place. Two
  controls of one kind can stand on one screen, so a part needs the number of the field in
  the id of an element around it, and its own in its id.
- **Two things with one name.** Who only hears them cannot tell them apart. What tells a row
  from another one of that name is in its `note`, and is told with its name. The buttons on it
  name the thing: "Save Lisbon, Portugal". An option goes by what is chosen and its own name.
- **A component inside another** is no part of it. A button on a row describes itself. A
  part is what the component draws by itself, such as the tick of a row.
- **What reports presses does so while it sleeps.** What a press on it does is for the engine
  to say. So never leave `.reports(…)` away because something sleeps.
- **A reason comes from above.** The kit has no sentence of its own for it, and there is none
  that says nothing. Whoever puts a thing to sleep knows why:
  `asleep: Some(because!("Nothing is chosen").into())`, or
  `Reason::new(because!("{} is not joined"), [&name])`. A panel gives the engine a label
  instead, made with `Words::why` or `Words::why_of`.
- **What is in a field sleeps with it.** A value that is drawn in a field takes the reason of
  the field, also if a part of it has one of its own.
- **A name is told even if it is not drawn.** A button that is only a sign has one.
- **A secret** is described with the number of its letters, also while they are shown. It is a
  `Typed::Secret`, which has no place for more.
- **Nothing is told twice.** A `Field` is told only if words stand in it: else what stands
  there has its name and its reason. A `Search` is not told, the text in it is.
- **Behind a question** nothing is told but the status line, because nothing there can be
  pressed. `Frame` and `put_on` see to that.
- **A press goes to the uppermost thing only**, the pointer is told to all that lie under
  it. `put_on` sees to both, so no component listens by itself. A
  press by assistive technology goes straight to the reporter. Only `TextField` hears the
  mouse by itself, because it has to know between which letters that is.
- **Assistive technology is not told of `Words`, `Holder`, `Ornament` and `Track`**, nor of
  where the marker of the keyboard is. GPUI cannot say that something sleeps, is at work or is
  wrong: that is told in words, as the description, with the reason last.

What the engine expects of a panel is another matter: see "What to know about the engine
before you begin" in [ui/README.md](../README.md#a-new-panel).
