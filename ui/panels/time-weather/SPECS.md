# The Time and weather panel

The cities the owner has saved, one row each: what time it is there and what the
weather is like. The page has two tabs. *Time* is about time only, *Weather* about
weather only. This file was written before the code. It says what the panel shows,
what it asks of the daemon, and what it promises.

The panel has three parts:

| Part | What it is |
|---|---|
| `core` (`time-weather-core`) | What the panel knows and decides, as plain Rust: dates, clocks, forecasts, the list, what is asked. It knows nothing of GPUI, of the wire or of the clock on the wall. |
| `src` (`time-weather`) | The panel described to the frame, in words, signs and pictures. |
| `src/pretend.rs` | A made-up daemon for the gallery, the tests and the shell until the real one is connected. |

Words used here: a **city** is a place in the list. It is **saved**, or it is only
**where the owner is** without being saved. A **found** place is one that the search
has found and that is not saved. The **moved time** is a moment other than now that the
page shows. The **reading** is what the weather service measured last; a **foretold**
hour or day is what it expects.

## 1. What the panel shows

### States

The gallery has a picture of each, `state-time-<name>`. Those in the second group show
the *Time* tab, those in the first the *Weather* tab.

| Name | What it is | What is special in it |
|---|---|---|
| `collapsed` | As the panel opens | Only the list. The line at the bottom tells of the sun where the owner is. |
| `main` | The weather where the owner is | The hours to come as a landscape: the ground is the temperature, over it are the clouds and what falls from them. Under it seven days. |
| `home` | A city where it rains all day | |
| `far` | A city on another day | |
| `dry` | No rain at all | |
| `warmer` | A city that is warmer by day | The ground changes its colour where it passes 16°. |
| `cold` | Snow | The ground is blue where it freezes. |
| `held` | An hour of today is held | The large number, the word and the facts are of that hour. A sand-coloured band marks it. |
| `heldhome` | An hour of tomorrow | Its weekday stands before the time. |
| `day` | A day is held | Its highest and lowest temperature. No time is moved. |
| `foundone` | A found place | It has no weather before it is saved. |
| `unread` | Just saved | Its forecast is being read. |
| `old` | Read nine hours ago | What was foretold for this hour stands for now, with the hour of the reading. The rest of the ground is dotted. |
| `noforecast` | A reading, but no hours and no days | |
| `partial` | Some hours and days are not known | Dotted where nothing is known. No number is made up. |

| Name | What it is | What is special in it |
|---|---|---|
| `time-main` | The time where the owner is | The cities stand as far apart as their clocks. One wave of the day rolls under them. |
| `time-home` | The time at home | A thick line on the ruler from the owner to the city, "+1 h". |
| `time-far` | A city far away | |
| `night` | A city where it is night | |
| `time-held` | The time is moved | Sand-coloured, with "in 9 h" beside it; the wave as it stands now is dotted. |
| `turn` | A clock is about to change | "Clocks change", and when. |
| `polar` | The sun does not rise | "No sunrise" under the city, no daylight on the wave. |
| `crowd` | Nine cities | Nobody's name touches another's. |
| `close` | The cities west of the chosen one are an hour apart | The times stand beside the names, so that each city has its name. |
| `search` | Words are looked for | Saved cities at once, others below them. |
| `letter` | One letter | Only saved cities; "one more letter looks further". |
| `looking` | The world is being searched | Three empty rows and a wave. |
| `found` | Found places in the narrow list | A plus for a tile. |
| `time-foundone` | A found place is looked at | Its time can be seen without saving it. |
| `nomatch` | Nothing has these words | |
| `nonet` | There is no network | Saved cities are still found. |
| `paused` | The automatic place is paused | |
| `setting` | A city is being set as the owner's place | A dashed ring around its tile. |
| `unsure` | Nobody knows whether that worked | Amber. Alt W finds out. |
| `estimate` | The owner is where no city is saved | It stands first in the list, with a grey dashed ring. |
| `disagree` | Two ways of finding the place disagree | |
| `remove` | The question before a city goes | |
| `refreshing` | The forecasts are read again | Everything stays usable. |
| `settings` | The panel's settings | What the page leaves out: zones, how the place was found. |
| `messages` | What the panel has said, the second tab of the settings | |
| `time-down`, `down` | The daemon does not answer | |

