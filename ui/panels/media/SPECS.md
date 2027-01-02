# The Media panel

Every program that plays something, one row each: what it plays, how far it has
come, and which of them the bar shows. This file was written before the code. It
says what the panel shows, what it asks of the daemon, and what it promises.

The panel has three parts:

| Part | What it is |
|---|---|
| `core` (`media-core`) | What the panel knows and decides, as plain Rust. It knows nothing of GPUI, of the wire or of the clock on the wall. |
| `src` (`media`) | The panel described to the frame, in words, signs and pictures. |
| `src/pretend.rs` | A made-up daemon for the gallery, the tests and the shell until the real one is connected. |

Words used here: a **player** is a program with something to play. A **piece** is
what it plays now: a track, an episode, a part of a book, a film. The **place** is
how far it has come in the piece. The **bar** is the strip at the edge of the
screen, which shows one player. A **short sound** is a piece of unknown kind that is
no longer than a few seconds, such as the chime of a message in a browser.

## 1. What the panel shows

### States

The gallery has a picture of each, `state-media-<name>`.

| Name | What it is | What is special in it |
|---|---|---|
| `collapsed` | As the panel opens | Only the list. The line at the bottom tells who the piece is by. |
| `main` | One player, paused | The whole page. |
| `playing` | It plays | The row, the line and the lamp are lit. The time runs. |
| `short` | A short sound is chosen | A drawn sign for its picture. It says that it does not take the bar. |
| `other` | A row is chosen while another player plays | The line says who plays, with Alt X. |
| `video` | A film whose length was not told | A dotted line without a mark, "—:—" for the time. No other place can be chosen. |
| `podcast` | An episode, faster than usual | Its speed stands beside who it is by. |
| `book` | A part of a book | |
| `seek` | Another place is being chosen | A mark is moved over the line, the clock shows where it is, Enter goes there. |
| `asked` | The jump is on its way | A hollow mark, "Asked for". |
| `radio` | A stream | A place without a length: the time runs on a dotted line. |
| `noart` | It has no picture | The sign of its kind, large. |
| `stale` | No news has come for a while | Nothing is shown as playing: "Was playing". F5 reads again. |
| `kept` | A player is kept on the bar by hand | A pin instead of the bar's sign. The switch over the list is off. |
| `many` | Six players, two of them play | "… plays too", and Alt X stops both. |
| `search` | Words are looked for | Short sounds are found even if the settings hide them. One that was found stays in the list for as long as it is chosen. |
| `nomatch` | Nothing has these words | |
| `gone` | The chosen player was closed | It stays, faded, until another row is chosen. |
| `unsure` | Nobody knows whether it was paused | "… may still play". Alt K asks. |
| `empty` | No player is open | |
| `refreshing` | The players are read again | Everything stays usable. |
| `settings` | The panel's settings | |
| `messages` | What the panel has said, the second tab of the settings | |
| `bar` | The second tab: this player on the bar | |
| `down` | The daemon does not answer | |

### The line over the list

| Part | Key | What it does |
|---|---|---|
| Search | any letter | Looks through titles, players, artists, albums, kinds and states ("playing", "bar", "kept"). |
| Read again | F5 | Asks the daemon to read all players anew. |
| Switch | Alt A | On: the bar follows what plays. Off: it keeps one player. Its sign is the bar's, or a pin. Switching it off keeps the player that has the bar now. |
| Settings | Alt Enter | |

### A row

From the left: the picture of the player, the title of the piece, the bar's sign or a
pin if this player has the bar, how it stands, its place, and a line at the bottom
that shows the place in the piece.

| It stands | Sign | Colour |
|---|---|---|
| It plays | play | lit, heavier, with a lamp at its picture |
| It is paused | pause | grey |
| It is at its end | check | grey |
| It played when news last came | clock | grey |
| Nobody knows | question mark | amber |
| It was closed | the word "Closed" | amber, a dashed ring around its picture |

A place that was not told is "–". While something is asked of the player a wave runs
at the bottom of its row.

