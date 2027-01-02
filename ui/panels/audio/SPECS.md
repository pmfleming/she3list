# The Audio panel

What sounds, where, how loud, and whether a microphone is open. One row for each output,
each microphone and each program that plays or listens. The page of each is one picture,
in which sound always goes from left to right: where it comes from, the thing itself, its
level as a fan of waves, and where it goes. This file was written before the code. It says
what the panel shows, what it asks of the daemon, and what it promises.

The panel has three parts:

| Part | What it is |
|---|---|
| `core` (`audio-core`) | What the panel knows and decides, as plain Rust: levels, mute, the list, what is asked. It knows nothing of GPUI, of the wire or of the clock on the wall. |
| `src` (`audio`) | The panel described to the frame, in words, signs and pictures. |
| `src/pretend.rs` | A made-up daemon for the gallery, the tests and the shell until the real one is connected. |

Words used here. A **device** is an output or a microphone. A **thing** is a device or a
program. A device is **in use** if sound goes there, or is taken from there, unless a
program was told otherwise. The **level** is a number of percent. A program **follows**
if it goes wherever the sound goes, and **stays** if it is kept on one output. A program
**listens** if it takes sound from a microphone. A headset is in **call quality** while its
microphone is used; else it is in music quality. A daemon is **whole** if it can do what
section 2 lists; today's is not.

## 1. What the panel shows

### States

The gallery has a picture of each, `state-audio-<name>`.

| Name | What it is | What is special in it |
|---|---|---|
| `collapsed` | As the panel opens | Only the list. The output in use is chosen. |
| `main` | The output in use | Nothing plays; the fan of waves is its level. |
| `editing` | The level is in the hand | A dotted wave marks where it was. "Heard at once · was 85%". |
| `leap` | A jump upwards waits for Enter | A dashed wave and a blue number are where it leads; the bright wave is what is heard. |
| `muted` | The output is muted | Grey waves, the number keeps the level. |
| `input` | The microphone, shut | |
| `open` | The microphone, open | The way to those who listen is lit; a small line shows what is heard. |
| `buds` | A headset is in use | Two programs play on it. |
| `pickmic` | A headset's microphone, not in use | The line at the bottom says that the headset drops to call quality. |
| `calls` | Call quality | Sand, dotted. Alt N leads back to music quality. |
| `pick` | Another output | Dashed ways show what would move there. |
| `app` | A program is being sent to another output | The marker is on the goals. |
| `appmuted` | A muted program | |
| `many` | Long names, eight programs | Seven places on a picture; "1 more ↓". The name in the head is cut after two lines, a tip has all of it. |
| `twins` | Two monitors of one make, a program that plays twice | What tells them apart stands beside each name, in the list and on the picture. |
| `sockets` | Empty sockets are listed | Two pale rows, "Nothing plugged in". |
| `search` | Words are looked for, in the narrow list | |
| `nomatch` | Nothing has these words | |
| `gone` | The headset in use was switched off | Amber: where the sound is now, and that the microphone is shut. Its row is gone. |
| `asked` | Another output was asked for | A wave runs under the search until the daemon shows it. |
| `unsure` | The microphone was to be shut, and nobody knows whether it is | Amber everywhere, the switch too. |
| `unsureout` | A level was asked for, and nobody knows whether it holds | "85 % ?" |
| `none` | No output | |
| `today`, `todaymic` | What today's daemon can say and do | Two rows, steps of 5. |
| `refreshing` | Everything is read again | All stays usable. |
| `settings` | The settings | Five switches. |
| `messages` | What the panel has said, the second tab of the settings | |
| `down` | The daemon does not answer | |

The design has one more, `away`: a headset that is known and not connected. The owner
decided that only connected devices are listed, so there is no such row. For the same reason
the group *Not here* is gone, and in the settings *Show not connected*. Sockets with nothing
in them are listed only if the setting *Show empty sockets* is on: see "An empty socket".

### The line over the list

| Part | Key | What it does |
|---|---|---|
| Search | any letter | Looks through names, connections and kinds, titles and what is said of a row ("muted", "open", "paused", "bluetooth", "output"). |
| Read again | F5 | Asks for everything anew. |
| Switch | Alt W | On while a microphone is open. Off shuts **every** microphone; on opens only the one in use. If nobody knows whether one is open it is amber and can only shut. |
| Settings | Alt Enter | |

### A row

From the left: the picture, with a green dot if it is in use; the name; signs; what it is
now.

| Group | Order | Right end |
|---|---|---|
| Outputs | the one in use, then those that were there first, then empty sockets | the level; "Muted"; "Nothing plugged in" |
| Microphone, or Microphones | the same | "Open", "Shut", "Open?", or "Opening", "Shutting"; "Nothing plugged in" |
| Programs | those that were there first | the level; "Muted"; "Paused" |

| Sign | Meaning |
|---|---|
| an ear | It listens; or somebody listens to this microphone. |
| a pin | It stays on one output, or waits for it. |
| a headset, amber | It is in call quality. |

A level nobody knows is "–". A level that was asked for and not confirmed is amber, with a
question mark. A group without rows has no heading, but *Outputs* always has one: that
there is none is worth knowing.

### Two of one name

A headset and its microphone are often called the same, a program can play twice, and two
monitors can be of one make. Then a few quiet words stand after the name, in the row, on
the picture, and wherever a sentence, a button or a reason names the thing: "Play on Desk
monitor, USB". It is the first of these that tells all of that name apart:

1. what it is: "Output", "Microphone", "Program";
2. how it is connected;
3. what it plays, or its whole name;
4. a number, in the order in which they came: "No. 2".

A thing can also be called as a part of the panel is: "Microphone" as the heading of the list,
"Sound" as a tab, "Follows" as the first place that a program can go to. Then the same words
stand after its name, by the same order, also if it is the only one of that name. That it is a
microphone does not tell it from the heading over the microphones, so there how it is
connected comes first: "Microphone, USB". The place that a program waits for can have the
name of a device that is here; it is "Desk monitor, Not here".

A thing that was told without a name is called by its whole name, or else by its key. What is
said once, when something was done, came or went, has the name alone: "Sound on Desk
monitor · 55%".

So everything that a screen reader is told of has a name of its own. The fields say whose
they are: "Level of …", "Sound of …", "Where … plays", "What plays, beside …".

### What a screen reader is told of the pictures

The waves are a slider with the level as its value. The programs beside a device, and the
places that a program can go to, are a list of things, and each of them is told by itself:
its name, what is written under it, and in words what only its line, its colour or its sign
shows, such as "On Laptop speaker · Would move here" or "Stays there". A press on one by the
screen reader is a press in its middle. The list itself says where the marker is, "At Plover
buds, 3 of 4", and how many are not seen.

In a row every sign has words: "Call quality", "Somebody listens", "Stays on Desk monitor".
A level in another colour says "Asked for" or "Not confirmed" beside the number.

### An empty socket

A socket for headphones or a microphone can say that nothing is in it. While the setting
*Show empty sockets* is off, and it is at first, such a socket has no row and no words, but
for one that is in use and a microphone that is open or may be. When the setting is on, it stands after the others of its kind, pale, with "Nothing plugged in".

**What it says is no proof:** some sockets do not notice what is in them. So:

| | |
|---|---|
| It can be looked at | Its page is that of any device; the head says "Nothing plugged in". |
| It can be used | Alt O. The sound goes there, whatever it says. While it is in use it is listed also with the setting off, with an amber dot. |
| Its level and its mute can be set | As for any device that is not in use. |
| No program can be sent there | It is not among the goals, and nothing can be pulled onto it, until it is in use. |
| It is no way back to music quality | Alt N looks for a microphone that is there. |
| An open microphone in it counts | The switch over the list is about every microphone. It names this one and shuts it. While it is open, or may be, it has a row also with the setting off, which says "Open" or "Open?", not "Nothing plugged in", and is not pale. When it is known to be shut, the row goes; if it was the chosen one, the panel is where it opens. |

When something is plugged in, a device has come, and when it is pulled out it has gone: the
panel says so, as of any other. Only a socket that stays in use stays the same.

### More than can be shown

A program can open any number of streams, and can call itself what it likes. So there are
bounds:

| What | At most |
|---|---|
| outputs, and microphones | 40 of each, empty sockets among them. The one in use is always one of the 40. |
| programs | 120 |
| a name, a title | 200 letters, then "…" |
| a key | 1000 letters. A thing with a longer one is only counted. |

If there are more, they are kept in this order, and of each group the ones that are told
first:

1. the device in use;
2. a microphone that is open or may be, and a program that plays or listens;
3. all others;
4. empty sockets.

The rest has no row and is not found by the search; the heading says how many there are:
"120 of 10002". An open microphone among the rest counts for the switch, which shuts it with
all others, also if none has a row. A program that listens to a microphone without a row "may
hear you": it is never said to hear nothing. Of a kind of which some had no row it is not
said that a device came: it may only have got a row.

### The page

**Head.** The picture, the name, and what it is now ("In use", "Not in use", "Follows …",
"Stays on …", "Asked for"), with a dot: green if sound can go there, amber if something is
wrong. A tip has the whole name.

The large button is what Enter does:

| It is | Button |
|---|---|
| a device in use | Alt T, *Set level* |
| another device | Alt O, *Use* |
| a program | Alt E, *Send* |
| nothing found | Escape, *Clear* |
| no thing at all, or the daemon does not answer | Alt R, *Read again*, *Ask again* |

Beside it:

| Key | What it does | It sleeps when |
|---|---|---|
| Alt Q | Quieter by 5% | 0% already; no level is known; it was not confirmed. |
| Alt L | Louder by 5%. Ends the mute of an output or a program. | 100% or more already, and not muted. |
| Alt U | Mutes, or lets it sound again | It is a microphone: Alt W. |
| Alt B | Opens the Bluetooth panel at it | It is no Bluetooth device. |

**In the narrow list the first press of Alt Q, Alt L or Alt U opens the page and names
the command; the second does it.** That is the rule of all panels; the design has them
act at once. Alt B and the letter of the large button act at once.

These work on every page and have no button of their own, or one elsewhere:

| Key | What it does | Where it is seen |
|---|---|---|
| Alt O, Alt T, Alt E | Use, Set level, Send | on the large button, when it is that |
| Alt N | Back to music quality: another microphone is used, shut | under the picture of what is in call quality |
| Alt K | Reads what was not confirmed | in the line at the bottom |
| Alt R | Reads again | on the large button, when the daemon does not answer |