### The line over the list

| Part | Key | What it does |
|---|---|---|
| Search | any letter | Looks through the names, regions, countries and zones of the saved cities, and through words of the weather ("rain", "clear") and "home" and "here". From two letters on it looks for other places too. |
| Read again | F5 | Reads the forecasts of all cities. |
| Switch | Alt W | On: the owner's place is found by itself and the computer's clock follows. Off: it stays where the owner has set it. |
| Settings | Alt Enter | |

### A row

From the left: a tile, the name, a sign for the sky, the temperature, the time, and
"+1" or "−1" if it is another day there than where the owner is. The list always shows
now, whatever the page shows.

| Tile | Meaning |
|---|---|
| target, teal | the owner is here |
| house, sand | home |
| map, steel | another saved city |
| plus, no fill | found and not saved; a press on it saves it |
| a dashed ring, light | it is being set as the owner's place |
| a dashed ring, grey | the owner is here, and it is not saved |
| a dashed ring, amber | nobody knows whether the owner is here |

The region and the country stand behind the name if two cities have one name, or if it
is not saved. A temperature of 16° or more is sand-coloured, one of 0° or less is blue.
What is not known is "–".

The order is: where the owner is, home, the others by name. Under them, while two or
more letters are looked for, a heading says how far the search has come: *Looking
further*, *Not saved* with a number, *Nothing found further*, *Nothing found*, *No
network*.

### The page

**Head.** The tile, the name, and what it is to the owner ("You are here", "Home", or
its region and country). The large button:

| It is | Button |
|---|---|
| a saved city | Alt T, *Move the time* |
| not saved | Alt A, *Save …* |
| nothing found | Escape, *Clear the search* |
| the daemon does not answer | Alt R, *Ask the service again* |

Beside it:

| Key | What it does | It sleeps when |
|---|---|---|
| Alt N | Back to now | It is now. |
| Alt C | Sets the city as the owner's place; the computer's clock follows | It is not saved; the automatic place is paused; something is under way. |
| Alt E | Finds the owner's place once more | It is set by hand; the automatic place is paused. |
| Alt D | Removes the city, after a question | It is home, or where the owner is or may be; it is not saved. |

A sleeping button says why when it is pressed. So do Alt L, Alt R and Alt U, which the
old panel had, and Alt A where there is nothing to save.

**The Time tab.** The time in large figures and the date. Below, the cities stand from
left to right by their clocks: one hour is one step everywhere. A pole goes from each
name down to its mark on a wave, which is highest at noon and lowest at midnight. The
time of a city stands under its name. Where the names could not all stand like that,
because the cities are close together, every time stands beside its name. The light part
of the wave is the day of the chosen city, from its sunrise to its sunset. Two numbers
in the wave are those times. At the foot a ruler has a step for every hour; the thick
part goes from the owner to the chosen city, with the number of hours.

**The Weather tab**, F7. The temperature at the same place as the time on the other
tab, a word for the sky, its sign, and at most three facts: how it feels (if that
differs by 2° or more), the wind (from 12 km/h on), and rain (if it falls, or is as
likely as 40 %). Below, the 24 hours to come as a landscape, and the seven days: the
bars stand on one measure, and only the warmest and the coldest day carry a number.

No picture of the globe and no table of numbers: both tabs together show at most about
thirty words and numbers. That was the owner's wish for this panel.

### Moving the time

Alt T opens the picture from anywhere, and so does taking hold of it. Enter, Tab and
Shift Tab keep the moved time, and then all of the page shows that moment, on both tabs and
for every city. Digits that are no time are not kept: the picture stays open and the line says
why. Escape and Alt N give now back. It can be moved from the next minute on to 24
hours ahead, but never past a change of the city's clock.