Rows stand under "Players" and "Short sounds". Their order is made when the panel
opens: what plays, what has the bar, the rest, each group by what began last. It does
not change while the panel is open; a new player is added at the end of its group.

### The page

**Head.** The player's picture, the title, how it stands and in which program
("Playing · Clipyard in Lantern"). The large button plays or pauses. Beside it:

| Key | What it does | It sleeps when |
|---|---|---|
| Alt P, Enter | Play or pause | The player says it cannot be started, or paused. A pause is possible at any time. |
| Alt B | The piece before | The player gives none. |
| Alt R | Back 30 seconds | It allows no other place; it is at its start. |
| Alt F | Forward 30 seconds | It allows no other place; it is at its end. |
| Alt N | The next piece | The player gives none. |
| Alt O | Shows its window | It has none to show. |

**First tab, the piece.** Its picture over the whole width, never cut: what it leaves
free is filled with itself, large and out of focus. Under it one line of names (who it
is by, the album, the speed if it is not the usual one). Then the line of time, with
small marks at even times and the length at its end. Then the place in large figures
with two buttons: Alt T chooses another place, Alt E opens the Audio panel at this
player.

**Second tab, F7, on the bar.** *Keep on bar* (Alt I) and *Buttons*: whether the two
side buttons on the bar go from piece to piece or by 30 seconds. *Automatic* takes
pieces for music and 30 seconds for everything else. Each choice is drawn as the bar
would look. Enter, Tab and Shift Tab keep what is chosen. While something else is under way it
stays in the hand, and the line says what that is.

Alt I in the narrow list first opens this tab and says what the key does. A second
press does it.

### Choosing another place

Alt T opens the line from anywhere, also from the narrow list, and Escape goes back to
what was seen before. A press on the line opens it too; then the marker stays there.
The settings can be opened meanwhile: the choice waits behind them.
Nothing jumps while a place is chosen.

| Key | What it does |
|---|---|
| ← → | 5 seconds, with Shift 30 |
| ↑ ↓ | The next small mark |
| Home, End | The start, the last second |
| 0 to 9 | Types a time from its end: `230` is 2:30, `10203` is 1:02:03. A digit that would go past the end begins anew. |
| Backspace | Takes the last digit back |
| the hand | Moves the mark. Letting go leaves it there. Pulled far off the line, the mark goes back. |
| Alt R, Alt F | Move the mark by 30 seconds |
| Enter, Tab, Shift Tab | Jumps. Tab then goes on to the next field as everywhere, and the line of time is the only one on its tab. |
| Escape, anything else | Nothing jumps |

A place that nobody has moved is no jump. One that is chosen while something else is under way
waits for its turn. Only if a pause waits there already, the place stays in the hand, and the
line says why.

If another piece begins meanwhile, the choice is dropped and the line says so.

### The settings

| Setting | Usual | What it does |
|---|---|---|
| Bar follows what plays | on | The switch over the list, Alt A |
| Short sounds take the bar | off | Whether a chime may take the bar and the media keys |
| Show short sounds | on | Off: only a search finds them |
| Short is up to | 10 s | 1 to 60 seconds |
| Media keys | | To read: what the three media keys do now |

Enter, Tab and Shift Tab keep a number that was typed, and Tab goes on to the next field. While
something else is under way it stays in the hand, and the line says what that is.

The second tab, F1, has the messages of the panel since it started.

### The other keys

| Key | What it does |
|---|---|
| Alt X | Pauses everything that plays. It never starts anything. It works everywhere in the panel, also while something else is under way: then it is next. |
| Alt K | Asks how a player stands of which nobody knows |

### The line at the bottom

The first of these that is true:

1. The daemon does not answer.
2. Something is under way ("Pausing …", "Going to 2:30"), and what is next.
3. The players are being read.
4. It is not known whether a player obeyed.
5. The chosen player was closed.
6. No news has come since a time of day.
7. Another player plays.
8. In the narrow list, who the piece is by; else, who has the bar.

## 2. What the panel needs, and what the daemon has

