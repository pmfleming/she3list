# The words of the kit

One word and one type for each idea that more than one component has. A new component
takes its field names from here. What the engine calls a row, a page, the marker and a
draft is in `ui/kit-core/ENGINE.md`, section 1. Its public fields keep away from the words that
are not used here, but their types are its own. `tests/rules.rs` reads the tables and holds
the fields to them; how a component is written is in [WRITING.md](WRITING.md).

## Words

The type is that of a public field, in a struct or in an enum. A field that may be missing
has it in an `Option`. It holds in every file of the kit, also in one without a component.

| Word | Type | What it says |
|---|---|---|
| `id` | `Id` | The caller's number for the thing. It comes back in the `Part` that is reported, which the component makes. |
| `name` | `SharedString` | What the thing is called, in a few words. It is drawn, or told to assistive technology, or both. |
| `value` | `SharedString` | How it stands, in words: "50%", "2:30". |
| `text` | `SharedString` | A sentence, or a few words that are no name. |
| `note` | `SharedString` | A few quiet words beside the name or the value. |
| `share` | `f32` | How much of a whole, from 0 to 1: of a line, of a time, of what is full. Its comment says of what. |
| `values` | `Vec<(f64, SharedString)>` | Several of its values in words, each at its place along the line. |
| `parts` | `[SharedString; 5]` | The pieces of one value that are edited one by one, as the numbers of an address. |
| `ticks` | `Vec<(f32, SharedString)>` | Places along a line, each with its word. |
| `guides` | `Vec<(f64, SharedString)>` | Lines across a chart at these heights, each with its word at the left. |
| `mark` | `SeekMark` | A place on a line that stands out. |
| `time` | `SharedString` | A time of day, or a length of time, as it is read. |
| `sign` | `Sign` | One of the design's line signs. It takes the colour of the text. |
| `icon` | `Icon` | What stands for the thing: a sign or a coloured picture. |
| `signs` | `Vec<(Sign, SharedString, Tone)>` | Signs that say what else the thing is, each with what it says and in the colour of its tone. |
| `number` | `SharedString` | Which one in a row of several it is, as it is drawn: "1". |
| `tells` | `Tells` | What a tab has to tell while another one is open. |
| `art` | `Art` | One of the design's coloured pictures. |
| `cover` | `Cover` | The picture of a piece, or the sign of its kind. |
| `pieces` | `Vec<Piece>` | What the picture over a page or a question is made of, from left to right. |
| `hue` | `Hue` | The colour of the thing itself. It means nothing else. |
| `tone` | `Tone` | How something sounds: plain, done, waiting, failed, at work, or a reason. |
| `lamp` | `Tone` | A small light in the colour of this tone. |
| `state` | `SharedString` | How a thing stands, in a few words under its name. |
| `key` | `SharedString` | The key that presses it, as it is drawn: "D" for Alt D, "F5", "↵". |
| `keys` | `Vec<KeyPart>` | The keys that do something together, and what they do, from left to right. |
| `asleep` | `Reason` | Why it cannot be used now. If there is none, it is awake. What reports presses does so also while it sleeps. |
| `locked` | `Reason` | Why it may not be used at all, or can only be read among things that can be set. If there is no reason, it is not locked. |
| `away` | `bool` | The thing is out of reach, and fades. A picture that says so of a thing is `Piece::Away`. |
| `gone` | `bool` | The thing, or whose it is, is gone. It is only here because it is the chosen one. |
| `buttons` | `Vec<ButtonData>` | Its buttons, from left to right. |
| `busy` | `bool` | It is at work, and nobody knows for how long. |
| `lit` | `bool` | Alt is held, so the keys light up. |
| `moving` | `bool` | The place on its line moves on by itself now. Large figures that do so are `Figures::Moving`, and a line along which something flows is `Flow::Moving`. |
| `enter` | `bool` | Enter presses it now. |
| `editing` | `bool` | The keys go to it, or the hand has it. Where it has several parts, it holds which one of them. |
| `invalid` | `bool` | What it says cannot be so, or was not saved. Where it has several parts, it holds which one is invalid. |
| `marked` | `bool` | The marker of the keyboard is on it. |
| `chosen` | `Id` | Which one of a set it is. There is at most one. |
| `reporter` | `Reporter` | Who hears of presses. |