| Key | On the Time tab | On the Weather tab |
|---|---|---|
| ← → | to the next quarter of an hour; with Shift to the next whole hour | an hour; with Shift three |
| ↑ ↓ | an hour on, an hour back | ↓ goes to the days, ↑ back to the hours |
| Home, End | now, the last moment | the same; on a day the first, the last |
| 0 to 9, `:` | a time: `1500` or `15:00`. The next time that it is so late there. | the same |
| Backspace | takes the last digit back | the same |
| the hand | takes the day with it. Let go, it is now again. A press on a city chooses it. | shows the hour or the day it is on. Let go, it is as before; a press without moving holds the hour or the day. |
| the pointer | | shows the hour or the day it is over, for as long as it is over it |

A held day moves no time, and the other tab does not know it. Another tab or another
city keeps the moved time if it can be shown there.

### Saving, removing, and the owner's place

Only one of these is under way at a time. The line at the bottom says which, and what
came of it. Nothing on the page changes before the daemon says so.

| What | While it is under way | Afterwards |
|---|---|---|
| Alt A | Saving … | … saved |
| Alt D, Enter | Removing … | … removed |
| Alt C | Setting … as your place | You are in … · set by hand |
| Alt W, off | Keeping … by hand | … stays until you change it |
| Alt W, on | Finding your place | You are in … · found by itself |
| Alt E | Finding your place | Still …, or You are in … |

### The settings

| | |
|---|---|
| Automatic | The switch over the list, Alt W |
| You are in | To read: the city, and how the place was found |
| Sources | To read: whether the two ways of finding it agree |
| the cities | To read: each with its zone and how far it is from UTC |

What is only to be read has a lock, and a tip says why it cannot be set there.

The second tab, F1, has the messages of the panel since it started.

### The line at the bottom

The first of these that is true:

1. The daemon does not answer.
2. Something is under way.
3. Nobody knows where the owner is, or the automatic place is paused; Alt W.
4. There is no network, while words are looked for.
5. The forecast is old.
6. A day is held; a time is moved.
7. Nothing was found, or it is still being looked for.
8. The place is not saved.
9. By what a city was found, if its name does not show it, and how many there are.
10. On the *Time* tab, how far its clock is from the owner's and when the sun rises or
    sets next; on the *Weather* tab, what the hours to come mean for someone who wants
    to go out ("Dry until Thu 04:00").

## 2. What the panel needs, and what the daemon has

The daemon is `bar-daemon`; the owner's place comes to it from `bar-location-daemon`.
The names are those of `daemons/bar/crates/bar-daemon-core/src`:
`activity/model.rs`, `activity/locations.rs`, `activity/catalog.rs`,
`activity/weather.rs`, `model.rs`.

**The old panel fetched nothing by itself.** There is no address and no request to the
internet in the QML; the forecast and the search for places are both asked by the
daemon, from Open-Meteo. What the old panel did by itself was: the order of the list,
the search in it, the wait before the world is searched, the numbers of requests to the
location service and asking after one whose answer was lost, and all geometry of its
pictures. All of this but the last is in `time-weather-core` now.

Two messages carry everything: `activity.changed` with an `ActivityState`, and
`timezone.changed` with a `TimezoneState`. The first ones come in the snapshot, under
`activity` and `timezone`. Whoever connects them builds one [`News::Told`](core/src/seam.rs)
from both.

### What it tells