The daemon is `bar-daemon`. Its names are those of
`daemons/bar/crates/bar-daemon-core/src/model.rs`. All
of it comes in one message, `media.changed`, with the whole `MediaState` each time;
the first one comes in the snapshot, under `media`. In `media-core` it is
[`News::Told`](core/src/seam.rs), with a `Told` for each player.

### What it tells

| The panel needs | `media-core` | The daemon's field | How to map it, and what is missing |
|---|---|---|---|
| Which player | `Told::key` | `MediaPlayer.id` | The core gives it a number of its own that stays while the panel runs. |
| The program | `Told::app`, `Told::via` | `identity`; `source.service` | With a known `service`: `app` is the name of the service and `via` is `identity`. Else `app` is `identity`. **Never keep, log or show `source.url`.** |
| The kind | `Told::kind` | `content_type` | As it is. `content_type_source` is not needed. |
| Plays or not | `Told::plays` | `playback_status` | `"playing"`. `"stopped"` is shown as paused. |
| Title, artist, album | `title`, `artist`, `album` | the same | As they are, "" for nothing told. |
| Its picture | `Told::art` | `art_url` | A name to fetch the picture by. **Missing:** a file in the daemon's care. `art_url` may be an address on the internet, and the shell must not fetch it. |
| The length | `Told::length` | `length_us` | Milliseconds. 0 is `None`. |
| The place | `Told::place` | `position_us`, `position_observed_at_unix_ms` | The place and the moment it was read, in the panel's clock. **Missing:** a way to tell "at the start" from "not told"; both are 0. Until then: `None` if place and length are both 0. |
| The speed | `Told::speed` | `playback_rate` | Thousandths. Not a number, below 0: 1000. |
| What it can do | `Told::can` | `can_play`, `can_pause`, `can_seek`, `can_next`, `can_previous`, `can_raise`; `can_control` | All but `raise` are false if `can_control` is false. |
| The bar's side buttons | `Told::buttons` | `control_mode` | `automatic`, `tracks`, `seek`. |
| Who has the bar | `News::Told::bar` | `active_player` | **Missing:** the daemon knows no short sounds, so a chime takes the bar. |
| Who is kept there | `News::Told::kept` | `pinned_player` | As it is. The daemon forgets it when the player closes. |
| The daemon does not answer | `News::Down` | no connection, or `available` is false | |
| News has stopped | `News::Silent` | no connection while players are known | With the time of day of the last message. **Missing:** a sign of life. While the connection stands, silence means that nothing changed. |
| Whether something asked was done | `News::Answer` | the reply to `media.operation` | A reply is `Done`. The error "MPRIS operation timed out" is `Unknown`: the player may have obeyed. Any other error is `Refused`. **Missing:** a code for the time-out; today only its text tells it. |
| What a short sound is | `News::Rules` | **missing** | See `Rules` below. |

What the panel works out by itself: that a player **was closed** (it is no longer in
the message), that **another piece began** (title, artist or album changed; the daemon
has no number for a piece, `mpris:trackid` is not passed on), and **which began last**
(the daemon knows it but does not say).

### What it asks

`media-core` gives each request a number; the answer comes back with it. All go to
the method `media.operation`.

| The panel asks | `media-core` | `MediaRequest` today | What is missing |
|---|---|---|---|
| Play | `Want::Play` | `play`, `player_id` | |
| Pause | `Want::Pause` | `pause` | |
| Pause everything | one `Want::Pause` for each | `pause`, once for each | **One request for all.** Between two requests another player can start. |
| The next piece, the one before | `Want::Next`, `Want::Previous` | `next`, `previous` | |
| Go to a place | `Want::Go` with `to` and `by` | `seek` with `offset_seconds: by` | **Jumping to a place.** The daemon has only steps of whole seconds from where the player is. The jump therefore lands off by what the estimate is off, and by up to a second. MPRIS has `SetPosition`, which needs the number of the piece. |
| 30 seconds back or on, when the place is not known | `Want::Step` | `seek` | |
| Show the window | `Want::Raise` | `raise` | |
| Keep a player on the bar | `Want::Keep` | `select` | Forgotten when the daemon ends. |
| Let the bar follow | `Want::Follow` | `automatic` | |
| The bar's side buttons | `Want::Buttons` | `set-mode`, `mode` | Forgotten when the player closes, or the daemon ends. |
| Read again | `Want::Read` | **missing** | The answer comes after the message. Reading a snapshot gives back what the daemon has, not what the players say. Alt K needs the players asked. |
| What a short sound is | `Want::Rules` | **missing** | The limit in seconds, and whether they take the bar and the media keys. The daemon decides both, so it must know and keep them. |
| Show the player in Audio | `Want::Audio` | none, and none is needed | This one is for the shell. |

