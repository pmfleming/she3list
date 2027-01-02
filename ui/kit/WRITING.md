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
   `.reports(Reports::Press(Part::…))`, and for what the hand drags on one of
   `.with_line(id)`, `.with_picture(id)` and `.with_places(id)`. How it stands is a `State`, or
   `.says(words)`: see [A new state, and a new kind](#a-new-state-and-a-new-kind).
5. In `render`, ask `Self::said(&data)` before the data is used up, and put it on the
   element: `said.put_on(element, Some(&self.reporter))`. What is told of or reports something
   needs an element with an id. All else goes through `said.put_plain(element)`. A part is
   found with `said.at(Part::…)` or `said.part(…)`, and `said.track(&reporter)` is laid over
   the line that is dragged. What `said.track_in(&reporter, places)` is laid in needs an id with
   the number of the field, as in `Grips`: the places have only their own number, and where two
   such components lie on one picture a press is lost without it. What reports nothing has no `reporter`: give `None`.
6. Name it in the `COMPONENTS` of its file, and a new file in `components()` in
   [declare.rs](src/declare.rs). A file without a component says at its head
   `//! No component: it holds …`.
7. Show it in a scene of `ui/gallery/src/scenes.rs`, with data that is made up, and name
   the scene in `SCENES`. `GALLERY_KEEP=1 ./dev cargo test --locked -p gallery --test
   screenshots` takes its picture. Look at it.
8. Test what it says in the file of `tests/declared` that is called as its own, and what it
   reports in `tests/components.rs`.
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
| several things on one picture, each with its own press | `Things`, with a `Thing` for each | None in the kit: see [A panel's own picture](#a-panels-own-picture). |
| something that comes up by itself | `Message` | [toast.rs](src/toast.rs) |
| words to read | `Words` | `ReadLine` in [lines.rs](src/lines.rs) |
| a place for other things | `Holder` | `Shelf` in [page.rs](src/page.rs) |
| only to be seen | `Ornament` | [ring.rs](src/ring.rs) |

There is one list, one line of tabs, one question and one status line in a panel, and the
kit has them.

## A new state, and a new kind

**How a thing stands** is a `State` only if things of several panels can stand so. Then it
gets its words in `State::told`, and every panel says it alike. What one panel alone knows,
it says itself: `.says("Not known")` on what it describes, or the words in the data of the
component, such as `RowData::says`. They come from the panel's own words, and never from the
kit. So no panel needs a new state for itself.

**If no kind fits**, `Kind` gets a new one. It holds everything that has to be known of such
a thing. The compiler names all the places that have to know it, for none of them has a `_`:

- `Kind::role`, `Kind::name` and `Kind::stand` in [declare.rs](src/declare.rs): what it is for
  assistive technology, what it is called, and its value, whether it is on or chosen, and its
  place among others. `put_on` and the tests take all of it from there;
- `stands_for_a_field` in `ui/frame/src/unsaid.rs`: whether it tells of a field of the engine.

One place the compiler does not name: if its parts are called only what they are in it, as an
option is, give their role to `named` in `tests/tree/mod.rs`. Else two of them that stand in
different groups look like one name.

A new way to report, in `Reports`, is named by the compiler too: in
[declare/said.rs](src/declare/said.rs), which puts it on, and in the test that writes
COMPONENTS.md.

## A panel's own picture

What only one panel has is no component. The panel draws it itself, and says of it what a
component would. Copy [vents.rs](../sample/src/vents.rs): `own` at its end is all of it. It
comes to the frame as a `Pictured`, and there is no other way. The places for it in `Looks`
are `own` for a field of the panel's own kind, `still` and `scene` for what is no field, and
`whole` for what takes the place of a page.

1. Look whether a component does it. `Pictured::component(Seek::new(data, reporter))` gives
   that back, as [the Media panel](../panels/media/src/face.rs) does. It says all by itself.
2. Describe it: `Described::new(Kind::Picture { name, value })`. The name is
   `self.told_as(field)`, and the value is a sentence, or a few words, with what is to be seen.
   `told_as` gives the name of the field, which the status line has in its sentences too:
   "Time unchanged". A panel gives another one there only if something else on the screen has
   that name, as the tab "Time" has in [Time and weather](../panels/time-weather/src/face.rs).
3. Give it the reason that `own` was called with, `.asleep(asleep)`, also if it never
   sleeps today.
4. Say what it reports. The field itself is `.reports(Reports::Press(Part::Field(id,
   Spot::Whole)))`. Then one of these, if the hand can do more:

   | The hand | Described with | Drawn with |
   |---|---|---|
   | takes hold anywhere on it | `.with_picture(id)` | `own.track()` over all of it |
   | takes hold only at some places, and there may be other fields beside them | `.with_places(id)` | `own.track_in(places)` |
   | presses one of several things on it | `.with_things(id, things)`, each a `Kind::Thing` with its name, and a `Kind::Things` around them in place of `Kind::Picture` | `own.things(places)`, in the order of the things and over `own.track()` |

   The places are `Bounds` or an `Area`, counted from what they are laid in.
5. Give it back: `Pictured::new(described, Some(reporter), |own, window, cx| …)`. The function
   makes a `Div` without an id and lays over it what the table says. What reports nothing has
   `None` for a reporter. `Pictured::several` puts some of them in one, `.within(…)` gives one
   its place, and `Pictured::nothing()` is for when there is nothing to see.

It says all this when it is drawn, and not before. A `Pictured` that was made and not given
back says nothing, and the field is missed.

What holds it: a field of the engine that is on the screen and that nobody told of, or whose
reason was kept back, is found by `frame::unsaid::nothing_unsaid`, which the tests of each
panel ask after every step. Nothing finds a picture that is no field and comes as
`Pictured::nothing()`, or a value that says something else than the picture shows. Read those.

## Nothing is saved by a button

Nothing is saved by a button. A value is saved by Enter and Tab, and by every control that acts at
once. An open field that is left by a press elsewhere is given up, on purpose: the owner decided
that on 2 January 2027.

| What it is | When it is saved |
|---|---|
| a switch, an option that is pressed, the − and + of a number | At once, with the press. |
| a value that is dragged | When the hand lets go. |
| a number, a text, an address, and whatever the arrow keys have moved | With Enter, Tab or Shift Tab. |
| the same, after Esc or a press elsewhere | Not at all: the field has its old value back. |

After a press elsewhere the status line says so: "Name unchanged" (EDIT-4 in
[ENGINE.md](../kit-core/ENGINE.md)). Only after a press on a switch it does not. That clears the
sentence at once, and only the panel is told, by `Effect::DraftLost` (Q1 there).

So a page has no "Save", no "Apply" and no "Done", and no button that says it in other words.
One panel still has one: see below.

- **A button does something**: it locks, connects, plays or removes. It is named after that.
- **A guard is no save button.** A question before something that is hard to take back, or a much
  louder level that waits for Enter, stands only where that danger is.
- **The fields of a question are one form.** They are not saved one by one: what the question is
  about needs them all, as a code and a name are needed to pair. A question that would only store
  them is a page with fields.

One panel does not keep to this yet: **Time & Weather still has a save button.** A city that was
looked up goes into the list with "Save Lisbon, Portugal" or "Save" on its row, or Alt A. These
buttons are to go.

## The rules, and what holds them

| Rule | What holds it |
|---|---|
| Every component is declared, and every other file says what it holds. | `every_component_is_declared` in `tests/rules.rs` |
| Fields keep to WORDS.md, with the type that is there. | `fields_keep_to_the_words`, the same file. It reads every public field of every file, the names of variants, and what the methods of a component are called and take. A word with the right type that means something else is found by nothing. |
| What is in WORDS.md as a word that is no share, or as a `bool` of its own, means what the line says. | Nothing. The test asks for the line, and who reads it has to agree. |
| Every component has a test that draws it or asks what it says. | `every_component_has_a_test`, the same file. Whether the test asks enough, nothing says. |
| Only `declare.rs` gives an element a role, a name and a press. | Clippy, with `ui/clippy.toml`, in every crate below `ui`. `tests/closed.rs` tries each path that is closed, and names the files that may open them. What a new GPUI adds is found by nobody: the head of `ui/clippy.toml` says where to look. |
| A component draws only parts that it described. | `Described::part` and `Described::at` stop a debug build. What it drew without saying so at all is found by no test. |
| A component names scenes that are there and show it. | `every_component_has_a_scene` and `a_component_is_in_each_scene_that_it_names` in `ui/gallery/tests/components.rs` |
| COMPONENTS.md is what the components say. | `the_index_says_what_the_components_say`, the same file |
| Nothing sleeps or is locked without a reason. | The compiler for `asleep` and `locked`, which are an `Option<Reason>`. A `bool` beside it that means the same is found by `fields_keep_to_the_words`, unless it has a line in WORDS.md. |
| A reason has at most 8 words. A name that is filled in counts as one, and a word with a hyphen as two. | The compiler: `because!` in [reason.rs](src/reason.rs) takes no longer one. What is put together while the program runs, `nothing_unsaid` finds in a test that has it on the screen. A sentence that is filled in as a name is found by nothing. |
| A reason is made with `because!`. | The compiler, and Clippy for what the macro and the frame call. |
| The reason is the panel's own, and a proper one. | `what_sleeps_in_a_scene_says_why` in `ui/gallery/tests/told.rs`. The tests of each panel ask the same after every step, with `frame::unsaid::nothing_unsaid`. |
| A field that is on the screen is told of, with its reason, also if the panel draws it. | `nothing_unsaid`, after every step of a panel's tests |
| Nothing is saved by a button: a value is saved by Enter and Tab, and by every control that acts at once. A press elsewhere gives it up. | That Enter, Tab, a press on the value and the hand that lets go save it, and that a press elsewhere does not: the engine. That no button does: nothing. Read what the buttons are called, and what they do. |
| A secret gives no letter away. | The compiler: a `Typed::Secret` holds a number. That a secret comes as one, `a_secret_note_gives_no_letter_away` in `ui/frame/tests/asleep.rs` asks of the frame, and nothing asks it of a picture of the panel's own. |
| A sign on a row says what it is. | The compiler asks for the words, and a debug build stops if they are empty. |
| What is told is what was put on, and nothing else, one for one and in all its parts. | `what_is_told_is_what_was_put_on` in `ui/gallery/tests/told.rs`, and `tree::apart` after every step of a panel's tests |
| Everything that is told has a name, and no two in a scene have the same. | `everything_has_a_name_of_its_own` in `ui/gallery/tests/told.rs` |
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
  name the thing: "Remove Lisbon, Portugal". An option goes by what is chosen and its own name.
- **A component inside another** is no part of it. A button on a row describes itself. A
  part is what the component draws by itself, such as the tick of a row.
- **What reports presses does so while it sleeps.** What a press on it does is for the engine
  to say. So never leave `.reports(…)` away because something sleeps.
- **A reason comes from above.** The kit has no sentence of its own for it, and there is none
  that says nothing. Whoever puts a thing to sleep knows why:
  `asleep: Some(because!("Nothing is chosen").into())`, or
  `Reason::new(because!("{} is not joined"), [&name])`. A panel gives the engine a label
  instead, made with `Words::why` or `Words::why_of`. What may not be used at all, or is only
  to be read, has its reason in `locked`, and it is told and shown in the same way.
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