| The panel needs | In the core | The daemon's field | How to map it, and what is missing |
|---|---|---|---|
| The cities | `News::Told`, `cities` | `ActivityState.locations: Vec<Location>` | All of them. The row `current-location` is where the owner is without having saved it. |
| Which city | `Told::key` | `Location.id` | As it is. |
| Whether it is one that was found | `Told::place` | `Location.place` | A text made of name, zone and coordinates, by one function for this and for `locations.search`. The panel only compares two of them; it never sees a coordinate. |
| Name, region, country | `Told::name`, … | `Location.label`, `place.region`, `place.country` | **Missing for the owner's place** if it is not saved: `CURRENT_LABEL`, "Current location", is all that is told of it. The design shows its name. |
| Zone | `Told::zone`, `Told::short` | `timezone`, `abbreviation` | |
| How far the clock is from UTC | `Clock::offset` | `utc_offset_seconds` | In minutes. `None` if `clock_unavailable`. |
| **When the clock changes next** | `Clock::until` | **missing** | The daemon tells the offset that holds now and no more. `chrono-tz`, which it has, knows the next change. Until it is told, a time that is moved past a change is an hour wrong. See section 3. |
| Home | `Told::home` | `home` | |
| Saved | `Told::saved` | `id != "current-location"` | |
| Sunrise and sunset | `Told::sun` | `weather.daily[].sunrise_unix_ms`, `sunset_unix_ms` | Of seven days. **Missing:** whether the sun stays up or stays away where it does neither; the two are not told apart, and 0 may also mean that nothing is known. `activity/astronomy.rs` can work it out (`sun_times`), also for a found place and for days after the seventh. |
| The reading | `Forecast::now`, `Forecast::read` | `weather.temperature_c`, `condition_code`, `is_day`, `apparent_temperature_c`, `precipitation_probability`, `precipitation_mm`, `wind_speed_kmh`; `updated_unix_ms` | Tenths of a degree, hundredths of a millimetre, whole km/h. The daemon's `precipitation_probability` is that of the whole day; the chance now is that of the first hour. |
| 24 hours | `Forecast::hours` | `weather.hourly[]` | **Missing:** whether a value is known. `value()` in `weather.rs` puts 0 where the service sent none, so 0° and 0 mm may be made up. Each needs to be an `Option`. |
| Seven days | `Forecast::days` | `weather.daily[]` | The same. |
| No forecast yet, or it failed | `Sky::Waiting`, `Sky::Failed` | `weather.updated_unix_ms == 0`; `weather.error` | |
| That a forecast is old | worked out from `read` | `weather.available` | The daemon calls a reading older than six hours not available, but still sends it. The panel shows it, with its hour. |
| Where the owner is | `Whereabouts::here` | `Location.current` | |
| Set by hand; paused | `Whereabouts::by_hand`, `paused` | `TimezoneState.location_control.manual`, `.paused` | |
| A place that was set, and nobody knows whether it holds | `Whereabouts::doubt` | `location_control.uncertain`, `.effective_place` | The city whose place is `effective_place`. |
| That GeoClue and the IP address disagree | `Whereabouts::disagree` | `location_status`, only as a sentence | **Missing:** a code. The sentence is "GeoClue and IP timezones disagree". |
| The daemon does not answer | `News::Down` | no connection | |
| Whether something asked was done | `News::Answer` | the reply | A reply is `Done`. **Missing:** codes. Every error is "location-error" with a sentence, so a time-out, which may have worked, cannot be told from a refusal. |

### What it asks

Each request has a number; the answer comes back with it. The revision that most of the
methods want is that of the last message; whoever connects them keeps it.

| The panel asks | In the core | The daemon's method | What is missing |
|---|---|---|---|
| Read the forecasts | `Want::Read` | `activity.refresh` | The daemon keeps a forecast that is younger than 15 minutes, and answers as if it had read it. |
| Look for places | `Want::Search` | `locations.search {query}` → `places` | At most 12, from 2 letters on, one search at a time, half a second apart. **Missing: the offset of what was found.** Only the name of its zone is told, so the panel cannot show the time there. The daemon can work it out as it does for a saved city. **Missing:** a code for "no network". |
| Save a place | `Want::Save` | `locations.add {place, revision}` | **Missing: the id of the new city** in the answer; the answer is the whole list. The panel recognises it by its place. |
| Remove a city | `Want::Remove` | `locations.remove {id, revision}` | |
| Set the owner's place | `Want::Here` | `location.setManual {place, revision, request_id}` | A city without coordinates cannot be set. |
| Keep it by hand | `Want::Hold` | `location.setManual` with the present place | Not possible for a place whose name is not known, see above. |
| Find it by itself again | `Want::Find` | `location.returnToAutomatic`, or `location.resume` if it is paused or uncertain | |
| Find it once more | `Want::Look` | `location.detect` | The answer comes at once, before the place was found. What came of it is only told by a later `timezone.changed`. |

