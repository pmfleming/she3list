# The Battery panel

The battery, the three power modes, and locking and sleeping, one row each. The page of
the battery shows its past and what comes, the levels at which something happens, what
used its energy, and how worn it is. This file was written before the code and brought up
to it afterwards. It says what the panel shows, what it asks of the daemons, and what it
promises. No real daemon is connected yet.

The panel has three parts:

| Part | What it is |
|---|---|
| `core` (`battery-core`) | What the panel knows and decides, as plain Rust: charge, rate, forecast, history, levels, idle times, what is asked. It knows nothing of GPUI, of the wire or of the clock on the wall. |
| `src` (`battery`) | The panel described to the frame, in words, signs and pictures. |
| `src/pretend.rs` | A made-up daemon for the gallery, the tests and the shell until the real ones are connected. |

Words used here. The **flow** is the power that goes into the battery or out of it. A
**limit** is one of two charges between which a battery is kept while it is plugged in:
charging **stops** at the upper one and **resumes** below the lower one. **Protected**
means that the limits are on. A **level** is a low charge at which something happens:
**low**, **critical**, and the one at which the computer **hibernates by itself**. A
**mode** is a power mode. A mode is **picked** by the owner, or the levels **switch** it.
A **pack** is one of several batteries.

## 1. What the panel shows

### States

The gallery has a picture of each, `state-battery-<name>`, and of six pages on a screen
that is only 720 high, `low-battery-<name>`.

| Name | What it is | What is special in it |
|---|---|---|
| `shut` | As the panel opens | Only the list. |
| `main` | On battery | The history of six hours and the way to empty, with the levels on it. |
| `hours` | On battery, hours left | What comes keeps the scale of the past; there is no break after "Now". |
| `charging` | Paused at the limit | "Paused at 80%", no way ahead. |
| `filling` | Charging | The way ahead ends at the limit. |
| `slow` | Charging slowly, no limit | It ends at 100%. |
| `weak` | Plugged in, and the charge still falls | Amber. The levels are not on the way ahead: they count only on battery. |
| `estimating` | Just unplugged | No time and no way ahead. |
| `low` | Below the low level | Amber; the mode was switched. |
| `care` | The tab *Levels* | The battery with its limits and levels. The limits are off, so dashed. |
| `careedit` | A limit is being moved | The battery follows the number in the hand. |
| `pending` | Limits were asked for | What still holds is marked in amber until the battery has taken the new ones. |
| `refused` | They were refused | Alt R tries again, Alt Z leaves it. |
| `differs` | The battery took others | It says which. |
| `calibrating` | Being calibrated | The limits rest. |
| `confirmcal` | The question before calibrating | |
| `confirmhib` | The question before hibernating by itself | It says so if that would begin at once. |
| `energy` | The tab *Energy by app* | The four largest, the others as one. |
| `health` | The tab *Health* | What the battery held when new, with the lost part hatched. |
| `twohealth` | The same with two packs | |
| `modelow` | A mode that a level has switched on | |
| `mode` | The page of a power mode | Which mode is on at which charge. |
| `limited` | The mode is limited | "too hot" |
| `paused` | The levels wait | The owner picked a mode while the charge was low. |
| `power` | Suspend | When it suspends by itself, and what the lid does. |
| `ac` | Other times when plugged in | A second line. The marker is on it. |
| `lidonly` | Never by itself, but the lid suspends and then hibernates | The time after the lid stands where a handle would be. |
| `critical` | Hibernating in 42 s | The bar counts. Alt C cancels it from every row. |
| `blocked` | An application blocks sleep | Who, and why. |
| `nosleep` | Automatic sleep is not available | Suspending by hand still works. |
| `unsure` | No answer came after suspending | Not known if it worked. Alt R, Alt Z. |
| `two` | Two packs, the tab *Levels* | Limits belong to one battery; which one is chosen over them. |
| `twohistory` | Two packs, the history | There is one history for both. |
| `once` | To 100% once | The limits wait. |
| `full` | Full | |
| `waiting` | Plugged in, between the limits, not charging | |
| `unsupported` | This battery has no limits | |
| `stale` | The reading is nine minutes old | Nothing is foretold from it, and it says that hibernating waits. |
| `nohistory` | Nothing recorded | |
| `noenergy`, `adding` | No energy by app; not added up yet | |
| `held` | An application holds a mode | |
| `nomode` | The power service does not answer | Which mode is on and which one was picked is "Not known". The levels are still there, drawn as waiting. |
| `switchfailed` | A level could not switch the mode | |
| `nohib` | The computer cannot hibernate | |
| `rights` | Hibernating asks for a password | |
| `timersfailed` | The idle times were not saved | What was wanted stands red at the handles. |
| `nobattery` | A computer without a battery | Three rows. *Levels*, *Energy* and *Health* sleep. |
| `prefs` | The panel's settings | |
| `messages` | What the panel has said, the second tab of the settings | Not drawn in the design. |
| `refreshing` | Being read again | Everything stays usable. |
| `nomatch` | Nothing has these words | |
| `down` | The daemon does not answer | Not drawn in the design. It comes a second after the daemon went away; until then the last data stay, and every command says that the service is away. |

These are not states of the design, but have a picture as well (`scenes::MORE`):