Everything that sleeps says why, in at most 8 words, a name counted as one: a command, a
field, a tab, and the large button when it is only pale. Enter says the same in the line at the
bottom, where "Enter Send" is pale then. What only has to wait for something else is not pale.

**The picture of an output.** On the left the programs that play, each on a seat. A line
goes from those that play here into the output; it is as thick as the program is loud, and
grey if nothing is heard of it. Those that play elsewhere stand there without a line; if the
output is not in use, dashed lines show who would move here. In the middle the output, on
the right its level and the switch for its sound.

**The picture of a microphone.** The microphone, its level, a gate, and those who listen.
The gate says *Open*, *Shut* or *Open?*. While the microphone is open and somebody
listens, a small line shows how much is heard; the panel itself never listens.

**The picture of a program.** The program, its level, the switch, and where it can go:
*Follows*, then every output. If it waits for an output that is not here, that one stands
among them, pale. This is no row: it is what is known of the program.

There are seven seats on a picture at most. What is more is counted at the end of the
column, "3 more ↓". The arrows bring it in, and so does a press on the count: the marker is
then on the first of those that came in. The wheel does nothing there: the frame passes it
to no panel.

A program that only listens plays on no output. In place of the goals its page says *Plays
nothing*.

**The fields** have this order for Tab: the level, the programs or the goals, the switch.

**On a low screen** the whole picture is drawn smaller, down to what its room allows, so
that everything on it stays in sight. The hand works on it in the same way.

**What is under the pointer** is said in the line at the bottom: "Tidewater plays here".

### The level

| Hand or key | What it does |
|---|---|
| Alt T, or Enter on the marked field | Takes the level into the hand. |
| ← ↓, → ↑ | 5% down, 5% up. With Shift 1%. |
| Home, End | 0%, 100%. End waits for Enter if that is much louder. |
| digits | Type a level. It is only asked for with Enter. A digit that would lead above 100 begins a new number. |
| Backspace | Takes the last digit back. |
| Enter | Keeps it. |
| Escape | Brings back what was there, the mute too. |
| Tab, Shift Tab | Keeps it, as Enter does, and goes to the next field or the one before. Only Escape brings back what was there. |
| Alt Q, Alt L | 5% down or up, without taking it into the hand. With Shift the same: the engine does not tell a panel that Shift is held with Alt. |
| The pointer | Takes the level at the wave under it. It has to be near a wave. Near the bright one, the level does not jump. Pulled far away from the waves, the level is what it was; it goes on when the pointer comes back. What is much louder waits until it lets go, and after a click for a second one. A key that is pressed meanwhile has the level until the pointer moves on. |

A level is heard while it is moved: all that is quieter, and what is louder by up to 30%.
**More than 30% louder in one move is not asked for until Enter or Tab is pressed or a pull ends.** The 30% are counted from the level that was asked for last, or told if nothing is
on its way. If the daemon has answered and then tells something quieter, somebody else has
set that, and they are counted from there. So a slow pull and the arrows are heard all the way, and End, a number that was
typed and a press far away are not. Until then it looks like a typed level: the bright wave
stays at what is heard, a dashed one is at the new level with its number, and the line says
"Much louder · Enter sets 100%", or in a pull "let go to set 100%". What waits never goes off by
itself: only the next move may be within 30% again. Escape forgets it: nothing was heard, so
nothing has to be brought back. A pull away from the waves to a level that was much louder
waits too. When Escape, or going to another thing, brings back what was there before, that
is asked for at once, however loud: it was heard a moment ago. A mute does not count: what is
muted has the level that it keeps, so the first sound after a mute is counted from that.

**A click is no pull.** The pointer that goes down on a wave far above the level and lets go there
sets nothing yet: the level stays in the hand, and the line says "Much louder · Enter or click
again sets 90%". Enter or Tab sets it, and so does a second click on the same wave; a click on another
wave is a first one again. Escape forgets it, and so does a press on another row or on another part
of the picture. A button does what it says, and the click waits on. But "Louder" and "Quieter"
change what waits by 5%, as their keys do, and that waits for Enter or Tab alone. It is a pull, and no
click, once the pointer has gone 3% or further from where it went down, or away from the waves, also
if it comes back.
How long the button is down does not count. The line says so from the moment the button goes down, so
Enter and Tab set the level then too, at once. What the pointer does after the key, moving or letting
go, asks for nothing.

**Letting go sets only what the pointer has pulled.** Any other key for the level that is pressed
while the button is down makes of the level what it always does, and what waits then is the key's:
the line says "Much louder · Enter sets 95%", and when the button goes up it goes on waiting for
Enter or Tab, as it does when the button went up before the key. That is so after a click, after a
pull and after a second click, for a jump, and for every level that was typed. Once the pointer then
changes the level, it has it again: the line names the level under it, and says what letting go does.
A hand that only trembles changes nothing, and what waits stays the key's. Neither does a move that
is refused, as while another request is on its way: what waited before goes on waiting.

**Another page while the button is down**, such as the settings or the log, ends the hold, and
nothing is set. What waited goes on waiting behind it, as if the button had gone up before. The
hold does not begin again when the page comes back before the button goes up: moving and letting
go ask for nothing. So it is with every end of a hold. A level that is taken into the hand
after that is not the pointer's. Another tab leaves the level unchanged, and nothing waits.