After an answer was lost the old panel asked `location.status` for the request's number
up to four times. That belongs to the connection, which then answers `Unknown`.

## 3. How what moves with the clock is computed

Nothing in the core reads a clock. Each call has a [`Now`](core/src/seam.rs): `ms`, a
count that only goes up and by which waits are measured, and `utc`, the milliseconds
since 1970 by the clock on the wall. The two are apart because the clock on the wall can
be set, and can go back.

- A **moment** is a whole minute since 1970, UTC. What a clock shows is the moment plus
  the offset of the city, and the date is that of the day this falls in. Days, months and
  weekdays are worked out in whole numbers (`date.rs`), for any year.
- **The rules of time zones are not in the core.** They are data that changes several
  times a year. Behind the seam a city has the offset that holds now, `Clock::offset`,
  and the first moment at which it does not hold any more, `Clock::until`. From then on
  the panel shows no time for that city: it says "Clocks change" and leaves it out. With
  the daemon as it is, `until` is never told and the panel trusts the offset for the 24
  hours it can show.
- The panel wakes **when the minute changes** (`Model::due`), and not in between.
- The **moved time** is a moment, not a time of day. It is the same moment for every
  city. When now reaches it, the panel shows now.
- A **reading** older than six hours is not shown as now. What was foretold for this hour
  stands in its place. The age is `now − read`.
- The **hour now** is the one that has begun, in the city's own clock; there are zones
  that are 45 minutes off. Within it the reading counts, not what was foretold.
- The temperature **between two hours** is taken from the drawn line, so that the number
  and the mark agree. The line passes through every hour, and never goes higher or lower
  than the hours it is between.
- **Rain and wind** are those of the hour that the moment lies in, and are not smoothed.

## 4. What the panel promises

Each is named by its test in `core/tests/promises.rs`; those marked P are also
tried on random input in `core/tests/chance.rs`. Those marked D are about the drawing and
are tested in `src/wave.rs`, `src/land.rs` and `ui/kit/src/chart`, without a window.