| Name | What it is |
|---|---|
| `pastunknown` | The history did not come: it is not known, which is not "nothing recorded". |
| `pastweek` | Seven days of use as the daemon will keep them: a point each minute of the last day and one each quarter of an hour before, a little over 2,000 in all. |
| `pastminutes` | The last six hours of the same, with their 360 points. |
| `pastthinned` | A point each 20 seconds of a whole week, 30,000 in all, thinned. It must look like `pastweek`. |
| `waybends` | The daemon tells how the charge will go on: slower near 100%. |
| `waysaves` | The same on battery: below the low level the mode saves, and the way is less steep. |
| `stopwrong` | A stop below the resume, typed and not saved: its number is red, and the line says the rule. |
| `hibernatebare` | The row *Hibernate* of a computer without a battery. |
| `manyapps` | Fifteen applications: four have a row, twelve a name, and the last line that can be read is the rest. |
| `blockedlong` | A reason of 300 characters for not sleeping, cut in its two lines and at 200 in its tip. |
| `strongestunknown` | The daemon has not told the strongest flow: the axis ends at ±60 W. |
| `overdue` | It should have been empty by now, and no reading has said so yet: no way ahead is drawn. |
| `levelunknown` | At which charge it hibernates is not known: "–", and it cannot be set. |
| `nopacks`, `nopacklevels` | Nobody has told a pack, on *Health* and on *Levels*. |
| `threepacks` | Two of three packs, and the line at the bottom says that there is one more. |
| `timesunknown` | The idle times are not known. |
| `pluggedfailed` | The idle times for plugged in were not saved, which stands red on their line. |

### The line over the list

| Part | Key | What it does |
|---|---|---|
| Search | any letter | Looks through the names of the rows and through words about them ("charger", "limits", "lid", "blocked"). The bar says what it has found if the row does not show it. |
| Read again | F5 | |
| Switch with a cup | Alt W, Alt K | *Keep awake*: the computer does not suspend and not hibernate. |
| Settings | Alt Enter | |

### The rows

| Row | Tile | Right end |
|---|---|---|
| Battery | A cell, as full as the battery, red up to critical, sand-coloured up to low; a bolt while it charges | A plug and a shield, if it is plugged in and protected; the time left; the charge |
| Saver, Balanced, Performance | Leaf, scales, gauge | "In use", "Limited", "Held", "Asked", "at 20%" if a level switches to it, "Not available". The mode in force has a green light. |
| Lock, Suspend, Hibernate | Padlock, moon, snowflake | Its key; before it "Blocked", "Asked", "Not known", "Not possible", or "in 42 s" |

The time left gives way to "Setting", "Calibrating", "Paused", "To 100%", "70–80% now"
(what the battery keeps to until it has taken what was asked) and "9 min ago", in this
order. With two packs the chosen one stands behind the name.

### The head of the page

The tile, the name, and what it does. The words for the battery, the first that is true:

| It says | If |
|---|---|
| No battery | there is none |
| Calibrating | |
| Plugged in, draining | it is plugged in and the flow goes out |
| Charging to 100% | that was asked for once, and charging is not paused |
| On battery | it is not plugged in |
| Paused by you | |
| Charging | the flow goes in |
| Full | it is plugged in and at 100% |
| Paused at 80% | it is protected and at the upper limit or over it |
| Plugged in, not charging | it is protected and between the limits |
| Waiting to charge | |

Behind it "≈ 42 min", "estimating" or "9 min ago".

| Key | Where | What it does | It sleeps when |
|---|---|---|---|
| Alt B | everywhere; the large button on the row Battery | Protects the battery, or takes the limits off | the battery has no limits; something is being set; it is being calibrated |
| Alt M | on a mode; its large button | Uses this mode | it is in use; an application holds one; the service does not answer |
| Alt L, Alt U, Alt H | everywhere; the large button on their rows | Locks, suspends, hibernates | something blocks it; the computer cannot; one of them is under way |
| Alt O | everywhere | Charges to 100% once | it is not plugged in; no limit is on; it does so already |
| Alt P | everywhere | Pauses charging, or lets it charge again | it is being calibrated |
| Alt C | everywhere | Calibrates, after a question; stops that; cancels hibernating while it counts | it is not plugged in |
| Alt A | everywhere | Lets the levels switch the mode again | they do |
| Alt V | everywhere | Opens the number the marker is on for typing, or the first one of the page | there is none |
| Alt X | everywhere | Stops what counts or calibrates | |
| Alt R, Alt Z | while something has failed or has no answer | Tries again, leaves it | |

All that sleeps says why: a button, a tab, a field, an option and the search. It says so when
it is pressed, when the pointer rests on it, and to a screen reader, in at most 8 words. A
name that is filled in counts as one, however long it is. So a button that sleeps because an
application wants the computer awake names the application, "Lantern blocks it", and not what
the application says of it: that stands on the page *Sleep*, and in the line while the row
only rests. While the battery is being set all commands that set it sleep.

### The tabs

| Tab | Key | Where |
|---|---|---|
| History, Power mode or Sleep | | the first tab of a row, called by what it is |
| Levels | F7 | on every row, unless there is no battery |
| Energy by app | F8 | on the row Battery |
| Health | F9 | on the row Battery |

**History.** One picture of one time axis: the charge is a line, from 0 to 100% of the
height; the flow is a row of bars from the middle, upwards for in and downwards for out, up
to the strongest flow that this computer has ever had, rounded up to full tens of watts. The
charger and the battery decide it, so a bar means the same in every range and on every day,
and the axis says how much it is. The axis has only the time in which the computer was on.
What changed while it was off is an upright line. Over it stand the time, the charge and the
flow at one point, and a choice of 6 hours, 24 hours or 7 days.

After "Now" a dotted line goes to the end: empty, or where charging stops. It bends as the
daemon foretells it, and is straight if it tells only the end. On it are the levels it will
pass. The way ahead has the scale of the past if its end then fits and is clear of "Now"; if
not, it has all the room, and the axis is broken there. A level that will not happen, for
something blocks it or it was cancelled, is hollow and grey.

