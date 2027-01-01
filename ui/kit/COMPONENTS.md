# The components of the kit

This file is written from the sources. Nothing is changed here by hand: change the
comments, the `describe` or the `SCENES` of a component, and run

```sh
KIT_KEEP=1 ./dev cargo test --locked -p kit --test documents
```

How a component is written is in [WRITING.md](WRITING.md), and which words it takes in
[WORDS.md](WORDS.md). `Id`, `Part`, `Spot`, `Event` and `Reporter` are in
[seam.rs](src/seam.rs), `Sign`, `Art` and `Icon` in [icons.rs](src/icons.rs), and `Hue` in
[tokens.rs](src/tokens.rs). `nix run .#gallery -- <scene>` shows a scene.

## Index

| Component | Kind | What it is for | File | Scenes |
|---|---|---|---|---|
| [`Address`](#address) | Address | A network address with the length of its prefix, and its bits under it. | [address.rs](src/address.rs) | `numbers` |
| [`Button`](#button) | Button | Does something when it is pressed. | [button.rs](src/button.rs) | `buttons` |
| [`Chart`](#chart) | Picture | One kind of value over time, or over anything else that goes on to the right. | [chart/graph.rs](src/chart/graph.rs) | `charts` |
| [`Drawing`](#drawing) | Ornament | Draws marks on a ground of a fixed size. | [chart/drawing.rs](src/chart/drawing.rs) | `marks` |
| [`Fitted`](#fitted) | Holder | Shows something of a size in the middle of the room there is, smaller if it has to be. | [chart/fitted.rs](src/chart/fitted.rs) | `state-time-main` |
| [`Badge`](#badge) | Ornament | A count or a short mark in a filled circle. | [chip.rs](src/chip.rs) | `buttons` |
| [`Chip`](#chip) | Ornament | The key that presses the button it stands in, such as `Alt D`. | [chip.rs](src/chip.rs) | `buttons` |
| [`Choice`](#choice) | Choice | One of a few: words side by side, words in lines, or pictures. | [choice.rs](src/choice.rs) | `choices` |
| [`Reel`](#reel) | Choice | One of many: a long list in a window of a few lines. | [choice.rs](src/choice.rs) | `choices` |
| [`Card`](#card) | Holder | A card that holds the fields that belong together. | [field_row.rs](src/field_row.rs) | `fields`, `numbers` |
| [`FieldRow`](#fieldrow) | Status | A line of a page: a sign, a name, and what can be set. | [field_row.rs](src/field_row.rs) | `fields`, `numbers`, `choices` |
| [`Frame`](#frame) | Panel | The shell of a panel: a list with its status line, beside it a page with its tabs. | [frame.rs](src/frame.rs) | `frame`, `frame-folded`, `frame-narrow`, `frame-lit`, `frame-over`, `frame-empty` |
| [`ListHead`](#listhead) | Holder | The line over the list: search, the switch of the panel, the settings. | [head.rs](src/head.rs) | `frame`, `frame-lit`, `frame-folded` |
| [`PageBody`](#pagebody) | Holder | What a page shows under its head: cards, one under the other. | [head.rs](src/head.rs) | `frame`, `stand-ins` |
| [`PageHead`](#pagehead) | Words | The name over a page, what it is doing, and what can be done with it. | [head.rs](src/head.rs) | `frame`, `frame-lit` |
| [`ClockLine`](#clockline) | Words | A time in large figures, a few words beside it, and buttons at the end. | [lines.rs](src/lines.rs) | `clocks` |
| [`KeysLine`](#keysline) | Words | A name, and keys with the signs of what they do. | [lines.rs](src/lines.rs) | `clocks` |
| [`KnownLine`](#knownline) | Words | What is known of a thing, side by side on one line. | [lines.rs](src/lines.rs) | `clocks` |
| [`LogLine`](#logline) | Words | A message of the past. | [lines.rs](src/lines.rs) | `lines` |
| [`Note`](#note) | Holder | The box of a text of several lines. | [lines.rs](src/lines.rs) | `lines` |
| [`ReadLine`](#readline) | Words | A name and what it is, to be read. | [lines.rs](src/lines.rs) | `lines` |
| [`List`](#list) | List | The headings and rows of a panel. | [list.rs](src/list.rs) | `rows`, `picker`, `frame` |
| [`Gauges`](#gauges) | Holder | How full several things are, side by side. | [page.rs](src/page.rs) | `lines` |
| [`Nothing`](#nothing) | Words | A page with nothing on it: a picture in the middle, perhaps words under it. | [page.rs](src/page.rs) | `stand-ins` |
| [`PageBones`](#pagebones) | Ornament | The grey shape of a whole page. | [page.rs](src/page.rs) | `stand-ins` |
| [`PagePicture`](#pagepicture) | Holder | A picture that is all there is on a page: it has all the room under the head. | [page.rs](src/page.rs) | `state-time-main` |
| [`Picked`](#picked) | Holder | The things that are picked, and buttons to pick all or none. | [page.rs](src/page.rs) | `stand-ins` |
| [`Shelf`](#shelf) | Holder | Buttons at the right end under the cards of a page. | [page.rs](src/page.rs) | `stand-ins` |
| [`StandIn`](#standin) | Ornament | What stands in for a list while there is none. | [page.rs](src/page.rs) | `stand-ins` |
| [`Artwork`](#artwork) | Picture | The picture of a piece over the whole width, never cut. | [picture.rs](src/picture.rs) | `artwork` |
| [`Picture`](#picture) | Ornament | The picture over a question, or in the middle of an empty page. | [question.rs](src/question.rs) | `questions`, `stand-ins` |
| [`Question`](#question) | Question | The card of a question. | [question.rs](src/question.rs) | `questions`, `frame-over` |
| [`Ring`](#ring) | Ornament | A ring that is filled clockwise from the top. | [ring.rs](src/ring.rs) | `lines`, `toasts` |
| [`Heading`](#heading) | Heading | The heading over a group of rows. | [row.rs](src/row.rs) | `rows`, `picker` |
| [`Row`](#row) | Row | A thing in the list. | [row.rs](src/row.rs) | `rows`, `players`, `picker` |
| [`ScrollArea`](#scrollarea) | Holder | Scrolls its content up and down. | [scroll.rs](src/scroll.rs) | `scroll` |
| [`Seek`](#seek) | Slider | A piece from its start to its end, and where it is in it. | [seek.rs](src/seek.rs) | `seeks` |
| [`Sheet`](#sheet) | Words | A panel without a list: a title over columns of cards. | [sheet.rs](src/sheet.rs) | `state-sheet` |
| [`SheetCard`](#sheetcard) | Words | A card with a title. | [sheet.rs](src/sheet.rs) | `state-sheet` |
| [`Pair`](#pair) | Slider | Two values on a line that keep a distance. | [slider.rs](src/slider.rs) | `numbers` |
| [`Slider`](#slider) | Slider | A value on a line. | [slider.rs](src/slider.rs) | `numbers` |
| [`Status`](#status) | Status | What just happened, what Enter does, and which keys help. | [status.rs](src/status.rs) | `status` |
| [`Stepper`](#stepper) | Number | A number between a minus and a plus. | [stepper.rs](src/stepper.rs) | `numbers` |
| [`Switch`](#switch) | Switch | Turns one thing on or off. | [switch.rs](src/switch.rs) | `switches` |
| [`Tabs`](#tabs) | Tabs | The line of tabs under a page. | [tabs.rs](src/tabs.rs) | `tabs` |
| [`TextField`](#textfield) | Text | A line of text that can be typed. | [text_field.rs](src/text_field.rs) | `text-at-rest`, `text-selected`, `text-composing`, `text-secret`, `text-long` |
| [`Tiles`](#tiles) | Choice | One of several, each drawn as it would look. | [tiles.rs](src/tiles.rs) | `clocks` |
| [`Tip`](#tip) | Words | A tooltip: what a sign means, its key, or why it sleeps. | [tip.rs](src/tip.rs) | `colours` |
| [`Toast`](#toast) | Message | A card that comes up by itself: who, when, what, and at most two buttons. | [toast.rs](src/toast.rs) | `toasts` |

## Kinds

What a thing can be, what has to be known of it, and what assistive technology is told
that it is. They are in [declare.rs](src/declare.rs).

| Kind | What it is | What is known of it | Role |
|---|---|---|---|
| `Button` | It does something when it is pressed. | `{ name: SharedString, on: Option<bool> }` | `Button` |
| `Switch` | It is on or off. | `{ name: SharedString, position: Position }` | `Switch` |
| `Choice` | One of several. Its parts are the options. | `{ name: SharedString }` | `RadioGroup` |
| `Option` | One of the options of a choice. | `{ name: SharedString, chosen: bool }` | `RadioButton` |
| `Slider` | A value on a line. The hand drags it. | `{ name: SharedString, value: SharedString }` | `Slider` |
| `Number` | A number that is typed or counted up and down. | `{ name: SharedString, value: SharedString }` | `SpinButton` |
| `Address` | A network address. Its parts are its numbers. | `{ name: SharedString, value: SharedString }` | `Group` |
| `Text` | A text that can be typed. | `{ name: SharedString, value: Typed }` | `TextInput` |
| `Field` | A line of a page with something that can be set in it. What stands there is told by itself, with the name and the reason of the line. Only words are told here. | `{ name: SharedString, words: Option<SharedString> }` | `Group` |
| `Search` | The box that the list is searched with. Assistive technology is told of the text in it, which has its name. |  | It is not told. |
| `Tabs` | The line of tabs under a page. Its parts are the tabs. |  | `TabList` |
| `Tab` | One of the tabs. | `{ name: SharedString, open: bool, at: usize, of: usize }` | `Tab` |
| `List` | The list of a panel. | `{ count: usize }` | `List` |
| `Row` | A thing in the list. | `{ name: SharedString, chosen: bool }` | `ListItem` |
| `Tick` | The box that picks a row, while several rows are being picked. | `{ name: SharedString, picked: bool }` | `CheckBox` |
| `Heading` | What stands over things that belong together. | `{ name: SharedString }` | `Heading` |
| `Picture` | A picture or a chart that says something. | `{ name: SharedString, value: Option<SharedString> }` | `Image` |
| `Question` | A question over the panel, which has to be answered first. | `{ text: SharedString }` | `AlertDialog` |
| `Message` | Something that comes up by itself. | `{ name: SharedString, text: SharedString, tone: Tone }` | `Alert` |
| `Status` | The line that says what just happened. | `{ text: SharedString, tone: Tone }` | `Status` |
| `Key` | A key that stands by itself, and what it does. | `{ name: SharedString }` | `Note` |
| `Panel` | The whole panel. |  | `Group` |
| `Words` | Words to read, which nothing can be done with. Assistive technology is not told of them yet. | `{ name: Option<SharedString>, text: SharedString }` | It is not told. |
| `Track` | The place on a thing where the hand takes hold of its value. |  | It is not told. |
| `Holder` | It gives other things their place and says nothing itself. |  | It is not told. |
| `Ornament` | It is only to be seen. What it means is said by what it stands on. |  | It is not told. |

## States

What can be true of a thing beside what its kind holds.

| State | What it says |
|---|---|
| `Marked` | The marker of the keyboard is on it. |
| `Editing` | It takes the keys. |
| `Busy` | It is at work. |
| `Danger` | It removes something. |
| `Mixed` | Several things have different values here. |
| `Invalid` | Its value cannot be saved as it is. |
| `Failed` | Saving it failed, or something in it did. |
| `Saving` | It is being saved. |
| `Waiting` | It waits until another one is saved. |
| `Unsaved` | Something in it is not saved. |
| `Wanted` | It was asked for, and could not be saved. |
| `Live` | The thing is in use now. |
| `Quiet` | The thing is out of reach. |
| `Blocked` | The thing may not be used. |
| `Gone` | The thing is gone. |
| `Locked` | It can only be read, among things that can be set. |

## Address

A network address with the length of its prefix, and its bits under it. Draws an `AddressData`.

- It is a `Kind::Address`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Whole))`. States: `Editing`, `Invalid`. It can sleep, and says why.
- A part of it is a `Kind::Number`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Part(at as u32)))`. States: `Editing`, `Invalid`. It can sleep, and says why.
- The hand can drag on its line: it reports `Event::Grab`.
- In [address.rs](src/address.rs), and called "address".

| Call | What it does |
|---|---|
| `Address::new(data: AddressData, reporter: &Reporter)` | An address. |

**`AddressData`** The data of an address.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | The field it belongs to. |
| `name` | `SharedString` | Its name, for assistive technology. |
| `asleep` | `Option<Reason>` | Why its field does not apply now. It still reports presses. |
| `parts` | `[SharedString; 5]` | The four numbers and the length. Empty while nothing is typed. |
| `network` | `u32` | How many bits belong to the network. |
| `held` | `Option<usize>` | The part that is typed into, while it is being edited. |
| `wrong` | `Option<usize>` | A part that is empty or too high. |

## Button

Does something when it is pressed. Draws a `ButtonData`.

- It is a `Kind::Button`, and reports the `Part` in its `Reports::Press(Part::Command(id))`. States: `Busy`, `Danger`. It can sleep, and says why.
- In [button.rs](src/button.rs), and called "button".

| Call | What it does |
|---|---|
| `Button::new(data: ButtonData, place: Place, reporter: &Reporter)` | A button in its place. |
| `Button::lit(lit: bool)` | Lights the key, see `Chip::lit`. |
| `Button::enter(enter: bool)` | Enter presses it now; its lower corner says so. |
| `Button::accent(accent: bool)` | It stands out among its neighbours. |
| `Button::width(width: Pixels)` | Another width than that of its place. |

**`ButtonData`** The data of a button.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | Reported as `Part::Command`. |
| `sign` | `Sign` | Its sign. |
| `name` | `SharedString` | What it does, for the tooltip and for assistive technology. |
| `key` | `Option<SharedString>` | The key that presses it. |
| `asleep` | `Option<Reason>` | Why it cannot be used now. It still reports presses. |
| `on` | `Option<bool>` | Whether it is held down, for a button that stays down. |
| `danger` | `bool` | It removes something. |
| `busy` | `bool` | It is working on the last press. |
| `tone` | [`Tone`](#status) | Colours its sign: something is on its way, or old. |

| Call | What it does |
|---|---|
| `ButtonData::new(id: Id, sign: Sign, name: impl Into<SharedString>)` | A button that is ready. |
| `ButtonData::key(key: impl Into<SharedString>)` | Shows the key that presses it. |

**`Place`** Where the button stands, which decides its size.

| Value | Holds | What it says |
|---|---|---|
| `Main` |  | The one main button of a page. Pressed by Enter. |
| `Seat` |  | The line of secondary buttons under it. |
| `Row` |  | On the chosen row of the list. |
| `Head` |  | Beside the search, such as the settings. |
| `Search` |  | Inside the search box. |
| `Shelf` |  | On the shelf under the cards of a page. |
| `Pick` |  | Beside the pictures of what is picked. |
| `Flat` |  | Inside a field or a line, without a ground of its own. |
| `Cancel` |  | The way out of a question. |
| `Act` |  | What a question is about. |

## Chart

One kind of value over time, or over anything else that goes on to the right. Draws a `ChartData` over the whole width and height of its place.

- It is a `Kind::Picture`, and reports the `Part` in its `Reports::Press(Part::Field(id, On::Whole))`.
- The hand can drag on its line: it reports `Event::Grab`.
- In [chart/graph.rs](src/chart/graph.rs), and called "chart".

| Call | What it does |
|---|---|
| `Chart::new(data: ChartData, reporter: &Reporter)` | A chart. The hand and the pointer on it are reported as those on a picture; which value is under them, `ChartData::plan` tells. |

**`ChartData`** The data of a chart.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | The field it belongs to. |
| `name` | `SharedString` | What it shows, for assistive technology. |
| `value` | `SharedString` | The same in a sentence. |
| `points` | `Vec<(f64, Option<f64>)>` | The values, going on to the right. One that is not known makes a gap. |
| `across` | `(f64, f64)` | The first and the last place along the chart. |
| `up` | `Option<(f64, f64)>` | The lowest and the highest value it has room for. Without it, those of the points. |
| `least` | `f64` | The measure is at least this high, so that a small change looks small. |
| `guides` | `Vec<(f64, SharedString)>` | Thin lines at these heights, with a word at the left. |
| `below` | `Vec<(f64, SharedString)>` | Words under these places. |
| `colours` | `Vec<(f64, Rgba)>` | The colour from this value on, the highest first. The last one is also that of everything lower. |
| `filled` | `bool` | The ground under the line is filled, else only the line is drawn. |
| `told` | `Vec<(f64, SharedString)>` | Numbers at these places of the line. One that would touch another is left out: the first ones matter most. |
| `marker` | `Option<f64>` | A mark on the line. |

| Call | What it does |
|---|---|
| `ChartData::plan((width, height): (f32, f32))` | Where things lie if the chart is this large. |
| `ChartData::at(x: f64)` | The value at a place along the chart, as it is drawn. `None` in a gap. |
| `ChartData::marks(size: (f32, f32), colours: &Palette, wide: Wide)` | Everything that is drawn, in pixels. |
| `ChartData::numbers(size: (f32, f32), wide: Wide)` | The numbers that have room, each with its box: above the line, else under it. |

## Drawing

Draws marks on a ground of a fixed size.

- It is a `Kind::Ornament`.
- In [chart/drawing.rs](src/chart/drawing.rs), and called "drawing".

| Call | What it does |
|---|---|
| `Drawing::new(marks: Vec<Mark>)` | A drawing of these marks. |

**`Mark`** One thing in a drawing. What comes later lies over what came before.

| Value | Holds | What it says |
|---|---|---|
| `Fill` | `Vec<Step>, Paint` | A filled area. Where parts of it lie over each other they are one. |
| `Line` | `Vec<Spot>, Pen` | A line through these places. Its ends and its corners are round. |
| `Way` | `Vec<Step>, Pen` | The same with steps. |
| `Strokes` | `Vec<(Spot, Spot)>, Pen` | Short lines of one kind. |
| `Box` | `[f32; 4], f32, Paint` | A box: left, top, width, height, and how round its corners are. |
| `Frame` | `[f32; 4], f32, Pen` | The edge of a box, inside of it. |
| `Disc` | `Spot, f32, Rgba` | A disc: middle, radius, and what it is filled with. |
| `Circle` | `Spot, f32, Pen` | A circle: middle, radius to the middle of the line. |
| `Words` | `{ at: Spot, from: From, text: SharedString, letters: Letters, ink: Rgba }` | Words. The place is on the line the letters stand on. |
| `Art` | `Art, Spot, f32` | A picture: its left upper corner and its size. |
| `Sign` | `Sign, Spot, f32, Rgba` | A sign: its left upper corner and its size. |
| `Within` | `f32, f32, Vec<Mark>` | Marks that are only seen between these two heights. No pictures. |

**`Step`** A step along an outline.

| Value | Holds | What it says |
|---|---|---|
| `To` | `Spot` | Begins here. |
| `Line` | `Spot` | Straight on to here. |
| `Arc` | `f32, Spot` | Along a circle of this radius, the short way, with the clock. |
| `Close` |  | Back to the beginning. |

**`Paint`** How an area is filled.

| Value | Holds | What it says |
|---|---|---|
| `Flat` | `Rgba` | With one colour. |
| `Bands` | `Vec<(f32, Rgba)>` | With colours from the top: each reaches down to its place, the last one to the end. |

**`Pen`** How a line is drawn.

| Field | Type | What it says |
|---|---|---|
| `width` | `f32` | How thick. |
| `ink` | `Rgba` | Its colour. |
| `dash` | `Option<(f32, f32)>` | So much line, then so much nothing. Its ends are round, so a length of 0.1 makes dots. |

| Call | What it does |
|---|---|
| `Pen::new(width: f32, ink: Rgba)` | A whole line. |
| `Pen::dots(width: f32, every: f32, ink: Rgba)` | Dots, so far apart. |
| `Pen::dashes(width: f32, dash: (f32, f32), ink: Rgba)` | Pieces, and how far they are apart. |

**`From`** The part of a text that `x` is the place of.

| Value | Holds | What it says |
|---|---|---|
| `Start` |  | Its beginning. |
| `Middle` |  | Its middle. |
| `End` |  | Its end. |

**`Letters`** How letters look.

| Field | Type | What it says |
|---|---|---|
| `size` | `f32` | Font size. |
| `weight` | `f32` | Weight. There are 400, 450, 500, 600, 620 and 650. |
| `large` | `bool` | Figures as large as a clock. They are drawn for that size, close together, and have a weight of their own. |

| Call | What it does |
|---|---|
| `Letters::new(size: f32, weight: f32)` | Letters of a size and a weight. |
| `Letters::large(size: f32)` | Large figures. |

## Fitted

Shows something of a size in the middle of the room there is, smaller if it has to be. It is told by how much, see `fit`, and has to be of that size then.

- It is a `Kind::Holder`.
- In [chart/fitted.rs](src/chart/fitted.rs), and called "fitted".

| Call | What it does |
|---|---|
| `Fitted::new(natural: (f32, f32), draw: impl FnOnce(f32, &mut Window, &mut App) -> AnyElement + 'static)` | Something that is `natural` large where there is room. |

## Badge

A count or a short mark in a filled circle.

- It is a `Kind::Ornament`.
- In [chip.rs](src/chip.rs), and called "badge".

| Field | Type | What it says |
|---|---|---|
| `0` | `SharedString` |  |

## Chip

The key that presses the button it stands in, such as `Alt D`. A `↵` is drawn: the font has none, and another font would look different on every machine.

- It is a `Kind::Ornament`.
- In [chip.rs](src/chip.rs), and called "chip".

| Call | What it does |
|---|---|
| `Chip::new(key: impl Into<SharedString>, ink: Rgba)` | `ink` is the colour of the text it stands beside. |
| `Chip::lit(lit: bool)` | Lit while Alt is held. Only a key that goes with Alt lights up: a letter by itself, or one that says so. |

## Choice

One of a few: words side by side, words in lines, or pictures. Draws a `ChoiceData`.

- It is a `Kind::Choice`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Whole))`. States: `Editing`. It can sleep, and says why.
- A part of it is a `Kind::Option`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Option(id) ))`. States: `Wanted`. It can sleep, and says why.
- In [choice.rs](src/choice.rs), and called "choice".

| Call | What it does |
|---|---|
| `Choice::new(data: ChoiceData, reporter: &Reporter)` | A choice. |

**`ChoiceData`** The data of a choice.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | The field it belongs to. |
| `name` | `SharedString` | Its name, for assistive technology. |
| `asleep` | `Option<Reason>` | Why its field does not apply now. It still reports presses. |
| `options` | `Vec<OptionData>` | The options in their order. |
| `chosen` | `Option<Id>` | The chosen one. |
| `wanted` | `Option<Id>` | The one that was asked for but could not be saved. |
| `editing` | `bool` | It is being edited. |
| `arrangement` | `Arrangement` | How they stand. |

**`OptionData`** One of the options.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | Reported as `Spot::Option`. |
| `icon` | `Option<Icon>` | Its picture or sign. |
| `name` | `SharedString` | Its name. |
| `asleep` | `Option<Reason>` | Why it cannot be chosen now. It still reports presses. |

**`Arrangement`** How the options stand.

| Value | Holds | What it says |
|---|---|---|
| `Line` |  | Words side by side, all as wide. |
| `Lines` | `usize` | Words in lines of this many. |
| `Pictures` |  | Pictures side by side, and the name of the chosen one behind them. |

## Reel

One of many: a long list in a window of a few lines. Draws a `ChoiceData`.

- It is a `Kind::Choice`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Whole))`. States: `Editing`. It can sleep, and says why.
- A part of it is a `Kind::Option`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Option(id) ))`. States: `Wanted`. It can sleep, and says why.
- In [choice.rs](src/choice.rs), and called "reel".

| Call | What it does |
|---|---|
| `Reel::new(data: ChoiceData, lines: usize, handle: &ScrollHandle, reporter: &Reporter)` | Shows `lines` of the options at a time. Where it is scrolled to is up to whoever keeps `handle`. |

See [Choice](#choice) for `ChoiceData`, `OptionData`, `Arrangement`.

## Card

A card that holds the fields that belong together.

- It is a `Kind::Holder`.
- In [field_row.rs](src/field_row.rs), and called "card".

## FieldRow

A line of a page: a sign, a name, and what can be set. Draws a `FieldData` around a value.

- It is a `Kind::Status`.
- A part of it is a `Kind::Field`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Whole))`. States: `Marked`, `Editing`, `Invalid`, `Failed`, `Saving`, `Waiting`. It can sleep, and says why.
- In [field_row.rs](src/field_row.rs), and called "field row".

| Call | What it does |
|---|---|
| `FieldRow::new(data: FieldData, value: impl IntoElement, reporter: &Reporter)` | `value` is a `text_field::TextField`, a `switch::Switch` or anything else that fits into the line. |
| `FieldRow::end(end: impl IntoElement)` | Something at the right end of the box, such as a button that shows a secret. |

**`FieldData`** The data of a field, without its value.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | Reported as `Part::Field`. |
| `sign` | `Sign` | Its sign. |
| `name` | `SharedString` | Its name. |
| `marker` | `Marker` | See `Marker`. |
| `trouble` | `Trouble` | See `Trouble`. |
| `asleep` | `Option<Reason>` | Why it does not apply now. It still reports presses. |
| `shape` | `FieldShape` | See `FieldShape`. |
| `words` | `Option<SharedString>` | What stands there, if that is only words. A control or a picture is told by itself. |

**`Marker`** What the keyboard does with a field.

| Value | Holds | What it says |
|---|---|---|
| `None` |  | It is somewhere else. |
| `On` |  | The marker is on it. |
| `Open` |  | It is being edited. |

**`Trouble`** What stands in the way of a field.

| Value | Holds | What it says |
|---|---|---|
| `None` |  | Nothing. |
| `Invalid` |  | Its value is not one that can be saved. |
| `Failed` |  | Saving it failed. |
| `Saving` |  | It is being saved. |
| `Waiting` |  | It waits until another one is saved. |

**`FieldShape`** How the value takes its place.

| Value | Holds | What it says |
|---|---|---|
| `Box` |  | A box that fills the line, for text. |
| `Bare` |  | Plain text or a picture that fills the line. |
| `End` |  | As wide as it needs, at the right end, for a switch or a number. |
| `Tall` | `Pixels` | Something higher than a line. The name stands beside its first part, which is this high. |
| `Whole` | `Pixels` | A picture that is the whole field, this high: no sign and no name beside it. |
| `Wide` | `Pixels` | The same, but it reaches further out, with room around it for the ring. |
| `Page` |  | A picture that is the whole page, as high as the room there is. |
| `Under` |  | Something under the name, as wide as the card. |

## Frame

The shell of a panel: a list with its status line, beside it a page with its tabs. It fills the window it is in.

- It is a `Kind::Panel`.
- In [frame.rs](src/frame.rs), and called "frame".

| Call | What it does |
|---|---|
| `Frame::new(head: impl IntoElement, list: impl IntoElement, status: StatusData)` | `head` stands over the list, `status` under it. |
| `Frame::alone(content: impl IntoElement, status: StatusData)` | A panel without a list: only `content`, with `status` under it. |
| `Frame::page(content: impl IntoElement, tabs: Option<Tabs>)` | The page. Leave it out while it is folded away. It is not drawn when the window is too narrow, see `has_room`. |
| `Frame::over(over: impl IntoElement)` | Something laid over everything, such as a question. Behind it nothing can be pressed, and assistive technology is not told of it. The status line stays in the light: it says what the question means. |

## ListHead

The line over the list: search, the switch of the panel, the settings.

- It is a `Kind::Holder`. States: `Busy`.
- A part of it is a `Kind::Search`, and reports the `Part` in its `Reports::Press(Part::Search)`. States: `Editing`. It can sleep, and says why.
- In [head.rs](src/head.rs), and called "list head".

| Field | Type | What it says |
|---|---|---|
| `search` | [`Entity<TextField>`](#textfield) | The text of the search. Give it `text::SEARCH` as its style. |
| `searching` | `bool` | Whether typing goes there now. |
| `asleep` | `Option<Reason>` | Why nothing can be searched for now. The box still reports presses. |
| `inside` | [`Vec<ButtonData>`](#button) | Buttons inside the search box, such as looking again. |
| `switch` | [`Option<SwitchData>`](#switch) | The switch for all of the panel. |
| `buttons` | [`Vec<ButtonData>`](#button) | Buttons at the right end, such as the settings. |
| `busy` | `bool` | The list is being looked through again: a line runs under the search. |
| `lit` | `bool` | Lights the keys. |
| `reporter` | `Reporter` | Who hears of presses. |

## PageBody

What a page shows under its head: cards, one under the other. Put it into a `scroll::ScrollArea`.

- It is a `Kind::Holder`.
- In [head.rs](src/head.rs), and called "page body".

## PageHead

The name over a page, what it is doing, and what can be done with it.

- It is a `Kind::Words`.
- In [head.rs](src/head.rs), and called "page head".

| Field | Type | What it says |
|---|---|---|
| `tile` | `Tile` | What stands for the thing. |
| `name` | `SharedString` | Its name. |
| `state` | [`Option<(SharedString, Option<Tone>)>`](#status) | Its state in a few words, with a dot in the colour of the tone, if any. |
| `main` | [`Option<ButtonData>`](#button) | The main button. |
| `enter` | `bool` | Whether Enter presses it now. |
| `seats` | [`Vec<ButtonData>`](#button) | The others. |
| `brief` | `bool` | Whether a name that needs more than two lines of the usual size is cut and stands whole in a tip. Else its letters get smaller. |
| `lit` | `bool` | Lights the keys. |
| `reporter` | `Reporter` | Who hears of presses. |

**`Tile`** What stands for the thing a page is about.

| Value | Holds | What it says |
|---|---|---|
| `Icon` | `Icon, Hue` | Its picture, on a ground of its hue. |
| `Number` | `SharedString` | How many there are. |

## ClockLine

A time in large figures, a few words beside it, and buttons at the end.

- It is a `Kind::Words`. States: `Editing`.
- In [lines.rs](src/lines.rs), and called "clock line".

| Field | Type | What it says |
|---|---|---|
| `time` | `SharedString` | The time. |
| `figures` | `Figures` | See `Figures`. |
| `note` | `SharedString` | The words. May be empty. |
| `buttons` | `Vec<AnyElement>` | The buttons. |

**`Figures`** How large figures stand.

| Value | Holds | What it says |
|---|---|---|
| `Lit` |  | They run. |
| `Still` |  | They stand still. |
| `Unknown` |  | Nobody knows them. |
| `Aimed` |  | They are being chosen. |
| `Asked` |  | They were asked for. |

## KeysLine

A name, and keys with the signs of what they do.

- It is a `Kind::Words`.
- A part of it is a `Kind::Words`. It can sleep, and says why.
- In [lines.rs](src/lines.rs), and called "keys line".

| Field | Type | What it says |
|---|---|---|
| `sign` | `Sign` | Its sign. |
| `name` | `SharedString` | Its name. |
| `parts` | `Vec<KeyPart>` | The keys. |

**`KeyPart`** A part of a line that tells what keys do.

| Value | Holds | What it says |
|---|---|---|
| `Key` | `SharedString` | A key. |
| `Does` | `Sign, Option<Reason>` | What it does, and why it cannot now. |

## KnownLine

What is known of a thing, side by side on one line.

- It is a `Kind::Words`.
- In [lines.rs](src/lines.rs), and called "known line".

| Field | Type | What it says |
|---|---|---|
| `0` | `Vec<Known>` |  |

**`Known`** Something that is known of a thing: a sign and a few words.

| Field | Type | What it says |
|---|---|---|
| `sign` | `Sign` | What kind of thing it is. |
| `text` | `SharedString` | The words. |
| `keeps` | `bool` | It is never cut. The others share what is left. |

## LogLine

A message of the past.

- It is a `Kind::Words`. States: `Failed`.
- In [lines.rs](src/lines.rs), and called "log line".

| Field | Type | What it says |
|---|---|---|
| `sign` | `Sign` | What it is about. |
| `tone` | [`Tone`](#status) | How it sounds. |
| `time` | `SharedString` | When it was. |
| `text` | `SharedString` | What happened. |

## Note

The box of a text of several lines. The editor for it comes with the first panel that needs one; until then a line of text can stand in here.

- It is a `Kind::Holder`. States: `Editing`.
- In [lines.rs](src/lines.rs), and called "note".

| Field | Type | What it says |
|---|---|---|
| `content` | `AnyElement` | The text, or what edits it. |
| `editing` | `bool` | It is being edited. |

## ReadLine

A name and what it is, to be read.

- It is a `Kind::Words`. States: `Locked`.
- In [lines.rs](src/lines.rs), and called "read line".

| Field | Type | What it says |
|---|---|---|
| `sign` | `Sign` | Its sign. |
| `name` | `SharedString` | Its name. |
| `value` | `SharedString` | What it is. |
| `name_width` | `Pixels` | How wide the name's place is, `size::FIELD_NAME` beside fields. |
| `locked` | `bool` | It stands among things that can be set, so a lock says that it cannot. |
| `end` | `Option<AnyElement>` | Something at the right end, such as a button that copies it. |

## List

The headings and rows of a panel. Only those in view are built.

- It is a `Kind::List`.
- In [list.rs](src/list.rs), and called "list".

| Call | What it does |
|---|---|
| `List::new(items: Vec<Item>, handle: &ScrollHandle, reporter: &Reporter)` | A list that scrolls with `handle`. |
| `List::chosen(chosen: Option<Id>, page_open: bool)` | The chosen row, and whether its page is open beside the list. |
| `List::marked(marked: bool)` | The marker of the keyboard is on the chosen row. |
| `List::aside(aside: bool)` | The page beside the list is not about the chosen row. |
| `List::ghost(ghost: bool)` | Only shades of rows, see `Row::ghost`. |
| `List::lit(lit: bool)` | Lights the keys on the chosen row. |

**`Item`** An entry of the list.

| Value | Holds | What it says |
|---|---|---|
| `Heading` | `SharedString, Option<SharedString>` | A heading: its name and how many follow. |
| `Looking` | `SharedString` | A heading of rows that are being looked for. |
| `Bones` | `u8` | The shape of a row that may come, counted from 0: a later one is fainter. |
| `Row` | [`RowData`](#row) | A row. |

## Gauges

How full several things are, side by side. A line of `Gauge`s.

- It is a `Kind::Holder`.
- A part of it is a `Kind::Words`.
- In [page.rs](src/page.rs), and called "gauges".

| Field | Type | What it says |
|---|---|---|
| `0` | `Vec<Gauge>` |  |

**`Gauge`** How full something is, with its picture.

| Field | Type | What it says |
|---|---|---|
| `share` | `Option<f32>` | 0 to 1, or nothing while nobody knows. |
| `art` | `Art` | What it is. |
| `value` | `SharedString` | The same in a few words, under the ring. |
| `name` | `Option<SharedString>` | What it measures, if the picture does not say it. |
| `hue` | `Hue` | The colour of the ring. |

## Nothing

A page with nothing on it: a picture in the middle, perhaps words under it.

- It is a `Kind::Words`.
- In [page.rs](src/page.rs), and called "nothing".

| Field | Type | What it says |
|---|---|---|
| `pieces` | [`Vec<Piece>`](#picture) | The picture. |
| `text` | `Option<SharedString>` | What stands under it. |

## PageBones

The grey shape of a whole page.

- It is a `Kind::Ornament`.
- In [page.rs](src/page.rs), and called "page bones".

## PagePicture

A picture that is all there is on a page: it has all the room under the head.

- It is a `Kind::Holder`.
- In [page.rs](src/page.rs), and called "page picture".

| Field | Type | What it says |
|---|---|---|
| `0` | `AnyElement` |  |

## Picked

The things that are picked, and buttons to pick all or none. One thing without buttons is a large picture in the middle.

- It is a `Kind::Holder`.
- In [page.rs](src/page.rs), and called "picked".

| Field | Type | What it says |
|---|---|---|
| `things` | [`Vec<Piece>`](#picture) | The first few of them. |
| `buttons` | [`Vec<ButtonData>`](#button) | The buttons at the right end. |
| `lit` | `bool` | Lights the keys. |
| `reporter` | `Reporter` | Who hears of presses. |

## Shelf

Buttons at the right end under the cards of a page.

- It is a `Kind::Holder`.
- In [page.rs](src/page.rs), and called "shelf".

| Field | Type | What it says |
|---|---|---|
| `buttons` | [`Vec<ButtonData>`](#button) | The buttons. |
| `lit` | `bool` | Lights the keys. |
| `reporter` | `Reporter` | Who hears of presses. |

## StandIn

What stands in for a list while there is none. Draws a `Stand`.

- It is a `Kind::Ornament`.
- In [page.rs](src/page.rs), and called "stand-in".

| Field | Type | What it says |
|---|---|---|
| `0` | `Stand` |  |

**`Stand`** What stands in for a list while there is none.

| Value | Holds | What it says |
|---|---|---|
| `Bones` | `usize` | Nobody knows yet: grey shapes where rows will be. |
| `Holes` | `usize` | There is nothing: empty places that fade out. |

## Artwork

The picture of a piece over the whole width, never cut.

- It is a `Kind::Picture`. States: `Gone`.
- In [picture.rs](src/picture.rs), and called "artwork".

| Field | Type | What it says |
|---|---|---|
| `cover` | `Cover` | The picture. |
| `hue` | `Hue` | The colour of a sign. |
| `faded` | `bool` | Whose it is, is gone. |
| `name` | `SharedString` | What it shows, for assistive technology. |

**`Cover`** What stands for a piece: its picture, or a sign if it has none.

| Value | Holds | What it says |
|---|---|---|
| `Picture` | `Picture` | Its own picture. |
| `Sign` | `Sign` | The sign of its kind. |

**`Picture`** A picture that was read, ready to be drawn. Cheap to clone.

| Call | What it does |
|---|---|
| `Picture::new(width: u32, height: u32, rgba: Vec<u8>)` | From red, green, blue and alpha, four bytes for each pixel, from the top left. `None` if that is not `width` times `height` pixels, or there are none. This looks at every pixel: call it away from the thread that draws if the picture is large. |

## Picture

The picture over a question, or in the middle of an empty page. Draws the parts side by side. `big` is for the middle of a page.

- It is a `Kind::Ornament`.
- In [question.rs](src/question.rs), and called "picture".

| Field | Type | What it says |
|---|---|---|
| `pieces` | `Vec<Piece>` | The parts. |
| `big` | `bool` | Larger, for a page that has nothing else. |

**`Piece`** A part of the picture over a question, or in the middle of an empty page.

| Value | Holds | What it says |
|---|---|---|
| `Plain` | `Icon` | A picture by itself. |
| `Tile` | `Icon, Hue` | A picture on a tile in its hue. |
| `Large` | `Sign, Hue` | The same with a sign that nearly fills it, for the middle of an empty page. |
| `Dead` | `Icon` | The same in grey, for what does not answer. |
| `Outline` | `Sign` | Only the outline of a tile, with a sign. |
| `Link` | `Hue` | The two beside it are linked. |
| `Cut` |  | The link between them is cut. |
| `Into` |  | The one before it goes into the one after it. |
| `Left` | `u32, f32` | How many seconds are left, and which share of all. |
| `More` | `SharedString` | More of the same: `+2`. |

## Question

The card of a question. Lay it over the panel with `frame::Frame::over`.

- It is a `Kind::Question`.
- In [question.rs](src/question.rs), and called "question".

| Field | Type | What it says |
|---|---|---|
| `picture` | `Vec<Piece>` | What it is about. |
| `text` | `SharedString` | What is asked. |
| `fields` | `Vec<AnyElement>` | The lines to fill in, as `field_row::FieldRow`. |
| `cancel` | [`Option<ButtonData>`](#button) | The way out. |
| `act` | [`Option<ButtonData>`](#button) | What is done. |
| `lit` | `bool` | Lights the keys. |
| `reporter` | `Reporter` | Who hears of presses. |

See [Picture](#picture) for `Piece`.

## Ring

A ring that is filled clockwise from the top.

- It is a `Kind::Ornament`.
- In [ring.rs](src/ring.rs), and called "ring".

| Call | What it does |
|---|---|
| `Ring::new(share: Option<f32>, size: Pixels, stroke: Pixels, colour: Rgba)` | `share` is 0 to 1; without one nobody knows, and only the track is drawn. |
| `Ring::middle(middle: impl IntoElement)` | What stands inside it. |

## Heading

The heading over a group of rows.

- It is a `Kind::Heading`. States: `Busy`.
- In [row.rs](src/row.rs), and called "heading".

| Field | Type | What it says |
|---|---|---|
| `name` | `SharedString` | What the group is called. |
| `count` | `Option<SharedString>` | How many are in it. |
| `busy` | `bool` | More of them are being looked for. |

## Row

A thing in the list. Draws a `RowData`. The fill of the chosen row is drawn by the list, which lets it glide from row to row.

- It is a `Kind::Row`, and reports the `Part` in its `reports(Part::Row(id))`. States: `Marked`, `Busy`, `Live`, `Quiet`, `Blocked`, `Gone`.
- A part of it is a `Kind::Tick`, and reports the `Part` in its `reports(Part::Tick(id))`.
- In [row.rs](src/row.rs), and called "row".

| Call | What it does |
|---|---|
| `Row::new(data: RowData, chosen: Chosen, reporter: &Reporter)` | A row. |
| `Row::marked(marked: bool)` | The marker of the keyboard is on it. |
| `Row::ghost(ghost: bool)` | Only a shade of a row: everything is switched off, and nothing answers. |
| `Row::lit(lit: bool)` | Lights the keys of its buttons. |

**`RowData`** The data of a row.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | Reported as `Part::Row` and `Part::Tick`. |
| `icon` | `Icon` | What stands for the thing. |
| `hue` | `Hue` | The colour of its tile. |
| `name` | `SharedString` | Its name. |
| `live` | `bool` | It is in use now, and its name is heavier. |
| `quiet` | `bool` | It is out of reach, and fades. |
| `blocked` | `bool` | It may not be used, and its picture fades more. |
| `gone` | `bool` | It is gone. It is only here because it is the chosen one: a broken ring is around its picture. |
| `marks` | `Vec<Sign>` | Signs before the right end that say what else it is. |
| `lamp` | [`Option<Tone>`](#status) | A light at the corner of the tile. |
| `tick` | `Option<bool>` | Whether it is picked, while several rows are being picked. |
| `fact` | `Fact` | The right end. |
| `work` | `Option<Work>` | A line at the bottom. |
| `buttons` | [`Vec<ButtonData>`](#button) | What can be done on the row itself; seen on the chosen row only. |
| `note` | `SharedString` | A few quiet words after its name that tell it from another one. |
| `ring` | [`Option<Tone>`](#status) | A dashed ring in its tile: something about it is not settled. The sign of a warning takes the colour too. |
| `adds` | [`Option<ButtonData>`](#button) | It is not in the list yet. Its tile is hollow, and is this button, which adds it. Of the button only its name and why it sleeps are seen. |

| Call | What it does |
|---|---|
| `RowData::new(id: Id, icon: impl Into<Icon>, hue: Hue, name: impl Into<SharedString>)` | A plain row. |

**`Chosen`** Whether a row is the chosen one, and where its page is.

| Value | Holds | What it says |
|---|---|---|
| `No` |  | Another row is chosen. |
| `Closed` |  | Chosen; its page is folded away, so the arrow leads there. |
| `Open` |  | Chosen; its page is open beside the list. |
| `Aside` |  | Chosen, but the page beside the list is about something else, such as the settings. |

**`Fact`** What stands at the right end of a row.

| Value | Holds | What it says |
|---|---|---|
| `None` |  | Nothing. |
| `Text` | [`SharedString, Tone`](#status) | A few words, in the colour of their tone. |
| `Level` | `f32, SharedString` | How full something is, 0 to 1, and the same in words. |
| `Count` | `SharedString` | Something new, counted. |
| `Sign` | [`Sign, Tone`](#status) | A sign, in the colour of its tone. |
| `Told` | [`Sign, SharedString, Tone`](#status) | A sign and a few words, in the colour of their tone. Heavier unless plain. |
| `There` | `There` | What time it is there, and what the weather is like. |

**`Work`** What a row does right now.

| Value | Holds | What it says |
|---|---|---|
| `Running` |  | It is busy and nobody knows for how long. |
| `Done` | `f32` | This much is done, 0 to 1. |
| `Stands` | `f32` | The same, but it does not go on now. |

**`There`** A place in a list of places. The columns stand under each other in all rows.

| Field | Type | What it says |
|---|---|---|
| `air` | `Option<(Art, SharedString)>` | The sky and how warm it is. `None` for a place that has none. |
| `ink` | `Option<Rgba>` | The colour of the number, if it says something. |
| `time` | `SharedString` | The time. |
| `day` | `SharedString` | How many days it is ahead or behind, such as "+1". |

## ScrollArea

Scrolls its content up and down. The owner keeps the `ScrollHandle`, so the place survives redrawing and keys can move it.

- It is a `Kind::Holder`.
- In [scroll.rs](src/scroll.rs), and called "scroll area".

| Call | What it does |
|---|---|
| `ScrollArea::new(id: impl Into<ElementId>, handle: &ScrollHandle, content: impl IntoElement)` | Fills the space its parent gives it. |

## Seek

A piece from its start to its end, and where it is in it. Draws a `SeekData`.

- It is a `Kind::Slider`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Whole))`. States: `Editing`, `Busy`. It can sleep, and says why.
- The hand can drag on its line: it reports `Event::Grab`.
- In [seek.rs](src/seek.rs), and called "seek".

| Call | What it does |
|---|---|
| `Seek::new(data: SeekData, reporter: &Reporter)` | A line of time. |

**`SeekData`** The data of a line of time.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | The field it belongs to. |
| `name` | `SharedString` | Its name, for assistive technology. |
| `asleep` | `Option<Reason>` | Why its field does not apply now. It still reports presses. |
| `value` | `SharedString` | The place in words. |
| `length` | `Option<SharedString>` | How long it is, in words. Without a length the line is dotted. |
| `now` | `Option<f32>` | How far it has come. |
| `mark` | `SeekMark` | See `SeekMark`. |
| `lit` | `bool` | It moves now. |
| `ticks` | `Vec<f32>` | Where even times are. |

**`SeekMark`** The mark on the line. Places are shares of the line, 0 to 1.

| Value | Holds | What it says |
|---|---|---|
| `None` |  | There is none. |
| `Here` |  | Where it is. |
| `Aim` | `f32` | The place that is being chosen. |
| `Asked` | `f32` | The place that was asked for. |

## Sheet

A panel without a list: a title over columns of cards.

- It is a `Kind::Words`.
- In [sheet.rs](src/sheet.rs), and called "sheet".

| Field | Type | What it says |
|---|---|---|
| `title` | `SharedString` | The title. |
| `columns` | `Vec<Vec<AnyElement>>` | The columns, all as wide, each with its cards. |

## SheetCard

A card with a title.

- It is a `Kind::Words`.
- In [sheet.rs](src/sheet.rs), and called "sheet card".

| Field | Type | What it says |
|---|---|---|
| `mark` | `Option<SharedString>` | A short mark before the title, such as a number. |
| `title` | `SharedString` | The title. |
| `content` | `Vec<AnyElement>` | What is in it, one under the other. |
| `text` | `Option<SharedString>` | What it means, in small letters at the end. |

## Pair

Two values on a line that keep a distance. Draws a `PairData`.

- It is a `Kind::Slider`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Whole))`. States: `Editing`. It can sleep, and says why.
- The hand can drag on its line: it reports `Event::Grab`.
- In [slider.rs](src/slider.rs), and called "pair".

| Call | What it does |
|---|---|
| `Pair::new(data: PairData, reporter: &Reporter)` | A linked pair. |

**`PairData`** The data of a linked pair. Places are shares of the line, 0 to 1.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | The field it belongs to. |
| `name` | `SharedString` | Its name, for assistive technology. |
| `asleep` | `Option<Reason>` | Why its field does not apply now. It still reports presses. |
| `lower` | `f32` | Where the lower mark stands. |
| `upper` | `f32` | Where the upper mark stands. |
| `values` | `[SharedString; 2]` | Both values in words. |
| `least` | `f32` | How far the least distance reaches, counted from the lower mark. |
| `forbidden` | `f32` | The beginning of the line, up to here, cannot be taken. |
| `held` | `Option<End>` | The mark that the keys move, while it is being edited. |
| `ticks` | `Vec<(f32, SharedString)>` | Places with their words, shown while it is being edited. |

**`End`** One of the two marks of a linked pair.

| Value | Holds | What it says |
|---|---|---|
| `Lower` |  |  |
| `Upper` |  |  |

## Slider

A value on a line. Draws a `SliderData`.

- It is a `Kind::Slider`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Whole))`. States: `Editing`, `Mixed`. It can sleep, and says why.
- The hand can drag on its line: it reports `Event::Grab`.
- In [slider.rs](src/slider.rs), and called "slider".

| Call | What it does |
|---|---|
| `Slider::new(data: SliderData, reporter: &Reporter)` | A slider. |

**`SliderData`** The data of a slider. Places are shares of the line, 0 to 1.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | The field it belongs to. |
| `name` | `SharedString` | Its name, for assistive technology. |
| `asleep` | `Option<Reason>` | Why its field does not apply now. It still reports presses. |
| `at` | `f32` | Where the value stands. |
| `several` | `Vec<f32>` | Where the values of several things stand, when they differ. |
| `value` | `SharedString` | The value in words. |
| `editing` | `bool` | It is being moved. |

## Status

What just happened, what Enter does, and which keys help. Draws a `StatusData`.

- It is a `Kind::Status`.
- A part of it is a `Kind::Key`. It can sleep, and says why.
- In [status.rs](src/status.rs), and called "status line".

| Call | What it does |
|---|---|
| `Status::new(data: StatusData)` | A status line. |
| `Status::rounded_right(rounded: bool)` | Rounds the lower right corner too, when no page stands beside the list. GPUI clips to rectangles only, so the window's corner must be drawn here. |

**`StatusData`** The data of a status line.

| Field | Type | What it says |
|---|---|---|
| `text` | `SharedString` | The sentence, or as much of it as fits. |
| `whole` | `Option<SharedString>` | All of it, for assistive technology, when `text` is only a part. |
| `strong` | `usize` | So many bytes at its beginning stand out. |
| `fit` | `Option<(TextSpec, u32)>` | The size of its letters and how wide they are, in percent, when the usual ones do not fit. See `sentence_fits`. |
| `tone` | `Tone` | Its tone. |
| `enter` | `Option<Enter>` | See `Enter`. |
| `hints` | `Vec<(SharedString, SharedString)>` | Other keys and what they do. |
| `left` | `Option<f32>` | How much of a countdown is left, 0 to 1. |
| `amber` | `bool` | The words of a warning are amber too, not only their ground. |

**`Tone`** How the line sounds. The same tones as `kit-core`.

| Value | Holds | What it says |
|---|---|---|
| `Plain` |  | Nothing special. |
| `Ok` |  | It worked. |
| `Warn` |  | It waits, or needs a second look. |
| `Error` |  | It failed. |
| `Busy` |  | It is still at work. |
| `Why` |  | Why something cannot be done. |

**`Enter`** What Enter does now.

| Field | Type | What it says |
|---|---|---|
| `name` | `SharedString` | That, in a word or two. |
| `asleep` | `Option<Reason>` | Why it does nothing now. |

## Stepper

A number between a minus and a plus. Draws a `StepperData`.

- It is a `Kind::Number`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Whole))`. States: `Editing`, `Invalid`. It can sleep, and says why.
- A part of it is a `Kind::Button`, and reports the `Part` in its `Reports::Press(Part::Field(id, spot))`. It can sleep, and says why.
- In [stepper.rs](src/stepper.rs), and called "stepper".

| Call | What it does |
|---|---|
| `Stepper::new(data: StepperData, reporter: &Reporter)` | A stepper. |

**`StepperData`** The data of a stepper.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | The field it belongs to. |
| `name` | `SharedString` | Its name, for assistive technology. |
| `asleep` | `Option<Reason>` | Why its field does not apply now. It still reports presses. |
| `value` | `SharedString` | The number, or a word for it. Empty while nothing is typed. |
| `unit` | `SharedString` | What stands after the number. |
| `invalid` | `bool` | It cannot be saved as it is. |
| `editing` | `bool` | It is being typed. |
| `fresh` | `bool` | The next digit takes the place of the number, which is drawn as selected. |

## Switch

Turns one thing on or off. Draws a `SwitchData`.

- It is a `Kind::Switch`, and reports the `Part` in its `Reports::Press(part)`. It can sleep, and says why.
- In [switch.rs](src/switch.rs), and called "switch".

| Call | What it does |
|---|---|
| `Switch::new(data: SwitchData, reporter: &Reporter)` | A switch. |

**`SwitchData`** The data of a switch.

| Field | Type | What it says |
|---|---|---|
| `part` | `Part` | What a press reports: a field, or a command for the switch of a panel. |
| `name` | `SharedString` | What it switches, for assistive technology. |
| `position` | `Position` | How it stands. |
| `asleep` | `Option<Reason>` | Why it cannot be used now. It still reports presses. |
| `key` | `Option<SharedString>` | The key that flips it, drawn in the knob. |
| `sign` | `Option<Sign>` | What it is about, drawn beside the knob. |
| `lit` | `bool` | Alt is held, so the key lights up. |

**`Position`** How a switch stands.

| Value | Holds | What it says |
|---|---|---|
| `Off` |  | Off. |
| `On` |  | On. |
| `Mixed` |  | On for some of what it governs. |
| `Unknown` |  | Nobody can say. |

## Tabs

The line of tabs under a page.

- It is a `Kind::Tabs`.
- A part of it is a `Kind::Tab`, and reports the `Part` in its `Reports::Press(Part::Tab(id))`. States: `Failed`, `Unsaved`. It can sleep, and says why.
- In [tabs.rs](src/tabs.rs), and called "tabs".

| Call | What it does |
|---|---|
| `Tabs::new(tabs: Vec<TabData>, chosen: Option<Id>, reporter: &Reporter)` | The tabs, with `chosen` open. |
| `Tabs::key(key: impl Into<SharedString>, lit: bool)` | The key that goes to the next tab, at the right end. |

**`TabData`** One tab.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | Reported as `Part::Tab`. |
| `sign` | `Sign` | Its sign. |
| `name` | `SharedString` | Its name. |
| `key` | `Option<SharedString>` | A key that opens it. |
| `mark` | `Option<Mark>` | See `Mark`. |
| `asleep` | `Option<Reason>` | Why it cannot be opened. |

**`Mark`** What a tab wants to tell while another one is open.

| Value | Holds | What it says |
|---|---|---|
| `Error` |  | Something in it failed. |
| `Unsaved` |  | Something in it is not saved. |

## TextField

A line of text that can be typed. Make one with `cx.new(|cx| TextField::new(cx))`.

- It is a `Kind::Text`. It can sleep, and says why.
- It tells its owner of a `TextFieldEvent`.
- In [text_field.rs](src/text_field.rs), and called "text field".

| Call | What it does |
|---|---|
| `TextField::new(cx: &mut Context<Self>)` | An empty field. |
| `TextField::secret()` | A field for a password: it shows dots, cannot be copied, has no undo and never talks to an input method. |
| `TextField::placeholder(placeholder: impl Into<SharedString>)` | Shown while the field is empty. |
| `TextField::label(label: impl Into<SharedString>)` | The name assistive technology reads out. |
| `TextField::spec(spec: TextSpec)` | Another step of the type scale than `text`. |
| `TextField::centred()` | Stands in the middle of its place, for a short code. |
| `TextField::buffer()` | The text and selection. |
| `TextField::text()` | The text. |
| `TextField::set_text(text: &str, cx: &mut Context<Self>)` | Replaces the text from outside; reports nothing. |
| `TextField::select(range: Range<usize>, cx: &mut Context<Self>)` | Selects a range of bytes, `0..usize::MAX` for everything. |
| `TextField::choose(range: Range<usize>, backward: bool, cx: &mut Context<Self>)` | Selects a range of bytes from outside; with `backward` the caret is at its start. Reports nothing. |
| `TextField::reveal(shown: bool, cx: &mut Context<Self>)` | Shows the letters of a secret, or hides them again. |
| `TextField::take_key(event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>)` | Does what a key does in this field, wherever the focus is. Says whether the key meant anything here. GPUI hands characters to the field that had the focus when the window was last drawn. When one key both opens a field and belongs into it, that would be the wrong one, so whoever decides where keys go calls this instead. |
| `TextField::insert(text: &str, window: &mut Window, cx: &mut Context<Self>)` | Puts `text` in the place of what is selected, as if it were typed. |
| `TextField::set_ink(ink: Option<Hsla>, cx: &mut Context<Self>)` | Draws the text in another colour, such as that of a failure. |
| `TextField::set_asleep(asleep: Option<Reason>, cx: &mut Context<Self>)` | Why nothing can be typed now, if it cannot. It can still be read, selected and copied. |
| `TextField::set_shown(shown: bool, cx: &mut Context<Self>)` | Whether it is on the screen. Nothing is typed into a text that nobody sees. |

**`TextFieldEvent`** What a field reports.

| Value | Holds | What it says |
|---|---|---|
| `Changed` |  | The person changed the text. Not sent for `TextField::set_text`. |
| `Moved` |  | The caret or the selection moved. |
| `Pressed` |  | The left button went down on the text. The caret is already there; the owner may now focus the field. |

## Tiles

One of several, each drawn as it would look.

- It is a `Kind::Choice`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Whole))`. States: `Editing`. It can sleep, and says why.
- A part of it is a `Kind::Option`, and reports the `Part` in its `Reports::Press(Part::Field(id, Spot::Option(id)))`. It can sleep, and says why.
- In [tiles.rs](src/tiles.rs), and called "tiles".

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | The field they belong to. |
| `name` | `SharedString` | Its name, for assistive technology. |
| `asleep` | `Option<Reason>` | Why its field does not apply now. It still reports presses. |
| `tiles` | `Vec<TileData>` | The tiles in their order. |
| `chosen` | `Option<Id>` | The chosen one. |
| `editing` | `bool` | It is being edited. |
| `reporter` | `Reporter` | Who hears of presses. |

**`TileData`** One of the tiles.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | Reported as `Spot::Option`. |
| `name` | `SharedString` | Its name. |
| `strip` | `Strip` | Its picture. |
| `asleep` | `Option<Reason>` | Why it cannot be chosen now. It still reports presses. |

**`Strip`** A piece as the bar shows it: its picture and the buttons beside it.

| Field | Type | What it says |
|---|---|---|
| `cover` | [`Cover`](#artwork) | The picture. |
| `buttons` | `Vec<(Sign, bool)>` | The signs of the buttons, and whether each of them can be pressed. |

## Tip

A tooltip: what a sign means, its key, or why it sleeps.

- It is a `Kind::Words`.
- In [tip.rs](src/tip.rs), and called "tip".

| Field | Type | What it says |
|---|---|---|
| `text` | `SharedString` | What the thing does, or why it cannot. |
| `key` | `Option<SharedString>` | The key that does the same. |

| Call | What it does |
|---|---|
| `Tip::build()` | For `StatefulInteractiveElement::tooltip`. |

## Toast

A card that comes up by itself: who, when, what, and at most two buttons. Draws a `ToastData`.

- It is a `Kind::Message`, and reports the `Part` in its `Reports::Press(Part::Row(id))`. States: `Marked`.
- In [toast.rs](src/toast.rs), and called "toast".

| Call | What it does |
|---|---|
| `Toast::new(data: ToastData, reporter: &Reporter)` | A toast. |

**`ToastData`** The data of a toast.

| Field | Type | What it says |
|---|---|---|
| `id` | `Id` | Reported as `Part::Row`. |
| `icon` | `Icon` | What stands for the sender. |
| `hue` | `Hue` | The colour of its tile. |
| `name` | `SharedString` | Who it is from. |
| `age` | `SharedString` | How old it is. |
| `text` | `SharedString` | What it says; two lines at most. |
| `tone` | [`Tone`](#status) | How it sounds; `Tone::Warn` also colours the edge. |
| `buttons` | [`Vec<ButtonData>`](#button) | Its buttons. |
| `left` | `Option<f32>` | How much of its time is left, 0 to 1. Nothing for one that stays. |
| `marked` | `bool` | The keyboard is on it. |
