# The components of the kit

What each of them says of itself, and what the scenes of the gallery show of it. Nothing is
changed here by hand: change the `PURPOSE`, the `SCENES` or the `describe` of the component,
and run

```sh
KIT_KEEP=1 ./dev cargo test --locked -p gallery --test components
```

The fields of their data are described where they are, in the file of the component. How a
component is written is in [WRITING.md](WRITING.md), and which words it takes in
[WORDS.md](WORDS.md). `nix run .#gallery -- <scene>` shows a scene.

A kind is one of `Kind` in [declare.rs](src/declare.rs). What is reported goes to the engine
as an `Event`, see [seam.rs](src/seam.rs). A `TextField` tells its owner with events of its
own. A `Holder`, an `Ornament` and `Words` are not told to assistive technology.

| Component | What it is for | Kind | Its parts | It reports | Scenes | File |
|---|---|---|---|---|---|---|
| `Address` | A network address with the length of its prefix, and its bits under it. | Address | Number | a press, the hand on its line | `numbers` | [address.rs](src/address.rs) |
| `Button` | Does something when it is pressed. | Button | | a press | `buttons` | [button.rs](src/button.rs) |
| `Drawing` | Draws marks on a ground of a fixed size. | Ornament | | | `marks` | [chart/drawing.rs](src/chart/drawing.rs) |
| `Fitted` | Shows something of a size in the middle of the room there is, smaller if it has to be. | Holder | | | `state-time-main` | [chart/fitted.rs](src/chart/fitted.rs) |
| `Chart` | One kind of value over time, or over anything else that goes on to the right. | Picture | | a press, the hand on its picture | `charts`, `histories` | [chart/graph.rs](src/chart/graph.rs) |
| `Badge` | A count or a short mark in a filled circle. | Ornament | | | `buttons` | [chip.rs](src/chip.rs) |
| `Chip` | The key that presses the button it stands in, such as `Alt D`. | Ornament | | | `buttons` | [chip.rs](src/chip.rs) |
| `Choice` | One of a few: words side by side, words in lines, or pictures. | Choice | Option | a press | `choices` | [choice.rs](src/choice.rs) |
| `Reel` | One of many: a long list in a window of a few lines. | Choice | Option | a press | `choices` | [choice.rs](src/choice.rs) |
| `Fan` | A level as waves: one for every 5%, and a thick one at the level itself. | Slider | | a press, the hand on its picture | `fans` | [fan.rs](src/fan.rs) |
| `Card` | A card that holds the fields that belong together. | Holder | | | `fields`, `numbers` | [field_row.rs](src/field_row.rs) |
| `FieldRow` | A line of a page: a sign, a name, and what can be set. | Field | Status | a press | `fields`, `numbers`, `choices` | [field_row.rs](src/field_row.rs) |
| `Column` | Things on their seats, one under the other, beside what they have to do with. | Things | Thing | a press, the hand on its picture | `seats` | [flow.rs](src/flow.rs) |
| `Frame` | The shell of a panel: a list with its status line, beside it a page with its tabs. | Panel | | | `frame`, `frame-folded`, `frame-narrow`, `frame-lit`, `frame-over`, `frame-empty` | [frame.rs](src/frame.rs) |
| `ListHead` | The line over the list: search, the switch of the panel, the settings. | Holder | Search | a press | `frame`, `frame-lit`, `frame-folded` | [head.rs](src/head.rs) |
| `PageBody` | What a page shows under its head: cards, one under the other. | Holder | | | `frame`, `stand-ins` | [head.rs](src/head.rs) |
| `PageHead` | The name over a page, what it is doing, and what can be done with it. | Words | | | `frame`, `frame-lit` | [head.rs](src/head.rs) |
| `Lane` | A long stretch of time with up to two handles: when one thing ends and the next begins. | Slider | | a press, the hand on its picture | `lanes` | [lane.rs](src/lane.rs) |
| `ClockLine` | A time in large figures, a few words beside it, and buttons at the end. | Words | | | `clocks` | [lines.rs](src/lines.rs) |
| `KeysLine` | A name, and keys with the signs of what they do. | Words | Words | | `clocks` | [lines.rs](src/lines.rs) |
| `KnownLine` | What is known of a thing, side by side on one line. | Words | | | `clocks` | [lines.rs](src/lines.rs) |
| `LogLine` | A message of the past. | Words | | | `lines` | [lines.rs](src/lines.rs) |
| `Note` | The box of a text of several lines. | Holder | | | `lines` | [lines.rs](src/lines.rs) |
| `ReadLine` | A name and what it is, to be read. | Words | | | `lines` | [lines.rs](src/lines.rs) |
| `List` | The headings and rows of a panel. | List | | | `rows`, `picker`, `frame` | [list.rs](src/list.rs) |
| `Gauges` | How full several things are, side by side. | Holder | Words | | `lines` | [page.rs](src/page.rs) |
| `Nothing` | A page with nothing on it: a picture in the middle, perhaps words under it. | Words | | | `stand-ins` | [page.rs](src/page.rs) |
| `PageBones` | The grey shape of a whole page. | Ornament | | | `stand-ins` | [page.rs](src/page.rs) |
| `PagePicture` | A picture that is all there is on a page: it has all the room under the head. | Holder | | | `state-time-main` | [page.rs](src/page.rs) |
| `Picked` | The things that are picked, and buttons to pick all or none. | Holder | | | `stand-ins` | [page.rs](src/page.rs) |
| `Shelf` | Buttons at the right end under the cards of a page. | Holder | | | `stand-ins` | [page.rs](src/page.rs) |
| `StandIn` | What stands in for a list while there is none. | Ornament | | | `stand-ins` | [page.rs](src/page.rs) |
| `Artwork` | The picture of a piece over the whole width, never cut. | Picture | | | `artwork` | [picture.rs](src/picture.rs) |
| `Picture` | The picture over a question, or in the middle of an empty page. | Ornament | | | `questions`, `stand-ins` | [question.rs](src/question.rs) |
| `Question` | The card of a question. | Question | | | `questions` | [question.rs](src/question.rs) |
| `Ring` | A ring that is filled clockwise from the top. | Ornament | | | `lines`, `toasts` | [ring.rs](src/ring.rs) |
| `Heading` | The heading over a group of rows. | Heading | | | `rows`, `picker` | [row.rs](src/row.rs) |
| `Row` | A thing in the list. | Row | Button, Tick | a press | `rows`, `players`, `picker`, `doubts` | [row.rs](src/row.rs) |
| `ScrollArea` | Scrolls its content up and down. | Holder | | | `scroll` | [scroll.rs](src/scroll.rs) |
| `Seek` | A piece from its start to its end, and where it is in it. | Slider | | a press, the hand on its picture | `seeks` | [seek.rs](src/seek.rs) |
| `Sheet` | A panel without a list: a title over columns of cards. | Words | | | `state-sheet` | [sheet.rs](src/sheet.rs) |
| `SheetCard` | A card with a title. | Words | | | `state-sheet` | [sheet.rs](src/sheet.rs) |
| `Pair` | Two values on a line that keep a distance. | Slider | | a press, the hand on its line | `numbers` | [slider.rs](src/slider.rs) |
| `Slider` | A value on a line. | Slider | | a press, the hand on its line | `numbers` | [slider.rs](src/slider.rs) |
| `Status` | What just happened, what Enter does, and which keys help. | Status | Key | | `status` | [status.rs](src/status.rs) |
| `Stepper` | A number between a minus and a plus. | Number | Button | a press | `numbers` | [stepper.rs](src/stepper.rs) |
| `Switch` | Turns one thing on or off. | Switch | | a press | `switches`, `doubts` | [switch.rs](src/switch.rs) |
| `Tabs` | The line of tabs under a page. | Tabs | Tab | a press | `tabs` | [tabs.rs](src/tabs.rs) |
| `TextField` | A line of text that can be typed. | Text | | | `text-at-rest`, `text-selected`, `text-composing`, `text-secret`, `text-long` | [text_field.rs](src/text_field.rs) |
| `Tiles` | One of several, each drawn as it would look. | Choice | Option | a press | `clocks` | [tiles.rs](src/tiles.rs) |
| `Tip` | A tooltip: what a sign means, its key, or why it sleeps. | Words | | | `colours` | [tip.rs](src/tip.rs) |
| `Toast` | A card that comes up by itself: who, when, what, and at most two buttons. | Message | | a press | `toasts` | [toast.rs](src/toast.rs) |
| `Grips` | The places on a larger picture where the hand takes one of its values. | Slider | | a press, the hand at places of its picture | `levels` | [vessel.rs](src/vessel.rs) |
| `Vessel` | A battery that stands upright, with its charge and the levels where something happens. | Picture | | | `levels` | [vessel.rs](src/vessel.rs) |