Enter takes hold of it: ← → walk from point to point (Shift: four), → after now goes on
to what comes, Home is the first point, End is now. The line above then tells of that
point: "Off 1 h 30 min" or "+12% while off" where the computer was off. The pointer does
the same without taking hold.

**Levels.** The battery, standing, 100% on top. Lines across it are the limits and the
levels, each with a handle, and from each handle a thread goes to its line beside the
battery:

| Line | What can be set | Limits |
|---|---|---|
| Limits of | which pack; only with several | |
| Stop, Resume | one field with two numbers: ← → goes to the other one | 0 ≤ resume < stop ≤ 100 |
| Tell me at 80% | a switch | |
| Low | number, switch, and what happens: tell only, or a mode | critical ≤ low ≤ 100 |
| Critical | the same | 0 ≤ critical ≤ low |
| Hibernate | number and switch; switching on asks first | 1 to 20 |
| Warns before | seconds | 30 to 300, in tens |

A number is moved with ↑ ↓ (Shift: five), typed, or dragged on the battery. A press on
the number itself opens it for typing. The hand that goes far to the side puts the old
value back, and so does Escape. Enter and letting go save it. Tab and Shift Tab save it too, and
go on to the next field or the one before; this holds for the choices beside the numbers as
well. A number that cannot be stays in the hand after Enter or Tab, and the line says why. So
does one for which an earlier one is still being saved, and one that is entered while the
service is away for a moment. The battery is
drawn with the number in the hand, but with the one that is saved as long as the former cannot
be, for there is no place for it (the picture `stopwrong`); what is in force and what is
foretold wait until it is saved.

**Energy by app.** The sum with an estimate of how sure it is, since the last charge or
of seven days; four applications and "Other". ↑ ↓ read one by one, also those inside
"Other".

**Health.** What the battery holds of what it held when new, its cycles, maker and
model, the kernel's name and the serial number. Two packs have two smaller pictures. More
than 100% is drawn as full and keeps its number. If no pack is told, the page says "Not
available".

**Power mode**, on the three modes. A lying battery from full to empty, coloured by the
mode that is on at each charge; the last 30% have more than half of the width. Over it
the levels, and a mark for now. Three facts stand above it only if they are not what one
would expect: in force, picked, by charge. Under it are four switches: adaptive tuning,
trickle charge, screen saving, graphics saving.

**Sleep**, on Lock, Suspend and Hibernate. A line of idle time: awake, suspended,
hibernated, with two handles. ↑ ↓ goes to the other one, ← → from step to step (5, 10,
15, 20, 25, 30, 45 min, 1, 1½, 2, 3, 4, 6, 8, 12 h, never), Home is 5 minutes, End is
never, digits are minutes, at most seven days. "Same when plugged in", or a second line.
What the lid does. Who blocks sleep.

**On a low screen** the pictures get smaller, down to a page of 459 pixels, which is what a
screen 720 high leaves; only below that a page scrolls. Rows, switches and numbers keep
their size and move closer together (`board.rs`, `Looks::room`).

**Long names**, of an application or of a maker, are cut after two lines, and a tip shows
them whole.

**What is taken away.** News can take away what the owner is at: the field that is open or
has the marker, the question, the chosen row. The marker then goes elsewhere, often to the
list, where Enter presses the large button. A guard holds from then on: as long as it does,
**no key asks the daemon for anything**, whatever key it is, Enter with Ctrl or Shift, Space,
or a Tab or an arrow and then Enter. It does nothing but say why, "Automatic sleep is not
available · nothing saved". Only a key that names its own target acts: an F key, any key with
Alt, and a letter with Ctrl. For an open field and a question the line says it as soon as they
are gone.

What has the marker is known by its name **and by what acting on it would ask of the daemon**
(`Battery::would_ask`). A question that news rewrites, a button that is for another pack by now
and a switch that has turned under the marker are still there, but the key would do something
else than it was meant to. So they count as gone, and the line says "It has changed · nothing
done". It makes no difference whether the thing can be done at the moment: a film that blocks
sleeping comes and goes, and the key means the same after it. A question counts as another one,
too, when hibernating would count down at once and did not before.

The guard ends

- when what was gone is there again within two seconds;
- when the hand presses or pulls something, when a key that names its target puts the marker
  elsewhere, or when the panel is opened;
- two seconds after the last key that it kept, once Enter, Space or Escape was among them;
- before one of these was pressed, with a key that moves the marker, but not within two
  seconds of the loss or of the last key that it kept.

A key that was kept does not end it, and neither does one that has moved nothing. So the first
Enter is kept however late it comes, and one that is held or pressed again and again is kept
until there were two seconds without it. Letters may still be typed into the search, whatever it
finds then, and Escape closes the panel; neither ends the guard. Something that was there for
two seconds has been seen, and is what the next key is meant for: after "Try again" that is so
when the daemon is back. The frame watches all this (`ui/frame/src/meant.rs`) for every panel
that asks for it (`Looks::lost`, `Looks::asks`).

**A press that was meant for something else.** The hand has a guard of its own. The row
*Balanced* with its page open; the battery is taken out, the modes go with it, and *Lock* is
chosen. The large button has not moved, and a click that was on its way to "Use Balanced" would
lock the computer. So for two seconds after news has changed **what a press on a button asks
of the daemon**, the first press on that button does nothing, and the line says "Lock is chosen
now · nothing done" or "It has changed · nothing done". A second press acts, and so does one
after the two seconds. The large button is one button, whatever its command is, also where
a question was that is gone.

