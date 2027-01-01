# The words of the kit

One word and one type for each idea that more than one component has. A new component
takes its field names from here. The engine's words, such as row, page, marker and
draft, are in `ui/kit-core/ENGINE.md`, section 1. `tests/rules.rs` reads the tables and holds
the fields to them; how a component is written is in [WRITING.md](WRITING.md).

## Words

The type is that of a public field, in a struct or in an enum. A field that may be missing
has it in an `Option`. It holds in every file of the kit, also in one without a component.

| Word | Type | What it says |
|---|---|---|
| `id` | `Id` | The caller's number for the thing. It comes back in the `Part` that is reported. |
| `name` | `SharedString` | What the thing is called, in a few words. It is drawn, or told to assistive technology, or both. |
| `value` | `SharedString` | How it stands, in words: "50%", "2:30". |
| `text` | `SharedString` | A sentence, or a few words that are no name. |
| `note` | `SharedString` | A few quiet words beside the name or the value. |
| `share` | `f32` | How much of a whole, from 0 to 1: of a line, of a time, of what is full. Its comment says of what. |
| `time` | `SharedString` | A time of day, or a length of time, as it is read. |
| `sign` | `Sign` | One of the design's line signs. It takes the colour of the text. |
| `icon` | `Icon` | What stands for the thing: a sign or a coloured picture. |
| `art` | `Art` | One of the design's coloured pictures. |
| `cover` | `Cover` | The picture of a piece, or the sign of its kind. |
| `hue` | `Hue` | The colour of the thing itself. It means nothing else. |
| `tone` | `Tone` | How something sounds: plain, done, waiting, failed, at work, or a reason. |
| `key` | `SharedString` | The key that presses it, as it is drawn: "D" for Alt D, "F5", "↵". |
| `asleep` | `Reason` | Why it cannot be used now. If there is none, it is awake. What reports presses does so also while it sleeps. |
| `buttons` | `Vec<ButtonData>` | Its buttons, from left to right. |
| `busy` | `bool` | It is at work, and nobody knows for how long. |
| `lit` | `bool` | Alt is held, so the keys light up. |
| `enter` | `bool` | Enter presses it now. |
| `editing` | `bool` | The field takes the keys. |
| `marked` | `bool` | The marker of the keyboard is on it. |
| `chosen` | `Id` | Which one of a set it is. There is at most one. |
| `reporter` | `Reporter` | Who hears of presses. |

`asleep` is the only word for what cannot be used now, and it always holds the reason. A
reason has at most 8 words; a name that is filled in counts as one, and there is no lower
limit. A hyphen joins no words: "far-off" is two. `because!` makes it, and counts its sentence while
the program is compiled. What only the running program puts together, which is a reason inside
another one and a sentence in other words, is counted when it is made, and found by
`frame::unsaid::nothing_unsaid` in a test that has the thing that sleeps. A sentence that is filled
in as a name counts as one word, and nothing finds it: use `Reason::within`.

## Words that look alike and are not one idea

| Word | What it says |
|---|---|
| `on` | Whether a button that stays down is down. |
| `position` | How a switch stands. It can also be mixed or unknown. |
| `tick` | Whether a row is picked, while several rows are being picked. |
| `chosen` | Which one of a set it is. |
| `inside`, `seats` | Buttons too, but the word names a place: inside the search box, and the line under the name of a page. |
| `shares`, `lower`, `upper`, `least`, `forbidden`, `was`, `typed` | Shares too, each of the line, but the word says which: those of several things, the two ends of a pair, how far what they may not take reaches, the one before the hand took it, and the one that is typed. |
| the `bool` in `Strip::buttons` | Whether a sign is drawn as if it could be used, in a picture of buttons. Nobody can press it, so it needs no reason and stays a `bool`. What can be pressed has `asleep`. |

## Words that are not used