**One rule holds all of this.** A level that is more than 30% above what is heard is asked for from
four places: Enter or Tab, a second click, the end of a pull, and what brings back what was
there before. The record refuses it to everything else, whatever led there.

**Something else sets the level while the pointer holds it.** The hold ends. The wave goes to
what is heard, and the line says "Laptop speaker set to 20% elsewhere · take hold again to
change it". The pointer is still down, but it holds nothing: moving it and letting go ask for
nothing. It does not matter whether it had moved before, or whether the other level is quieter or
louder. Something else means: a level that the hold has not asked for. What it has asked for is
told later, and does not end it. Until the last request is answered, neither does a level between
those that it has asked for: the daemon may be on its way there. A request that is on its way
when the hold ends may still be done; it is then told like any other change.

What the keys have set stays in the hand when something else changes the level. But if that made it
so much quieter that the level in the hand is now more than 30% above it, that one becomes a jump
that waits: the bright wave goes to what is heard, a dashed one stays where the hand was, and
the line says "Much louder · Enter sets 80%". Escape then leaves what the other one has set. The
same goes for what was wanted while an earlier request was on its way: if somebody else has made it
so much quieter by the time of the answer, it is not sent after it. It waits in the hand, or if the
hand is empty it is given up, and the line says how loud it is.

**Something else mutes it while its level is in the hand.** Going on would let it sound again, for
moving a level ends its mute. So the hand is empty from then on, and the line says "Laptop speaker
muted elsewhere · take hold again to change it". It stays muted:

- The pointer holds nothing. Moving it and letting go ask for nothing, whether it had moved before or
  not.
- What the keys have moved or typed, and a jump that waits for Enter or for a second click, is
  dropped. Enter does not let it sound again, and neither do keys that were on their way: until two
  seconds after the last of them they only make the line say the sentence once more.
- A level that the keys have only taken, and not moved, stays in the hand: nothing is asked for before
  another key moves it.

A mute that the hand itself has asked for, or Alt M here, ends nothing: it is its own, also if the
daemon tells it late. A request that was on its way when the hand lost the level may still be done,
and moving a level lets it sound; it is then told like any other change. With a microphone the hand
keeps its level, for moving that never opens it. The line says "shut elsewhere" then.

A key that is held does not run away from a slow daemon: a step that would lead more than
30% above what was asked last is not done, and the line says why.

If Enter cannot set a level because something else is under way for the same thing, such as
its mute, the level is not kept, and the line says so: "100% not set · Sound on for Laptop
speaker: wait".

Moving the level of an output or a program ends its
mute; that of a microphone does not open it. Typing does not change anything before Enter.

Above 100% the sound is amplified and can be distorted. The panel never asks for more than
100%. If something else has set it, the panel shows the true number, all waves are bright,
*louder* sleeps, and *quieter* goes to 100%. In the hand, too, it stays as it is until it is made quieter. What is muted above 100% sounds again at 100%.

At 0% nothing is heard, but that is not the same as muted: the switch is on, and the number
is 0.

### Sending a program

Alt E on a program, or a press on a goal. ↑ and ↓ go through the goals, Enter sends it.
On the page of an output a program can be pulled from its seat onto the output. On every
seat of a program a press goes to that program's row.

### Changes by others

The daemon tells what changes elsewhere: a volume key, another program, a headset that is
switched off. The panel follows.

- If the output or the microphone in use goes, the line at the bottom is amber and says
  where the sound is now and how the microphone stands.
- For 700 ms after such a change Enter and the letters do nothing but say what changed: a
  key that was meant for the old output must not act on the new one. Shutting a microphone
  works always.
- For 700 ms after a microphone was shut, the first Alt W does not open it. The same for
  the sound of something that was muted elsewhere.
- **A press with the pointer is for what the button did.** When such a change makes a button ask
  the daemon for something else, the first press on it within two seconds does nothing, and the line
  says "This button has just changed · nothing done", or more of it if more is known: "Muted
  elsewhere just now · press again". The second press acts. The frame does that for every panel
  (`ui/frame/src/buttons.rs`); this panel says what its buttons ask for (`Looks::asks`):

  | Button | A press asks |
  |---|---|
  | The large one | to use this device; nothing if it is in use |
  | *Mute* | to mute this one, or to let it sound |
  | *Quieter*, *louder* | to move the level of this one, and to let it sound if it is muted |
  | The switch over the list | to open the microphone in use. To shut them counts as nothing, so such a press is never kept. |
  | *Music quality* | to use the other microphone |

  A change that the owner has asked for keeps no press back when it is done. If the use of a device
  or the opening of a microphone is refused, the same button may be pressed again at once. Only a
  microphone that was just shut is not opened by the very next press, whoever shut it. A press that
  was kept does nothing else either: a click on the waves that waits for a second one waits on.

### The settings

*General* has four switches of WirePlumber: *Call quality for earbuds* (off: their
microphones cannot be used), *Pause when output goes*, *Mute when Bluetooth goes*, *Mute
when unplugged*. A fifth is of the panel: *Show empty sockets*. The daemon hears nothing of
it, and nobody keeps it yet: it is off again when the shell has been started anew.
*Messages*, F1, has what the panel has said.

### The line at the bottom

The first of these that holds:

1. The service does not answer.
2. What is under way: a change, a microphone that opens or shuts, a level that was asked
   for.