A press is never kept

- when only the words have changed: "Protect BAT0" and "Protect the battery" ask for the same;
- after something that the owner did, such as choosing another row;
- when the button did nothing before, as it slept or was not seen, or did it for less than two
  seconds and was not pressed;
- when it does no harm: reading again, emptying the search, a question that is only opened, and
  cancelling a countdown, which works at once whatever the button did before.

What the daemon tells after a press counts as news. So whoever turns *Keep awake* on, and off
again within two seconds, has to press once more. Rows, tabs, fields and switches on a page have
no such guard. The frame has it for every panel (`ui/frame/src/buttons.rs`).

### The settings

*General*: what History and Energy open with (kept until the shell ends), and what cannot be used here, each struck
through. *Messages*, F1: what the panel has said.

### The line at the bottom

The first of these: the countdown; lock or sleep under way; the battery being set; a mode
being switched; something being saved; no answer; a failure; calibrating; an old reading;
or else a sentence about the row and the tab.

### What a screen reader is told

Everything that stands on a page. A field is told with its name, its value and why it sleeps.
What is only drawn is told as a picture with all its words, where it is drawn:

| Name | What it says |
|---|---|
| Charge over time | how full it is and what it does, or the point that is looked at |
| Charge | how full the battery with its levels is |
| Energy used in all | the sum, and how sure it is |
| Energy of each app | each bar with its name, its energy and its share, or the one that is looked at |
| Battery health, or Health of BAT1 | what it still holds, the amounts, the cycles, who made it and its number |
| Power mode at each charge | the modes from full to empty, and what does not agree |
| What keeps it awake | the application and what it says of it |
| Not available here | what is missing on this computer |

A row of the list is told with what its signs say, "Plugged in", "Protected" and "In use", and
with the words and the charge at its right end. The key there is only drawn, as that of a
button is.

A field is there only if it is drawn. So *Energy by app* has none until there is a sum, and the
settings have none on a computer without a battery.

No two things on a page have one name. So the number of a level is the *Low level*, its switch
is *Low battery*, and what happens then is *At the low level*. These names are only told, not drawn.

## 2. What it needs, and what the daemons have

Two daemons have what the panel shows. `bar-daemon` has the battery, the modes and sleep;
its messages are in `daemons/bar/crates/bar-daemon-core/src/model.rs`. `app-daemon` has
the energy of the applications (`api/app`).

**What the old shell read by itself: nothing.** No file of `shelllist/battery` opens
`/sys`, UPower or a program; all of it comes from the two daemons over their sockets. It
did work some things out by itself, which is why no message has them: since when to add
up the energy (`BatteryFlow.js`, `energyRequest`: `history.last_charge_timestamp_ms`, or
seven days), the range of every number, and "locking" and "suspending" while it waited.
Neither the old shell nor the daemons ever told the way to a level, the bars of the flow
over a day, or what a computer is at while it is plugged in and draining: the core works
these out.

### What they tell

