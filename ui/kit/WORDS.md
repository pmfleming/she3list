# The words of the kit

One word and one type for each idea that more than one component has. A new component
takes its field names from here. The engine's words, such as row, page, marker and
draft, are in `ui/kit-core/ENGINE.md`, section 1. `tests/rules.rs` reads the tables and holds
the fields to them; how a component is written is in [WRITING.md](WRITING.md).

## Words

The type is that of a public field, in a struct or in an enum. A field that may be missing
has it in an `Option`. It holds in the files that have a component.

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
limit. `because!` makes it, and counts while the program is compiled. What only the running program
puts together is counted there, and the tests find it.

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

The test goes by the type, so it cannot tell a share from another `f32`, such as a place in
pixels: that needs a word that says so. It does not see what has no name, such as what
`Fact::Level`, `Work::Done`, `SeekMark::Aim` and `Piece::Left` hold. Their comments say that it is
a share. Nor does it look at words that are not in the table, at the name of a method, or into a file
without a component.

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