3. What was not confirmed. A microphone before a level.
4. No output.
5. What went, and what followed.
6. What the chosen thing does: "2 programs play here", "Muted, keeps 60%", "Follows …".

## 2. What the panel needs, and what the daemon has

The daemon is `bar-daemon`. The names are those of
`daemons/bar/crates/bar-daemon-core/src` (`audio.rs`, `api/audio.rs`) and
`daemons/bar/crates/bar-audio-native/src/controller.rs`, which speaks to PipeWire.

**The old panel read nothing from PipeWire by itself.** There is no
`Quickshell.Services.Pipewire` anywhere in the QML. Its Audio row came from the daemon's
state and had at most two entries. The volume keys went through the old shell
(`GlobalShortcut` → `audio.adjust`), and for everything else it started another program, a
mixer. So all that is missing below is missing in the daemon; nothing was lost on the
way.

One message carries everything: `audio.changed` with an `AudioState`, first in the
snapshot under `audio`. The daemon watches the nodes `Audio/Sink` and `Audio/Source`, the
devices, and the metadata that say which are in use. It does not watch streams, which are
the programs.

### What it tells

| The panel needs | In the core | The daemon's field | How to map it, and what is missing |
|---|---|---|---|
| The outputs | `State::things`, `Kind::Output` | `sink_name`, `sink_description` | **Only the one in use.** Needs: every `Audio/Sink` that is connected. |
| The microphones | `Kind::Microphone` | `source_name`, `source_description` | The same for `Audio/Source`. Monitors of outputs are not microphones and must be left out. |
| Which one it is | `Told::key` | `sink_name`, `source_name` | The name of the node. It stays the same over a restart. |
| What it is called, whole | `Told::name`, `Told::full` | the descriptions | A short name is **missing**: descriptions of built-in devices are long and technical. `node.nick`, or the name of the port, may do. |
| How it is connected, what it looks like | `Link`, `Shape` | **missing** | From the device: `device.bus`, `device.form-factor`, and the port. |
| Which are in use | `State::output`, `microphone` | `available`, `input_available` | |
| Whether a socket is empty | `Told::empty` | **missing** | Today an empty socket is not told at all. The daemon has to tell every port of a socket (headphones, line, microphone) as a device of its own, with a key that is that of the port and stays the same whether something is in it or not. `empty` is `true` while the port's `available` is `no`; `unknown` is not empty. Other ports that are not available, such as those of a monitor that is off, are left out as before. |
| The level of an output | `Told::level` | `volume_percent: u8` | Of the output in use. It is cut at 100, so **a level above 100% is told as 100**; it should be told as it is. **While `available` is false, or `error` is set, it is 0 and means nothing**: map it to `None`. |
| The level of a microphone | `Told::level` | **missing** | |
| Muted | `Told::muted` | `muted`, `input_muted` | `false` also if nothing is known; map it to `None` when `available` or `input_available` is false. |
| The programs | `Kind::Program` | **missing** | Streams: name, title, level, mute, whether it is paused, whether it plays or listens. |
| What a program sounds on, and takes its sound from | `Told::at`, `Told::hears` | **missing** | From the links. |
| Whether it stays on an output | `Told::goal` | **missing** | The metadata `target.object`, and the name of an output that is not here. |
| Which microphone belongs to which headset | `Told::pair` | **missing** | Both nodes have the same device. |
| Call quality | `Told::call` | **missing** in `bar-daemon` | The profile of the headset. `bt-daemon` knows it: `selectedAudio.active_profile_key`. |
| How much is heard | `News::Heard` | **missing** | Peaks of the microphone in use, about ten a second, and **only while a program listens**: measuring opens the microphone too. |
| The four settings | `State::settings` | **missing** | WirePlumber's `bluetooth.autoswitch-to-headset-profile`, `linking.pause-playback`, `device.routes.mute-on-bluetooth-playback-removed` and `device.routes.mute-on-alsa-playback-removed`. |
| The daemon does not answer | `News::Down` | no connection; `error` | `error` is a sentence while PipeWire is not there. It means the same to the panel. |
| Whether something asked was done | `News::Answer` | the reply | **Missing:** codes. Every error is `audio-operation-failed` with a sentence, so a time-out, which may have worked, cannot be told from a refusal. |

### What it asks

Each request has a number; the answer comes back with it. The daemon does them in the order in which they were asked: once a later one is done, an earlier one is over. After the answer the panel waits
until a message shows the change.

| The panel asks | In the core | The daemon's method | What is missing |
|---|---|---|---|
| Read everything | `Want::Read` | the snapshot | A method that reads anew, tells the state and then answers. An older state must never come after a newer one: nothing in it says how old it is. |
| A level | `Want::Level` | **missing** | One exact level for any thing, by its name, together with its mute, in one step. |
| Louder or quieter | `Want::Step` | `audio.adjust {delta_percent}` | Used only while the daemon is not whole. It has the output in use only, and always ends the mute. To bring back a level that was muted takes a second request after this one. |
| Mute an output or a program | `Want::Mute` | `audio.setMuted {muted}` | Only of the output in use. |
| Shut every microphone | `Want::Shut` | `audio.setInputMuted {muted: true}` | It shuts only the one in use. **Another one that is open stays open.** It must answer *done* only when they are shut: a message that comes after the request is taken for the proof, and if none comes within 2 s the panel says that a microphone may be open. |
| Open the one in use | `Want::Open` | `audio.setInputMuted {muted: false}` | It should name the microphone, and refuse if that is not in use any more. As it is, a change in between opens another one: until the answer the panel shows both as perhaps open. |
| Use another output | `Want::Use` | **missing** | Sets the default output. |
| Use another microphone | `Want::Use` | **missing** | In one step: mute the new one, set it as the default, mute the one before. A microphone must not be open for a moment in between. |
| Send a program | `Want::Send` | **missing** | Sets or clears `target.object` of the stream. |
| Back to music quality | `Want::Use` of another microphone | **missing** | Needs nothing more, if WirePlumber switches the profile. |
| A setting | `Want::Set` | **missing** | Writes a setting of WirePlumber, and keeps it. |
| The Bluetooth panel | nothing, the shell opens it | | There is no such panel yet; until then the panel only says so. |