| The panel needs | In the core | The daemon's field | How to map it, and what is missing |
|---|---|---|---|
| Whether there is a battery | `Told::battery` | `BatteryState.available` | `false` says both "there is none" and "it could not be read". **Missing:** which of the two. |
| Charge | `Battery::percent` | `percentage` | Whole per cent. |
| Plugged in | `Battery::plugged` | `plugged` | |
| Flow | `Battery::flow` | `power_watts`, `power_available`, `charging`, `state` | Milliwatts, plus for in. The daemon sends the amount without a direction; it goes out if `state` is `discharging`. `None` if `power_available` is `false`, or if it is plugged in, not charging and not discharging and the amount is not 0. |
| The strongest flow ever | `Battery::strongest` | **missing** | Milliwatts without a direction, the most there ever was in or out: `power_max_watts`. The daemon has to keep it for good, for its history has only seven days. Until it is told the axis ends at ±60 W, and further out if a point of the history is stronger. |
| The end of the way | `Battery::outlook` | `forecast.status`, `.target`, `.seconds` | `valid` is `Ends`, `estimating` is `Estimating`, all others are `Nothing`. |
| The way to the end | `Battery::way` | **missing** | `forecast.points: [{seconds, percent}]`, beside `seconds` and `target` and only if `status` is `valid`: how the charge will go on, each point as many seconds after `read_unix_ms` as `forecast.seconds` counts them. In order: `seconds` grow, `percent` goes only towards `target`, all between the reading and the end, which are not in the list themselves. Whole per cents are enough, a point where each is reached first, so 99 at most; points that say the same charge again are left out. If one point breaks this none is taken, and the way is straight as if none were told. |
| **When it was read** | `Battery::read` | **missing** | The daemon sends a message only when something changed. A battery that stands still cannot be told from one that is not read any more. It needs `read_unix_ms`, and to send it at least once a minute. Until then the state `stale` cannot be shown. |
| The packs | `Battery::packs` | `devices[]` | `vendor`, `model`, `serial`, `cycles`, `energy_now_wh`, `energy_full_wh`, `energy_full_design_wh` can each be missing. `energy_full_wh` of the whole is not told, and the panel does not add it up: each pack has its own. |
| Limits, asked and in force | `Pack::limits` | `devices[].protection`: `supported`, `desired_enabled`, `desired_start_percent`, `desired_end_percent`; `start_percent`, `end_percent`, `thresholds_verified` | `holds` is what the battery reports, if that is not what was asked. |
| To 100% once; paused by the owner; whether it can be paused and calibrated | `Pack::once`, `paused`, `may_pause`, `may_calibrate` | `protection.charge_once_active`; `charge_behaviour == "inhibit-charge"`; `available_behaviours` | |
| Being calibrated | `Pack::calibrates` | `operation.kind == "calibration"`, `.phase`, `.battery_id` | |
| Low and critical | `Levels` | `policy.warning_percent`, `notify_warning`, `warning_profile`, and the same for `critical` | **Missing: one switch for a level.** The design has one switch, "Low", and a choice of what happens. The daemon has `notify_*` and `*_profile`, which are apart. Off is mapped to no notice and `keep-current`, and then the mode that the level had is forgotten. The daemon should keep it: `warning_enabled`, `critical_enabled`. |
| Tell when it is charged | `Levels::full` | `policy.notify_when_full` | |
| The mode in force, and which there are | `Modes::on` | `PowerProfileState.profile`, `.profiles` | |
| **The mode the owner picked** | `Modes::picked` | **missing** | `battery_automation` has `level`, `status` and `profile`. After a level has switched the mode, nobody tells which one comes back. `power/automation.rs` knows it (`balanced_restore_profile`, and the daemon that holds the others). |
| Whether the levels switch | `Modes::follows` | `battery_automation.status`: `paused` is no | |
| That a level could not switch | `Modes::stuck` | `battery_automation.error` | A sentence. The panel needs no more than that it failed. |
| That it is limited | `Modes::limited` | `performance_degraded` | A code of the service, such as `high-operating-temperature`; the panel has a word for each. |
| Who holds a mode | `Modes::held` | `active_holds[]` | The first one. `application_id` is an identifier; its name is known to `app-daemon`. |
| The four switches | `Modes::tunes` | `battery_aware`, `actions[]`: `trickle_charge`, `amdgpu_panel_power`, `amdgpu_dpm` | One that is not there is `None` and is not drawn as off. |
| Can it suspend, can it hibernate | `Sleep::suspend`, `hibernate` | `PowerSleepState.can_suspend`, `can_hibernate`: `yes`, `challenge`, `no`, `na`; `diagnostics.hibernate_issues` | |
| Keep awake | `Sleep::awake` | `keep_awake` | |
| Who blocks sleep | `Sleep::block` | `inhibitors[]` with `sleep` in `what` and `block` or `block-weak` in `mode` | The first that is not the shell's own. `why` is a sentence of the application. |
| Locking and sleeping under way | `Sleep::doing` | `operation.action`, `.phase` | `requested`, `dispatching`, `accepted`, `preparing`, `returned` are under way. `unknown` becomes `Reply::Unknown`. **Missing:** that it waits for a password. |
| Hibernating by itself | `Sleep::reserve` | `SleepPolicyState.policy.critical_battery`: `enabled`, `percent`, `grace_seconds` | `None` if it is not known. |
| The countdown | `Sleep::counts` | `critical_battery.phase == "countdown"`, `remaining_seconds` | It comes every second. The panel counts by itself in between. |
| That it was cancelled for this time | `Sleep::spared` | `critical_battery.phase == "cancelled"` | |
| Idle times and the lid | `Told::idle` | `policy.battery`, `policy.plugged`, `same_profile`, `lid_action`; `available` | `hibernate_minutes` counts from suspending, not from the last key. `lid.available` may be `false` alone. |
| The history | `News::Past` | `battery.history {hours: 168}` → `points[]` | The panel asks once for seven days and cuts the window itself: `active_time_ms` is the axis. **Missing:** `power_watts` has no direction; `charging` tells it, except for a computer that is plugged in and draining, whose bar then points the wrong way. It must keep a point each minute of the last 24 hours and one each 15 minutes before (§5, 4); today it makes only the latter, so the design's curve of six hours has 24 points. The charge of a point is a whole per cent, which a point each minute draws as small stairs: with a digit more they are gone. |
| That there are new points | `Battery::newest` | `history.latest_timestamp_ms` | |
| Energy by app | `News::Used` | `applications.energyOverview {since_ms, limit}` of `app-daemon`: `total_energy_mwh`, `applications[]`, `energy_confidence` | `limit` 12; what is beyond them is "the rest". Pictures of the applications come from the launcher. **Missing:** that it is still being added up; an empty list with a total of 0 may be that or nothing used. |
| Since when | the source works it out | `history.last_charge_timestamp_ms` | |
| A daemon does not answer | `News::Down`; `Told::modes`, `idle` are `None`; `Used::Failed` | no connection; `available: false` | |

### What it asks

Each request has a number; the answer comes back with it.

| The panel asks | In the core | The daemon's method | What is missing |
|---|---|---|---|
| Read again | `Want::Read` | **none** | There is only `battery.history`; the state is sent when it changes. The connection can subscribe anew, which reads nothing. It needs `battery.refresh`. |
| The history, the energy | `Want::Past`, `Want::Used` | `battery.history`, `applications.energyOverview` | |
| Protect, or not | `Want::Protect` | `battery.setProtection {battery_id, enabled}` | |
| The limits | `Want::Limits` | `battery.setThresholds {battery_id, start_percent, end_percent}` | |
| To 100% once | `Want::Once` | `battery.chargeOnce {battery_id}` | |
| Pause, go on | `Want::Pause` | `battery.setChargingInhibited {battery_id, enabled}` | |
| Calibrate, stop | `Want::Calibrate` | `battery.startCalibration`, `battery.cancelCalibration` | |
| A mode | `Want::Mode` | `powerProfile.set {profile}` | |
| Let the levels switch | `Want::Follow` | `powerProfile.resumeAutomatic` | |
| One of the four switches | `Want::Tune` | `powerProfile.setBatteryAware {enabled}`, `powerProfile.setActionEnabled {action, enabled}` | |
| The levels | `Want::Levels` | `battery.setAlertPolicy {…}` | See "one switch for a level". |
| Hibernate by itself | `Want::Reserve` | `powerSleep.setCriticalPolicy {enabled, percent, grace_seconds}` | |
| Idle times, lid | `Want::Idle` | `powerSleep.setPolicy {…}` | The whole policy at once. |
| Lock, suspend, hibernate | `Want::Rest(Rest)`: `Lock`, `Suspend`, `Hibernate` | `powerSleep.lock`, `.suspend`, `.hibernate` | |
| Keep awake | `Want::Awake` | `powerSleep.setKeepAwake {enabled}` | |
| Do not hibernate this time | `Want::Spare` | `powerSleep.cancelCritical` | |