*Show short sounds* is only about this panel. It needs a place where the shell keeps
the panel's settings; none exists yet, so it is forgotten when the shell ends.

The plan suspected that seeking is missing. It is not: steps are there. What is
missing is going to a place.

## 3. How the place is estimated

The daemon does not ask players for their place again and again. It tells a place
together with the moment at which it was read. Between two messages the panel counts
on by itself.

- A `Spot` is a place and the moment it was read, both in milliseconds. The moment is
  in the panel's clock, a count that only goes up. Whoever maps `…_unix_ms` compares
  the clocks once for each message: `moment = now − (unix now − observed)`.
- `place_at(spot, speed, runs, length, now)` is `spot.at` while the player does not
  play, and `spot.at + (now − spot.seen) × speed ÷ 1000` while it does, but never more
  than the length. Whole numbers only. If `now` lies before the moment, no time has
  passed.
- **It counts only what is known.** After news has stopped, or while it is not known
  whether the player obeyed, the place stands still at the moment when that began.
- The place is shown in whole seconds, cut off. `next_second` says when the shown
  second changes, so the panel wakes once for each second and not at all while nothing
  plays.
- A message replaces the estimate, whatever it was. Nothing is smoothed: a jump back
  by a second shows that the player and the panel had drifted apart.
- **A jump** is shown as asked for until a message shows a place that was read after
  the request and lies near it (two seconds, or as far as it can have played since).
  If the daemon has said "done" and no such message comes within a second and a half,
  the place that was asked for is taken as the new one: some players do not tell that
  they jumped.
- At the end of a piece the estimate stops at the length. The panel does not decide
  what comes then; the player tells.

## 4. What the panel promises

Each has a test of the same name in `core/tests/promises.rs`; those marked P are also
tried on random events in `core/tests/chance.rs`.

| Name | Promise | |
|---|---|---|
| `media.place.end` | The place that is shown never lies past the end of the piece. | P |
| `media.place.still` | The place of a player that does not play does not move. | P |
| `media.place.known` | The place counts on only while it is known that the player plays. | P |
| `media.place.forward` | Between two messages the place never goes back, but for a jump that was asked for. | P |
| `media.place.wake` | At the moment the panel wakes, the shown second is another one, and just before it was not. | P |
| `media.list.once` | Every player has one row, and no two rows have the same number. | P |
| `media.list.still` | A message does not change the order of the rows that were there. | P |
| `media.list.chosen` | The chosen player is one of the list, and there is one whenever the list has any that can be seen. | P |
| `media.list.closed` | A player that was closed is shown only while it is the chosen one. | P |
| `media.bar.one` | At most one player has the bar, and it is open. | P |
| `media.ask.can` | Nothing is asked of a player that the player says it cannot do. | P |
| `media.ask.offered` | A command that is offered does something, and one that is not offered sends nothing. | P |
| `media.ask.one` | One thing is under way at a time, and at most one waits. | P |
| `media.stop.only` | Alt X never starts anything. | P |
| `media.stop.next` | A pause is never refused because something else is under way: it is next. | |
| `media.stop.truth` | "Paused" is said only when the daemon has told it. | |
| `media.unsure.kept` | What was not confirmed stays marked so until the daemon tells it. | |
| `media.jump.enter` | Choosing a place asks nothing of the player; only Enter, Tab and Shift Tab do, and only for a place that was moved. | P |
| `media.jump.inside` | A jump leads to a place in the piece, and never to its very end. | P |
| `media.jump.piece` | A jump that was meant for one piece never happens in another. | P |
| `media.end.sure` | Everything that is under way comes to an end, also when no answer comes. | P |
| `media.guard` | A key that was meant for before a change does not undo the change: 700 ms after a player started or stopped by itself, the button says so instead. | |
| `media.short.found` | A short sound that a search has found can be seen while it is chosen, and no longer. | |
| `media.short.bar` | Unless the owner wants it, a short sound does not take the bar. | The daemon's to keep. The made-up one does. |
| `media.url.kept` | No address of a page or a film reaches the panel. | Nothing in the seam can hold one. |