| Name | Promise | |
|---|---|---|
| `time.clock.minute` | A shown time is the minute of the clock that was given, plus the city's offset. | P |
| `time.clock.wake` | The panel wakes when the shown minute changes or something is due, and never again for the same thing. | P |
| `time.clock.sure` | No time is shown for a city after its clock has changed. | P |
| `time.date.right` | The date and the weekday are right, on every day of four hundred years. | P |
| `time.move.range` | The moved time lies after now, at most 24 hours ahead, and before the chosen city's clock changes. | P |
| `time.move.enter` | Only Enter, Tab and Shift Tab keep a moved time. Escape and letting go bring back what was there before. | P |
| `time.move.same` | The moved time is one moment, whatever city or tab is shown. | P |
| `time.move.passes` | When now reaches the moved time, the panel shows now. | P |
| `time.move.typed` | Digits lead to the next time that it is so late in the city, or the panel says why not. | P |
| `time.day.still` | Holding a day moves no time, and another tab lets it go. | P |
| `time.list.now` | The list shows now, also while the time is moved. | |
| `time.list.once` | Every city has one row. | P |
| `time.list.order` | Where the owner is comes first, then home, then the others by name. | P |
| `time.list.chosen` | The chosen place is one of those in the list, and there is one whenever the list has any. | P |
| `time.find.gap` | Two searches of the world are never under way at once, and begin at least half a second apart. | P |
| `time.find.late` | What was found for other words than those that stand there now is not shown as found for them. | P |
| `time.find.looks` | Looking at a found place does not save it. | P |
| `time.find.kept` | A place that was saved from the search stays the chosen one, also when the search is cleared. | |
| `time.ask.one` | One change is under way at a time. | P |
| `time.ask.offered` | A command that is offered does something, and one that is not offered sends nothing. | P |
| `time.ask.truth` | "Saved", "removed" and "You are in" are said only when the daemon has told it. | |
| `time.ask.end` | Everything that is under way comes to an end, also when no answer comes. | P |
| `time.keep.home` | Home, and the place where the owner is or may be, are never removed. | P |
| `time.sky.known` | What was not told is shown as not known, never as a number. | P |
| `time.sky.old` | A reading older than six hours is not shown as now. | P |
| `time.sky.says` | The sentence about the weather is true of the hours: "Dry" only if no hour is wet, "Most rain" at the hour with the most. | P |
| `time.place.kept` | No coordinates reach the panel. | Nothing in the seam can hold one. |
| `chart.line.true` | The line of a chart passes through its points and stays between them. | D P |
| `chart.scale.back` | A place on a scale leads back to its value. | D P |
| `chart.names.apart` | No two numbers on a chart touch. | D P |
| `chart.fits` | On a low screen the picture is shown whole, smaller, and is never larger than it was drawn. | D P |
| `time.names.apart` | No name of a city touches another, or a pole. | D P |
| `time.names.few` | Of up to five cities with short names, whole hours apart, each has its name on the wave; only a chosen city that is alone at its hour has it at the head of the page instead. Of four and more at one hour two are named, and how many more there are. | D P |

## 5. Questions for the owner

1. **What should the panel show after a clock has changed?** It shows nothing, because
   the daemon does not tell the new offset. If the daemon told the next change together
   with the offset after it, the panel could simply go on counting.
2. **What is the name of the place where you are, if you have not saved it?** The daemon
   only says "Current location". Finding a name for it means asking a service on the
   internet with your position. Is that wanted, or is "Current location" enough?
3. **How long may a forecast be shown?** The daemon gives up a reading after six hours.
   The design shows one of nine hours ago, with its hour. The panel follows the design.
   Is there an age from which it should show nothing?
4. **Does F5 have to read again?** The daemon answers from its store if a forecast is
   younger than 15 minutes. The panel then says "Forecasts read" although nothing was
   read.
5. **Are 24 hours enough?** The daemon keeps 24 hours of a forecast that has 168. After
   six hours without a network only 18 are left.
6. **Is a found place worth its weather?** It has none before it is saved. The daemon
   could read a forecast for a place that is only looked at.
7. **What on a low screen?** With 720 pixels in height the design's picture does not fit.
   The panel shows it whole and a quarter smaller. The other way is a picture of another
   shape, which would have to be drawn.
8. **Who drew the design's weather signs?** They are used here as the design has them, and
   it does not say. Please confirm it before the repository is published, together with
   the others in `design/README.md`.

### Answers of the owner (31 December 2026)

The numbers are those of the questions above. "As built" means nothing changes. The
full list of decisions is in `docs/decisions.md`.

1. The daemon sends the next change of a clock together with the offset after it, and
   the panel goes on counting across the change.
2. The name is looked up. The daemon asks, behind a switch that is on by default.
3. An old forecast is shown, marked with its hour, for as long as it still covers the
   present hour. There is no other age limit.
4. F5 says the truth: when the stored forecast is still fresh, the panel says from
   when it is, and not that forecasts were read. The daemon is not asked more often.
5. 24 hours are enough. As built.
6. Yes. A place that is only looked at gets its weather; the daemon drops it again if
   the place is not saved.
7. On a low screen the picture is shown whole and smaller. As built.
8. The weather signs were drawn for this design, like its other icons, and are
   published under this repository's licence (`design/README.md`).