The methods that set the hardware are run with `battery.operation.start`, which gives an
operation with a budget of 300 seconds that can be asked about after the connection was
lost. That belongs to the connection. A lost answer is `Unknown`, a refusal `Refused`.

## 3. How what moves with the clock is computed

Nothing in the core reads a clock. Each call has a [`Now`](core/src/seam.rs): `ms`, a
count that only goes up and by which waits and the countdown are measured; `utc`, the
milliseconds since 1970 by the clock on the wall; and `offset`, how many minutes that
clock is from UTC where the owner is.

- **The end** is `read + seconds`, a moment. It does not move while the clock goes on, and
  the time left is the end minus now, never less than nothing. A new reading moves it.
- **A level** is reached where it lies on the way that the daemon foretells: between two of
  its points at a share of the time that is the share of the charge. If no points are told
  the way goes straight from the reading to the end. The panel makes no forecast of its own.
  It never divides energy by flow.
- A reading older than three minutes is **old**: nothing is foretold from it.
- **The axis of the history** is the time in use that the daemon counts with each point.
  Now stands as far behind the last point as the clock has gone on, but no more than
  twenty minutes: beyond that the computer was off or the daemon was not there. The window
  ends now and is six hours, a day or a week *of use* long; if there was less, it is as
  long as what there is, but at least an hour.
- **A point** has the clock time at which it was read. It is shown with the present
  `offset`: after the clocks were changed the points before that are an hour off. No
  message tells the offset of the past.
- **A bar** is the mean over time of the flow in its stretch: each point counts for the time
  up to its neighbour, a minute at least and a quarter of an hour at most. Where the points
  are denser they do not weigh more. In 24 hours and 7 days a bar tells how much flowed in all
  of its time: the time in which nothing flowed counts, and so does that of the other way. Only
  time of which the flow is not known does not. In 6 hours a stretch is a quarter of an hour,
  and a bar tells how strong the flow was while there was one: a charger that was pulled out a
  minute after the window begins gives a full bar at its left edge (the picture `pastminutes`).
- **The bars of a thinned history** are the mean of the points that are left, and those are the
  ones that stood out. So they read higher than the true mean. That is only so with more than
  2,500 points (section 4), which the daemon will never have.
- **The countdown** ends at a `ms`. A message moves the end only if it says something more
  than a second and a half away from what the panel counts, so that it never jumps back.
  When it ends, the panel does not hibernate: the daemon does.
- **A history that did not come** is asked for again after a minute (`PAST_MS`), as long as
  somebody looks. What came before stays; if nothing did, the chart says that it is not known.
- The panel wakes when a shown minute changes, when the reading gets old, when a wait ends,
  and each second of a countdown (`Model::due`).

What is **not known** is an `Option` without a value, from the seam to the picture:
flow, energy, health, cycles, a switch of the hardware, a point of the history. It is
shown as "Watts not known", "–" or left out, and is never counted as 0. A charge above 100
is not told by the daemon and is taken for 100. A flow of more than 1000 W, a forecast of
more than 1000 hours, a full charge of nothing, an energy of more than 1000 kWh and a point
that is later than now are not believed: they count as not told.

A **text** from outside, which names an application, a battery or a reason, is cut at 200
characters where it is heard (`text::LONGEST`), and ends with "…" then; the tip that shows it
whole shows that much. It is always cut between two letters, never between a letter and its
accent (`kit::letters`).

A **list** from outside is held to what can be shown, where it is heard:

- of the **applications** the 12 that used most have a name (`used::APPS`). What the others
  used is added up and is part of "Other", as "the rest";
- of the **packs** the first 2 are shown (`model::PACKS`), in the tabs *Levels* and *Health*
  and in the choice of limits. *Health* says how many more there are; their limits and
  their health are not shown. The charge, the flow and the end are told for the whole battery
  and are right with any number of packs. Nor is it shown that a third one is calibrated:
  what is seen of it is only what it does to the whole. While it drains its pack the panel
  says "Plugged in, draining" in amber, as if the charger were too weak, and Alt C offers to
  calibrate the shown one;
- of the **history** the points of the last seven days in use are kept, and the last one
  before them, from which the line comes in. The daemon will keep one each minute of the last
  24 hours and one each quarter of an hour before, 2,017 of a full week, and they are drawn
  whole. Only of more than 2,500 (`thin::POINTS`) some are left out, by their time: of each
  five minutes of the last day, and of each quarter of an hour before, stay the highest and
  the lowest charge, the strongest flow in and out, and both ends of the longest time in which
  the computer was off, and always the very first and the very last point. So no hour loses
  anything because another one has too many, and at most 5,200 are left (`thin::MOST`).