`asleep` is the only word for what cannot be used *now*, and `locked` the only one for what may
not be used at all. Each always holds the reason. A reason has at most 8 words; a name that is filled
in counts as one, and there is no lower limit. A hyphen joins no words: "far-off" is two.
`because!` makes it, and counts its sentence while the program is compiled. What only the running
program puts together, which is a reason inside another one and a sentence in other words, is counted
when it is made, and found by `frame::unsaid::nothing_unsaid` in a test that has the thing that
sleeps. A sentence that is filled in as a name counts as one word, and nothing finds it: use
`Reason::within`.

## Words that look alike and are not one idea

| Word | What it says |
|---|---|
| `on` | Whether a button that stays down is down. |
| `position` | How a switch stands. It can also be mixed or unknown. |
| `Trouble::Saving`, `State::Saving` | What is under way with a field is that it is being saved. It is no more than that, and `busy` would not say it. |
| `Tone::Busy` | The tone of words about something that is at work. |
| `Fill::Quiet`, `Waves::Quiet` | Drawn in grey: a battery whose charge nobody knows, and waves through which nothing comes. It is a look and no more. What is out of reach is `away`. |
| `tick` | Whether a row is picked, while several rows are being picked. It has nothing to do with `ticks`. |
| `chosen` | Which one of a set it is. |
| `inside`, `seats` | Buttons too, but the word names a place: inside the search box, and the line under the name of a page. |
| `shares`, `lower`, `upper`, `least`, `forbidden`, `was`, `typed` | Shares too, each of the line, but the word says which: those of several things, the two ends of a pair, how far what they may not take reaches, the one before the hand took it, and the one that is typed. |
| the `bool` in `Strip::buttons` | Whether a sign is drawn as if it could be used, in a picture of buttons. Nobody can press it, so it needs no reason and stays a `bool`. What can be pressed has `asleep`. |

## Words that are not used

| Not | But |
|---|---|
| `actions` | `buttons` |
| `letter`, `shortcut`, `hotkey`, `chord` | `key` |
| `disabled`, `enabled`, `reason`, `why` | `asleep` |
| `selected`, `active`, `current` | `chosen` |
| `checked`, `toggled` | `on`, `position` or `tick`, whichever it is |
| `loading`, `pending`, `running`, `looking` | `busy` |
| `part` | `id`. The component makes the `Part`. |
| `focused`, `marker` | `marked`. A place on a line has a `mark`. |
| `held`, `searching` | `editing` |
| `blocked` | `locked` |
| `wrong` | `invalid` |
| `quiet`, `dead` | `away` |
| `below` | `ticks` |
| `told` | `values` |
| `marks` | `signs` |
| `faded` | `gone` |
| `severity`, `variant` | `tone` |
| `description`, `message`, `body` | `text` |
| `title`, `label`, `caption`, `heading` | `name` |
| `picture`, `things` | `pieces` |
| `on_click`, `on_press`, `callback`, `handler` | `reporter` |

## Names that no variant has

The test reads the names of the variants too, but not by the table above: what is a field of one
thing is often the kind of another.

| Not | But |
|---|---|
| `Looking`, `Running` | `Busy` |
| `Lit` | `Moving`, if it moves on by itself |
| `Dead` | `Away` |
| `Blocked` | the field `locked`, with the reason |
| `Wrong` | `Invalid` |
| `Held` | `Editing` |
| `Hold` | `EditPart`, if it says which part the keys go to |
| `HeldMark` | `EditingEnd` |

## Where a word that is not used says something else

| Field | What it says |
|---|---|
| `Hand::Moved::held` | The left button is down. Nobody asks what the hand has. |
| `Track::picture`, `Grip::picture` | The hand is on a picture, which its owner reads. |
| `Drawing::new::marks` | The strokes, the discs and the words that a drawing is made of. |
| `Drawn::told` | Assistive technology was told of a thing that was drawn. |

## Where the engine has a word that is not used

It may have such a word only for something else. These fields are not the kit's, so no component
takes their names from here.

| Field of the engine | What it says |
|---|---|
| `Choice::why`, `Field::why`, `Command::why`, `Look::why`, `SearchBox::why` | The reason, beside an `asleep` or an `off` that is a yes or no and can be so without a reason. The frame makes the kit's `asleep` of the two. |
| `Gesture::dead` | Esc has ended what the hand was doing, and it does nothing more until it lets go. Nothing is out of reach. |
| `Grip::picture` | The hand is on a picture, which the panel reads. It is the kit's `Grip::picture`. |
| `Bar::told` | The sentence of the bar is a countdown, which the panel tells by itself. These are no values. |
| `View::selected` | Which row of the list the page is about. Every drawing says it. |
| `Row::heading` | Which heading of the list the row stands under. It is a number, and no name. |