## 5. Questions for the owner

1. **Which player gets the media keys?** The panel says "the bar and the media keys"
   and shows what the keys do for the player that has the bar. The daemon's operations
   without a `player_id` go to `active_player`, which is the same one. Is that meant to
   stay so?
2. **Should the pin and the buttons be remembered?** The daemon forgets both when the
   player closes. The page therefore says "keeps the bar until it closes". For a
   browser, closing means every tab.
3. **How is "no news" to be known?** The design shows "No news since 08:49". With an
   open connection the panel cannot tell silence from peace. Either the daemon sends a
   sign of life, or this state is shown only after the connection broke.
4. **What happens to a player that stopped?** MPRIS has "stopped" beside "paused". The
   design has no word for it, so it is shown as paused.
5. **What if a player does not obey?** The design has a state for "nobody knows" but
   none for "it said no". The panel says so in the line at the bottom, "… did not do
   it", and nothing else changes.
6. **May pictures from the internet be shown?** Many players tell an `https` address
   for their picture. Fetching it tells a stranger what is played. The panel shows only
   what it is given; someone has to decide who fetches, and whether.
7. **Is Alt K worth its key?** It is needed only in the state `unsure`, which exists
   because the daemon gives up on a player after two seconds.
8. **Are the words of a warning amber?** In this design they are; in the shared frame
   only the ground under them is. The panel follows its own design (`Looks::amber`).
   One of the two should hold for all panels.
9. **Is a long title cut, or set smaller?** This design cuts it after two lines and
   shows it whole in a tip; the shared frame makes the letters smaller until it fits.
   The panel follows its own design (`Looks::brief`).
10. **May well-known players have their own signs?** The design draws the marks of
    companies. This repository has none of them, so a player gets a sign for what it
    plays: music, film, episode, book, or a page in a browser.
11. **What on a small screen?** With 720 pixels in height the line of time and its two
    buttons lie below the edge until the page is scrolled, because the picture keeps its
    size. Alt T scrolls there by itself. Should the picture shrink?

### Answers of the owner (31 December 2026)

The numbers are those of the questions above. "As built" means nothing changes. The
full list of decisions is in `docs/decisions.md`.

1. Yes. The media keys act on the player that has the bar. As built.
2. Remember both, for each player: the pin and the chosen buttons come back when the
   player starts again. The daemon has to keep them.
3. "No news" is shown only after the connection to the daemon broke. The daemon sends
   no sign of life. A panel holds its last data for about a second before it says that
   the daemon is away.
4. A stopped player shows as paused. As built.
5. A player that does not obey gets the line at the bottom. As built.
6. Yes. The daemon fetches the picture and keeps it; the shell never asks the network.
   A switch turns this off, and it is on by default.
7. Alt K stays. As built.
8. A warning has an amber ground and words in their normal colour, in every panel. The
   panel's own look for this (`Looks::amber`) goes.
9. A long title is cut after two lines and shown whole in a tip, in every panel. The
   shared frame changes to this.
10. No company marks. A player gets a sign for what it plays. As built.
11. Yes. On a low screen the picture gets smaller until the line of time and its
    buttons are in sight without scrolling.