Neither is a setting that the daemons themselves would refuse: hibernating by itself outside
1 to 20% or with a warning outside 30 to 300 seconds, and an idle time of more than seven
days. The daemons take each of these two settings as a whole, so nothing in it can be changed
while a part of it is not known: then the whole setting counts as not known, is shown as that,
and is not offered. Nothing else waits for it. Low and critical are not left out in this way,
for the modes and the pictures hang on them: a level above 100 is taken for 100, and a
critical one above low for low.

## 4. What the panel promises

Each is named by its test in `core/tests/promises.rs`; those marked P are also tried on
random input in `core/tests/chance.rs`. Those marked D are about the drawing and are tested
in `ui/kit/src` without a window; those marked V in `src/tests.rs`, in one. There the panel is
also worked at random (`play`). Whether a key was kept that had to be is judged by what stands
on the screen, the clock and what the owner did (`Onlooker`), and not by the guard itself.

| Name | Promise | |
|---|---|---|
| `battery.known.none` | What was not told is shown as not known, never as 0. A history that did not come is not an empty one, and is asked for again. | P |
| `battery.known.absurd` | A reading that cannot be is taken as not told. | P |
| `battery.end.stands` | Between two readings the moment of the end does not move. | P |
| `battery.end.levels` | The levels ahead are passed in the order of their charge, after now and not after the end. | P |
| `battery.end.old` | From an old reading nothing is foretold. | P |
| `battery.end.way` | The levels lie on the way that the daemon tells. One that cannot be is not taken, not even in part. | P |
| `battery.end.plugged` | A level is only shown ahead while the computer runs on battery. | P |
| `battery.past.window` | The history has no point from outside its window, and none is lost inside. Of too many what stands out in each stretch of time stays (section 3). | P |
| `battery.past.off` | Time in which the computer was off has no width. | P |
| `battery.past.walk` | Every point, and every level ahead, can be walked to, and no step leaves them. | P |
| `battery.past.mean` | A bar is the mean over time. It is never higher than the strongest flow in it, what went in never hides what went out, and every flow on the axis is in a bar. | P |
| `battery.past.measure` | A bar means the same in every range, and none is cut off. | P |
| `battery.limits.valid` | No limits are asked for but 0 ≤ resume < stop ≤ 100. | P |
| `battery.limits.holds` | Until the battery has taken new limits, the old ones are told as those that hold. | |
| `battery.limits.pack` | With several packs a limit is only asked for the one that is shown. What is in the hand belongs to its pack and goes with it, and the line says so. | P |
| `battery.levels.valid` | No levels are asked for but critical ≤ low ≤ 100, and hibernating between 1 and 20%. | P |
| `battery.levels.off` | A level that is off switches nothing and tells nothing. | P |
| `battery.idle.valid` | Hibernating never comes before suspending, and neither is asked for after more than seven days from the last key. What the daemon has already is shown and may stay: it takes each of the two times by itself, so together they can be twice as long. | P |
| `battery.idle.back` | A handle that is moved away and back in one go leaves the other where it was. | P |
| `battery.draft.leaves` | Only Enter, Tab, Shift Tab or letting go saves. Escape, and a hand that goes far away, bring the old value back. | P |
| `battery.used.sum` | The rows of the energy add up to the total. | P |
| `battery.used.none` | "Nothing used", "being added up" and "not available" are not the same. | |
| `battery.ask.one` | Of each kind one change is under way at a time. | P |
| `battery.ask.offered` | A command that is offered does something, and one that is not offered asks for nothing. | P |
| `battery.ask.truth` | A change is said to be done only when the daemon has told it. Locking and sleeping are done when it has answered so and is not at it any more; the one without the other says nothing. | P |
| `battery.ask.end` | Everything that is under way comes to an end, also when no answer comes. Only the first answer counts. | P |
| `battery.ask.unknown` | When no answer comes, that is what the panel says, and it does not ask again by itself. | P |
| `battery.ask.again` | Trying again asks for the same thing, and leaving it changes nothing. | P |
| `battery.sure.asked` | Calibrating, and hibernating by itself, are only switched on after a question. | V |
| `battery.count.cancel` | A countdown can be cancelled from every row, tab and width with the same key. | P V |
| `battery.count.still` | The countdown never goes up. | P |
| `battery.count.daemon` | The panel never hibernates because a countdown has ended. | P |
| `battery.mode.wait` | While the levels wait, no page says that they switch the mode. | |
| `battery.clock.quiet` | After any call that is told the time nothing is due any more at that time, and nothing before the time that the panel names. | P |
| `battery.clock.back` | A clock that is set, back or forward, breaks nothing. | P |
| `battery.down.moment` | A daemon that is back within a second was never missed: what it told stays, and nothing is asked in between. | P |
| `battery.down.quiet` | While the daemon does not answer nothing is asked but to read again. | P |
| `battery.key.meant` | After news has taken away the field, the question or the row with the marker, or has changed what acting on it would ask for, no key asks the daemon for anything until the guard ends (section 1), but one that names its own target; and the line says why. | V |
| `battery.press.meant` | For two seconds after news has changed what a button asks for, the first press on it asks the daemon for nothing, and the line says why. A second one acts, and so does one that cancels a countdown. | V |
| `battery.page.same` | The record, the engine and the screen show the same after everything that can happen. A field that is open and not changed by hand follows what the daemon tells; one that is left shows what holds now, not what held when it was opened. | V |
| `battery.page.told` | After everything that can happen, what sleeps says why in a sentence of this panel, and a screen reader is told what is on the page and nothing else. | V |
| `slider.value.back` | A value on a line leads to a place, and that place back to the value. | D P |
| `slider.grips.apart` | No place on a slider with several handles belongs to two of them, and every handle can be taken. | D P |
| `slider.value.limits` | No hand moves a value beyond its limits. | D P |
| `chart.ahead.ends` | What comes ends inside the picture and clear of now, however long it takes. | D P |
| `chart.ahead.bends` | The way that comes goes through each point where it bends, and never back in time. | P |
| `chart.ahead.apart` | No two signs of what comes touch. | D P |
| `chart.bars.clear` | No bar touches an upright line that crosses its height. | D P |