## Words that are not used for a share

Each of these can say something else. For how much of a whole, which is an `f32` or an
`Option` of one, the word is `share`.

| Not | Type | But |
|---|---|---|
| `fraction`, `ratio`, `progress`, `percent`, `level`, `amount`, `at`, `now`, `left` | `f32` | `share` |

The test goes by the type, so it cannot tell a share from another `f32`. What is none has a line
in the next table. The test does not see what has no name, such as what `Fact::Level`,
`Work::Done`, `SeekMark::Aim` and `Piece::Left` hold. Their comments say that it is a share. Nor
does it look at words that are not in the table, or at the name of a method.

## Where such a word is no share

| Field | What it is |
|---|---|
| `Area::left` | The left side of a box, in pixels. |
| `Margins::left` | The room at the left of a chart, in pixels. |

## Where a `bool` has a word of its own

A `bool` can hide that something cannot be used now, and nobody is told why. So each has a word
from the list above, or a line here that says what it means. What cannot be used now has `asleep`
and the reason.

| Field | What it says |
|---|---|
| `ButtonData::on`, `Kind::Button::on` | It stays down when it is pressed, and is down. |
| `ButtonData::danger` | It removes something. |
| `RowData::live`, `Seat::live` | The thing is in use. |
| `RowData::tick`, `Kind::Tick::picked` | The row is picked, while several are being picked. |
| `PageHead::brief` | A very long name is cut, and does not get smaller. |
| `Known::keeps` | It is never cut short. |
| `StatusData::amber` | The words of a warning are amber too. |
| `StepperData::fresh` | The next digit takes the place of the number. |
| `ChartData::filled`, `Letters::large`, `Picture::big` | How it is drawn. |
| `Ends::faint` | The words say what could be, and not what is. |
| `Level::on` | Something happens at this level of a battery. One that is switched off is drawn too, and the hand can take it. |
| `Level::asked` | It was asked for, and the battery keeps to another one. |
| `Cell::charges` | The small battery is being charged. |
| `Mile::vain` | It will be passed, and nothing happens there. |
| `Way::broken` | What comes has a measure of its own on the chart. |
| `Kind::Tab::open` | It is the one that is seen. |
| `Drawn::seen`, `Drawn::wanted` | What a test learns of a thing that was drawn. |
| `KeyPress::shift`, `KeyPress::ctrl`, `KeyPress::alt`, `KeyPress::meta` | It is held down beside the key. |

## Not decided

Nothing now. If the kit comes to have two words for one idea, or one word for two, that stands
here until the owner has decided, and a new component takes the word that is in the list above.

## Where a word has another type

| Field | Type | Why |
|---|---|---|
| `ClockLine::buttons` | `Vec<AnyElement>` | They are made outside. |
| `Strip::buttons` | `Vec<(Sign, bool)>` | A picture of buttons. Nobody can press them. |
| `StatusData::enter` | `Option<Enter>` | It also says what Enter does, and why it does nothing now. |
| `Kind::Option::chosen`, `Kind::Row::chosen`, `Kind::Thing::chosen` | `bool` | Each says of itself whether it is the one. |
| `Stand::chosen` | `Option<bool>` | The same, or that it is none of several. |
| `AddressData::editing` | `Option<usize>` | Which of its numbers has the keys. |
| `AddressData::invalid` | `Option<usize>` | Which of its numbers is empty or too high. |
| `PairData::editing` | `Option<End>` | Which of the two marks has the keys. |
| `PairData::values` | `[SharedString; 2]` | There are two, and the marks have their places. |
| `ChartData::ticks` | `Vec<(f64, SharedString)>` | They are places of its own measure, as its points are. |
| `SeekData::ticks` | `Vec<f32>` | They have no words. |
| `ChartData::mark` | `Option<f64>` | It only has a place, of the measure of the points. |
| `Aside::signs` | `Vec<Sign>` | The words beside them say what they are. |
| `RowData::lamp` | `Option<(SharedString, Tone)>` | No words beside it say what it means, so it brings them. |
| `Described::parts` | `Vec<Described>` | What a component draws that is told of or answers by itself. |
| `Handles::parts` | `[(Sign, Rgba); 3]` | The stretches of a line between its handles. |
| `Kind::Text::value` | `Typed` | A secret is told by its length. |
| `Drawn::id` | `Option<ElementId>` | The element's, and not the caller's. |
| `KeyPress::key` | `Key` | A key that was pressed, and not one that is drawn. |