| Not | But |
|---|---|
| `actions` | `buttons` |
| `letter`, `shortcut`, `hotkey`, `chord`, `keys` | `key` |
| `disabled`, `enabled`, `reason`, `why` | `asleep` |
| `selected`, `active`, `current` | `chosen` |
| `checked`, `toggled` | `on`, `position` or `tick`, whichever it is |
| `loading`, `pending` | `busy` |
| `focused` | `marked` |
| `severity`, `variant` | `tone` |
| `description`, `message`, `body` | `text` |
| `caption`, `heading` | `name` |
| `on_click`, `on_press`, `callback`, `handler` | `reporter` |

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
| `RowData::quiet` | The thing is out of reach. |
| `RowData::blocked` | The thing may not be used at all. |
| `RowData::gone` | The thing is gone, and here only because it is the chosen one. |
| `RowData::tick`, `Kind::Tick::picked` | The row is picked, while several are being picked. |
| `ListHead::searching` | The list is being searched. |
| `PageHead::brief` | A very long name is cut, and does not get smaller. |
| `ReadLine::locked` | It can only be read, among things that can be set. |
| `Known::keeps` | It is never cut short. |
| `StatusData::amber` | The words of a warning are amber too. |
| `StepperData::invalid` | The number cannot be saved as it is. |
| `StepperData::fresh` | The next digit takes the place of the number. |
| `Artwork::faded` | The thing is gone. |
| `ChartData::filled`, `Letters::large`, `Picture::big` | How it is drawn. |
| `Ends::faint` | The words say what could be, and not what is. |
| `Level::on` | Something happens at this level of a battery. One that is switched off is drawn too, and the hand can take it. |
| `Level::asked` | It was asked for, and the battery keeps to another one. |
| `Level::held`, `Handle::held` | The hand or the keys have it. |
| `Handle::wrong`, `Aside::wrong` | What the words say cannot be, or was not saved. |
| `Cell::charges` | The small battery is being charged. |
| `Mile::vain` | It will be passed, and nothing happens there. |
| `Way::broken` | What comes has a measure of its own on the chart. |
| `Kind::Tab::open` | It is the one that is seen. |
| `Drawn::seen`, `Drawn::told`, `Drawn::wanted` | What a test learns of a thing that was drawn. |
| `Track::picture`, `Grip::picture` | The hand is on a picture, which its owner reads. |
| `Hand::Moved::held` | The left button is down. |
| `KeyPress::shift`, `KeyPress::ctrl`, `KeyPress::alt`, `KeyPress::meta` | It is held down beside the key. |

## Not decided

Here the kit has two words for one idea, or one word for two. They stay as they are
until the owner has decided. A new component takes the word that is in the list above.

| Idea | Words today |
|---|---|
| What the thing is called | `name`. But `title` in `SheetCard` and `Sheet`, and `label` in `TextField`. |
| The marker is on it | `marked` in `ToastData`, `Row` and `List`. But `FieldData::marker` is `Marker::On`. In `ChartData` `marker` is a mark on the line, which the keyboard has nothing to do with. |
| The field takes the keys | `editing`. But `FieldData::marker` is `Marker::Open`, `AddressData` and `PairData` say `held` with the part that has the keys, and the search of `ListHead` says `searching`. |
| The value cannot be saved | `invalid` in `StepperData`, `wrong` with the part in `AddressData`, `Trouble::Invalid` in `FieldData`. |
| It is at work | `busy`. But `Item::Looking` in `List`, `Work::Running` in `RowData`, `Trouble::Saving` in `FieldData`, and `Tone::Busy`. |
| `lit` has two meanings | Alt is held. But in `SeekData` it is "it moves now", and so is `Figures::Lit` in `ClockLine`. |
| It may not be used at all | `blocked` in `RowData` and `locked` in `ReadLine`. Neither holds a reason. What cannot be used *now* is `asleep`. |
| It is out of reach or gone, and fades | `quiet` and `gone` in `RowData`, `faded` in `Artwork`, `Piece::Dead`. |
| Parts of the picture over a page or a question | `pieces` in `Nothing` and `Picture`, `picture` in `Question`, `things` in `Picked`. |
| Words at places along a line | `ticks` in `PairData` and `SeekData`, `guides`, `below` and `told` in `ChartData`. `tick` in `RowData` is another idea. |
| `mark` has four meanings | What a tab tells in `TabData`, the mark on the line in `SeekData`, a number before the title in `SheetCard`, and signs in `RowData::marks`. |
| `parts` has two meanings | The numbers of an address in `AddressData`, and keys with their signs in `KeysLine`. |
| The light in the colour of a tone | `lamp` in `RowData`, the second half of `state` in `PageHead`. |
| What a press reports | `id`, and the component makes the `Part`. But `SwitchData` is given the whole `part`. |

## Where a word has another type

| Field | Type | Why |
|---|---|---|
| `ClockLine::buttons` | `Vec<AnyElement>` | They are made outside. Not decided. |
| `Strip::buttons` | `Vec<(Sign, bool)>` | A picture of buttons. Nobody can press them. |
| `StatusData::enter` | `Option<Enter>` | It also says what Enter does, and why it does nothing now. |
| `Kind::Option::chosen`, `Kind::Row::chosen`, `Kind::Thing::chosen` | `bool` | Each says of itself whether it is the one. |
| `Stand::chosen` | `Option<bool>` | The same, or that it is none of several. |
| `Kind::Text::value` | `Typed` | A secret is told by its length. |
| `Drawn::id` | `Option<ElementId>` | The element's, and not the caller's. |
| `KeyPress::key` | `Key` | A key that was pressed, and not one that is drawn. |