## 5. What the owner decided

These were questions. The owner answered the first twelve on 31 December 2026, with the answer in
quotes, and those after them on 1 January 2027. What is still to be built is said with each
one, and where.

1. **What is "off" for a level?** "Remember it." A level that is off keeps its number and its
   mode. The panel is built so. **Daemon:** a switch for each level, `warning_enabled` and
   `critical_enabled`; today it can only stop telling and stop switching, and forgets the
   mode.
2. **Which mode comes back when the charge is normal again?** "The mode I picked last." The
   page has it as "You: Performance". The panel is built so. **Daemon:** it has to remember
   that mode, also over a restart, and tell it (`Modes::picked`). Until it does, all that can be
   told is the mode in force: above the levels that is the picked one, but at a level "You:"
   then names the mode that the level has switched on.
3. **How old may a reading be?** "Three minutes." The panel is built so: from then on it says
   how old the reading is and foretells nothing. **Daemon:** it has to tell when it read, and at
   least once a minute; until then no reading looks old.
4. **How many points has the history?** "Dense for today, thin for the week." The panel takes
   a point each minute of the last day and one each quarter of an hour before that, and thins
   what is more (section 3). **Daemon:** it has to keep them so; today it has only the latter.
   ← → walk from point to point, so with them a step is a minute.
5. **Is the way ahead the daemon's or the panel's?** "The daemon, as a curve." The panel draws
   the points that it is told and puts the levels on them. With none told the way is straight.
   **Daemon:** `forecast.points`, as section 2 has it.
6. **What is the measure of the flow?** "Fixed by the charger and battery." The axis ends at the
   strongest flow there ever was, rounded up to full tens of watts, the same in every range.
   With none told it ends at ±60 W. **Daemon:** it has to keep that flow for good and tell it,
   `power_max_watts`.
7. **Does a press on the limits while they are off switch them on?** "No, only save them." The
   panel is built so.
8. **May the panel tell an application's reason for blocking sleep?** "show it & keep it". It
   is on the page of *Suspend* and *Hibernate*, and may be kept with the messages of the panel
   like anything else that it says. The panel is built so; the messages are in memory, the last
   100, and gone with the shell. A log on disk may have it too: see point 15.
9. **Two packs: calibrate one, or both?** "The chosen pack." The panel is built so, and names it
   in the button.
10. **What shows a countdown while the panel is closed?** "The bar, and the panel opens." The
    bar shows it, and the panel opens by itself at the row where Alt C cancels, without taking
    the keyboard. The panel is ready for that: opened at *Hibernate* or at any other row, as a
    list or with its page, it counts in its line and Alt C cancels. **Bar:** the countdown.
    **Shell:** three things.
    - A way to open a panel at a row: `battery::opened`, and then the row (`PanelView::choose`).
      `Panels::open` knows only which panel.
    - A way to open it without the keyboard: today that is one setting for all panels
      (`KeyboardPermit`), not one for each time.
    - A way for Alt C to get there. A window without the keyboard hears no key until somebody
      presses it with the pointer, so while it counts the compositor has to hand Alt C to the
      shell, or the owner has to press Stop.
11. **Which keys act at once in the narrow list?** "As built." Alt B, L, U and H act at once;
    Alt O, P, C and A first open the page and name the command, but Alt C cancels a countdown
    at once.
12. **Are the words of a countdown amber?** "Normal words, amber sign." Words are never
    coloured. A small amber sign stands before a countdown and before "Blocked", "Held" and
    "Limited" at the end of a row. **Kit:** not built. It changes the pictures of every panel,
    so it is done once for all of them. Until then these words are amber here.
13. **How long is a key still meant for what is gone?** It stays at two seconds, and the first
    Enter does nothing however late it comes (section 1). The panel is built so. It is known what
    this costs on each side.
    - *Too short.* The row *Suspend*, `ON_BATTERY` is open and a 4 is typed. The daemon says that
      automatic sleep is not available (`dozes = false`), so the field is gone. 2.1 seconds later
      ↓ goes to *Hibernate*, for it moves the marker and so ends the guard, and Enter
      hibernates.
    - *Too long.* An Enter that somebody presses on purpose, long after the line has told of the
      loss, does nothing the first time. The same key pressed again and again within two seconds
      goes on doing nothing.
14. **Is a press of the pointer meant for what was there, too?** Yes, it gets the same guard as the
    keys. The first press on a button whose meaning has changed within the last two seconds does
    nothing, and the line says why; a second one acts (section 1). **Frame:** built, for every
    panel.
15. **May an application's reason for blocking sleep go into a log on disk?** Yes. The panel still
    writes nothing to disk itself. **Daemon:** it will keep the log of what blocked sleep in its
    database when its state moves there, with a limit on how long; that is a later job.

One more answer was given for every panel. **What do Tab and Shift Tab do with what is in the
hand?** "Tab keeps it and moves on": they save it and go to the next field, and only Escape puts
the old value back. Built, for every field here that holds a setting, see the numbers of *Levels*
in section 1. The history and the energy by app hold none: they are only read, and Tab leaves
them.

## 6. Waiting for the owner

Nothing.