**With today's daemon the panel is `today` and `todaymic`:** the output and the microphone in
use, steps of 5, both mutes. `State::whole` is `false`, and everything else says "The
service does not pass this on yet".

## 3. How what moves with the clock is computed

The core never asks what time it is. Every call has a `Now` with two numbers: `ms` only
goes up, `utc` is the clock on the wall and is only used for the times in *Messages*.
`Model::due` is the next moment at which something happens by itself.

| What | From when | How long |
|---|---|---|
| An answer is waited for | the request | 5 s (`ANSWER_MS`), reading everything 10 s (`READ_MS`) |
| A message is waited for that shows what was done | the answer | 2 s (`SHOW_MS`) |
| Keys do nothing after a change by others | the message | 700 ms (`GUARD_MS`) |
| The first press on a button that it has changed does nothing | the same | 2 s (`STILL_MS` of the frame) |
| A microphone that was shut is not opened by the next press | the same | 700 ms |
| The last data stays when the daemon goes | `News::Down` | 1 s (`LOST_MS`), then the panel says so. Until then nothing can be asked. A daemon that only starts again is not noticed. |
| What is heard is shown | the last `News::Heard` | 1.5 s (`HEARD_MS`), then the line is empty |

A level in the hand goes to the daemon at once, unless it waits for Enter because it is much
louder. While an answer is on its way nothing more
is sent for that thing; the last level is sent when it comes. So the daemon never has more
than one level of one thing to do, however fast the hand is.

What the daemon tells while the keys have a level in the hand does not move it. If it is not an
answer to the hand, somebody else has set it: then Escape brings back that one. A level that
was taken and not moved yet follows: the volume keys have it until the hand does something. What
the pointer holds it loses then, and a mute from elsewhere takes it out of the hand of the keys
too: see "The level" in section 1.

## 4. What the panel promises

Each is named by its test in `core/tests/promises.rs`; those marked P are also tried on
random events in `core/tests/chance.rs`. Those marked D are about the drawing and are
tested in `ui/kit/src/fan.rs`, `ui/kit/src/flow.rs` or `src/picture.rs`, without a window.

The named tests are the proof; the random ones look for what nobody thought of. They do not
notice every fault. With one rule taken out at a time, these were not noticed in ten runs,
and only the named test holds them: that a microphone which was to be *shut* stays in doubt
when it is told again; that every opening is remembered whose microphone went, not only the
last; that a daemon which is not whole may open another microphone while it tells of both; that
after a reading the microphones are known before anything is said of their levels;
and that the 30% are counted from a quieter level that is told after the answer.

| Name | Promise | |
|---|---|---|
| `audio.level.unknown` | A level that was not told, or cannot be true, is shown as not known, never as 0. | P |
| `audio.level.range` | The panel never asks for less than 0% or more than 100%. | P |
| `audio.level.step` | A step is 5%, and 1% with Shift. Louder never makes it quieter and quieter never louder, also above 100%. | P |
| `audio.level.leap` | No request makes anything louder by more than 30% than the level that was asked last, or told, unless Enter or Tab was pressed, the pointer let go of a level that it had pulled there itself, it was clicked twice, or what was there before is brought back. A level that the keys have set and somebody else has made so much quieter waits and is marked like any other jump. | P |
| `audio.level.click` | A click on a level that would be a jump asks for nothing. It waits, and a second click on it, or Enter or Tab, sets it, also while the button is still down. After the key the rest of that gesture asks for nothing. Any other key that changes the level while the button is down makes no pull of the click: letting go sets nothing, and what the key has made waits for Enter or Tab. | P |
| `audio.level.typed` | A typed level is a number from 0 to 100, and is asked for only with Enter or Tab, also if the pointer holds the level and lets go. If that cannot be done now, it is said that the level is not set. | P |
| `audio.level.hand` | What the daemon tells does not move a level that the keys have moved; at most it makes it one that waits. One that was only taken follows. | P |
| `audio.level.hold` | A level that the pointer holds is let go when something else sets another one, and the line says so. Nothing is asked for then, until the pointer takes hold again. What the hold itself has asked for does not end it. | P |
| `audio.level.muted` | When something else mutes an output or a program whose level is in the hand, and the hand has moved it or typed one, or the pointer holds it, the hand is empty and the line says so. Nothing that it did before lets it sound again. A mute that was asked for here ends nothing. | P |
| `audio.level.back` | Escape asks for the level and the mute that were there before, or for those that somebody else has set since. A level that was above 100% comes back to 100%. | |
| `audio.level.one` | At most one level of a thing is on its way, and the last one wanted is the last one asked for. | P |
| `audio.level.other` | A level in the hand is let go when the page shows another thing, or its thing goes. | P |
| `audio.mute.apart` | Muted and 0% are told apart: muting keeps the level, and a level of 0 does not mute. | P |
| `audio.mute.moves` | Moving the level of an output or a program ends its mute; that of a microphone never opens it. | P |
| `audio.mic.known` | A microphone is called shut only if the daemon has told so and nothing says otherwise. The answer to a request is not enough: a message that came after the request has to show it. What is said of its level, too, calls it shut only then. From the request to open it until a message shows how it is, it may be open, and its waves are not grey. If the daemon first says that it was done and then that it was refused, nobody knows. | P |
| `audio.mic.shut` | Shutting is never refused while a microphone is open or may be, and is about every microphone. | P |
| `audio.mic.named` | What is said of a microphone names one that is here: if one goes while all are being shut, it is about the others. | P |
| `audio.mic.open` | Only the switch over the list opens a microphone, and only the one in use. | P |
| `audio.mic.again` | A press right after a microphone was shut does not open it. | |
| `audio.list.here` | Only what is connected has a row, and it has one. | P |
| `audio.name.own` | Every thing has a name, and what tells two of one name apart is different for each of them. What is called as a part of the panel is told from that part. No two things on the screen go by one name; that is looked at after every step of the panel's own tests. A name that changes while the marker is on it changes at once, and a level in the hand keeps its name until the hand lets go. | P |
| `audio.told.marker` | While a program or a place to go to is being chosen, the picture tells where the marker is, and of how many. | |
| `audio.told.seen` | What a line, a colour or a sign shows is also told in words. | |
| `audio.list.empty` | An empty socket has a row only if the setting says so, while it is in use, or while its microphone is open or may be. No program is sent there and nothing leads there by itself, but it can be used. An open microphone in it is not called shut. | P |
| `audio.list.order` | The device in use is the first of its kind; the others keep their places. | P |
| `audio.list.chosen` | The chosen thing is one of those in the list, and there is one whenever the list has any. | P |
| `audio.list.most` | However much the daemon tells, no more is kept than the bounds of "More than can be shown"; the device in use is always kept, then what is open, plays or listens; what is left out is counted, an open microphone among it is not called shut and can be shut, and nobody who listens to one is said to hear nothing. | |
| `audio.ask.one` | One change is under way at a time, beside the microphone's and the levels. Every request is followed until it is shown or refused; if a level needs two, the second goes after the answer to the first. | P |
| `audio.ask.offered` | A command that is offered does something, and one that is not offered sends nothing and says why. | P |
| `audio.ask.truth` | That something is done is said only when the daemon has told it. | |
| `audio.ask.end` | Everything that is under way comes to an end, also when no answer comes. | P |
| `audio.ask.doubt` | What was asked and not confirmed is shown as not confirmed until the daemon tells a change of it, or everything was read again. A reading that was asked for before does not count. A microphone that was to be opened is in doubt until it is told as open, or read: the request may still come, also after the connection was lost, and also to another microphone. | |
| `audio.lost.grace` | For one second after the daemon has gone the last data stays and nothing is asked; then the panel says that it does not answer. The hand on the waves and F5 are no exception; once the daemon is certainly gone F5 asks again. | P |
| `audio.keys.guard` | A key that comes just after the device in use has changed does nothing but say so, nor does the hand on the waves; only shutting a microphone works. | P |
| `audio.calls.first` | A microphone that would drop a headset to call quality says so before it is used. | |
| `audio.choice.here` | While a program or a place to go to is being chosen, the marked one is among those that can be chosen. If it goes, the choice is closed; if what a program waits for comes, the marker is on that. | P |
| `audio.seats.seen` | Of any number of programs at most seven are on the picture, the marked one is among them, and the counts say how many are not. | P |
| `fan.level.back` | The place of a level on the fan leads back to that level. | D P |
| `fan.hand.near` | How far the hand is said to be from a wave is how far it is. Only a strip beside the last wave, and one beside the first, count as on it; the corners beside their ends are empty. | D P |
| `fan.hand.keeps` | Taking hold of the bright wave, or up to 2% beside it, does not move it, and changes nothing else either. Only the first wave and the last one are always meant as 0% and 100%. | P |
| `fan.hand.reaches` | A pull reaches every level from 0% to 100%, wherever beside the bright wave the hand took hold. A press on any other wave sets that one. | P |
| `flow.seats.apart` | No two seats touch, and all stay on the picture. | D P |

## 5. Where this differs from the design

What the owner decided is in section 1: no devices that are not connected, empty sockets only
if a setting says so, two presses for
quieter, louder and mute, words in their normal colour on an amber ground. Beside that:

| The design | Here | Why |
|---|---|---|
| Programs have the marks of their makers. | A sign for what a program is: a browser, a player, cards. | No company marks in this repository, as in Media. |
| A seat has a tip under the pointer. | The line at the bottom says it. | The list and the seats say it in one place, and nothing covers the picture. |
| The full technical name is shown beside the name. | It is found by the search, and shown only where it tells two of one name apart. | The page has no room for it that would not be read as a second title. |
| A command that has to wait for another one is pale meanwhile. | It stays as it is; a press says what is under way. | It lasts less than a second, and a button that goes pale for that long only flickers. |
| While a level is in the hand its number is blue. | It keeps its colour until it is let go. | Blue means "asked for"; what is in the hand is what the hand says. |
| Enter "saves" a level and a goal. | It "keeps" the one and "sends" the other. | A level is heard already; nothing is saved. |
| The dashes of a line have square ends. | Round ones. | The drawings of the kit have only those. |
| With today's daemon the empty search says "Search devices". | "Search sound". | The frame asks for these words once, before any data is there. |
| Alt A opens the full mixer. | There is no such key, and no button for it. Nothing stands in its place: the row of buttons is one shorter. | The owner dropped it. |
| The Bluetooth panel opens. | "There is no Bluetooth panel yet". | It is not there. |

## 6. What the owner decided

Eight questions were asked here. The owner answered them on 31 December 2026.

1. **Shall Alt B in the narrow list need two presses, as quieter, louder and mute do?**
   "No, at once". A key that only opens another view and changes no sound acts on the first
   press. It was built so. (The question was about Alt A too, which is gone: see 6.)
2. **Shall the panel go above 100%?** "No, 100% is the most". It was built so: a higher level
   that something else has set is shown as it is, and never asked for.
3. **Shall a socket with nothing in it be listed?** "A setting to show them". Built: see "An
   empty socket" in section 1, and `audio.list.empty`. Still to be built elsewhere: the
   daemon has to tell empty sockets (section 2), and somebody has to keep the settings of
   panels.
4. **Is it right that a level is heard while it is moved?** "Big jumps up wait for Enter".
   Built: see "The level" in section 1, and `audio.level.leap`. What was decided on the way:
   - *One move* is one request. Each may be at most 30% above what was asked last, or told. So
     held arrows and a slow pull are heard all the way, and a press far away is not.
   - While a jump waits, the number and a dashed wave show where it leads, the bright wave
     what is heard, and the line says that Enter, or letting go, sets it.
   - Escape then forgets it. Nothing was heard, and nothing is asked for.
   - Escape after a level that was heard brings back the one before at once, also if that is
     much louder.
5. **Shall Alt W shut a microphone that only one program uses, if that is not the one in
   use?** "Yes, off shuts every one". It was built so. The daemon still has to do it
   (section 2): today's shuts only the one in use.
6. **Which program is the full mixer?** "No mixer, drop Alt A". Done: the key, its button, its
   words and its sign are gone. Nothing stands in their place.
7. **Shall Tab keep a level, or bring back what was there?** "Tab keeps it and moves on". Built:
   Tab and Shift Tab save what is in the hand and go to the next field or the one before; only
   Escape puts the old value back. A typed level and a jump that waits are asked for too, as
   with Enter.
   - The level is a field that does something (`Field::acts`), and it says that Tab keeps its
     value (`Field::tab_keeps`). The panel hears `Effect::Save(LEVEL, value)` after Enter, Tab
     and Shift Tab, and `Effect::Discarded(LEVEL)` after Escape.
   - `ROUTE` and `PLAYS` stay as they were: Tab past a goal must not send a program, nor open
     the page of one. The question was about the level only.
8. **Are steps of 5% right?** "5%, and 1% with Shift". Built for the arrows in the open field.
   Alt Q and Alt L take 5% with Shift too: the engine finds a command by its letter, and does
   not tell the panel that Shift was down (`Effect::Command` has no word for it). **What the
   volume keys must do,** which are not a part of this panel: louder and quieter by 5%, with
   Shift by 1%; never above 100%, and not down to 100% by *louder* if it is above that, as today's daemon does;
   *louder* and *quieter* end the mute of the output, and the mute key keeps the level. They
   send `Want::Level` with the level and the mute in one request, or with today's daemon
   `audio.adjust {delta_percent}` with 5, -5, 1 or -1, which it does already.

Six more were found in reviews. The owner answered them on 1 January 2027.

9. **Shall an open microphone in an empty socket have a row, also with the setting off?** "Yes".
   Built: one that is open, or may be, has a row. One that is only empty and shut stays hidden.
   See "An empty socket" in section 1, and `audio.list.empty`.
10. **Another key makes it much quieter while the level is in the hand. May Enter still set what
   the hand had?** "Mark it as a jump". Built: the line says "Much louder · Enter sets 80%", and
   the 30% are counted from what is heard now, not from where the hand was.
11. **Shall a quick click that is a jump set it at once?** "It waits". Built: the line says "Much
   louder · Enter or click again sets 90%". A pull works as before. See "The level" in section 1,
   and `audio.level.click`.
12. **From where is the first sound after a mute counted?** "From the level that it keeps". It was
   built so. Muted at 50%, it can sound again at 80% at once, and 100% waits.
13. **The pointer holds the bright wave, and something else sets another level. Does the hold go
   on?** "It ends, and the panel says why". Built: see "The level" in section 1, and
   `audio.level.hold`.
14. **Something else mutes it while its level is in the hand. Does that end the hold too?** "Yes".
   Built, for the pointer and for what the keys have waiting: see "The level" in section 1, and
   `audio.level.muted`.

Decided for every panel, and not built here: words are never coloured. Where there are amber
words now, there will be normal ones with a small amber sign before them. That is done once,
in the kit.
