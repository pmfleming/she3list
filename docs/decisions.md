# Decisions of the owner

What the owner of this project decided, and when. A decision here outranks any
other document; where another document still asks the question, this file holds the
answer. Each area's own document repeats the answers that concern it.

Decisions marked "as built" or "as drawn" confirm what the code or the design already
does. All others need work that is not done unless a document says so.

## The project

| Decided | Date |
|---|---|
| One Rust repository holds the daemons, their framework, the GPUI shell and the verification tooling. It replaces the QML shell panel by panel. | 31 Dec 2026 |
| The daemons were imported with their history. | 31 Dec 2026 |
| MIT for the whole project. The copyright line names Paul Fleming and contributors. | 31 Dec 2026 |
| Only tokens, kit styling and icons of the design are in the repository. Its pages, drawn with real data, stay outside. | 31 Dec 2026 |
| The design's icons, the weather signs included, were drawn for this design and are published under this licence. | 31 Dec 2026 |
| One process for each daemon. The repository exists to make shared code, copies and boundaries visible, and to let boundaries move; no phase gathers the daemons into one process. | 31 Dec 2026 |
| Rust 1.100 or later. Turso is held at 0.8.4 until 0.9; GPUI and Rust follow upstream through the lock files. Database tests run only on Turso 0.8.4 or later. | 31 Dec 2026 |
| No tokio in the shell. | 31 Dec 2026 |
| Nothing is carried over from the old shell's data: no history, no pinned clipboard entries, no application categories or workspaces. The new shell starts empty. | 31 Dec 2026 |
| The Bluetooth daemon takes over no device that the old one knew. What it remembered of them and their policies stays unread in the old files, and a key that the old daemon put into the keyring stays there untouched. | 2 Jan 2027 |
| The Bluetooth daemon begins without the settings of the old one too: power at login, connecting again after waking up, trust after pairing, the preferred adapter, the two switches for the list, and which adapters were on. A person sets them again once; the old files stay, unread. | 2 Jan 2027 |
| Commits carry no credit for AI tools. | 31 Dec 2026 |
| No JSON between our own programs: they speak the binary socket, and JSON stays only where another program or format dictates it. The daemons move one by one; `app` is the first. | 1 Jan 2027 |

## Verification and the lenses

| Decided | Date |
|---|---|
| Specifications are on the code and point to proofs. A higher tier of evidence needs no lower one. | 31 Dec 2026 |
| Only the owner approves or retires a contract. No tool or agent runs `tv approve` or `tv approve --retire`. | 31 Dec 2026 |
| For now the key that signs approvals is unlocked by the desktop keyring as it is. That does not stop a program running as the owner from signing, so the rule above is a rule and not a lock. Stronger protection follows if the project matures. | 31 Dec 2026 |
| The proofs move into this repository, in a folder of their own. Done: `proofs/`. The signed approvals are kept in this repository too, in the ledger. | 31 Dec 2026 |
| The quality and performance lenses stay in their own repositories and run once for each finished panel, not on every change. | 31 Dec 2026 |
| The quality lens gates on "no worse than the baseline": every imported package is held to its own baseline, and new crates to the lens's limits. | 31 Dec 2026 |
| The permanent ledger of proofs and approvals is a tracked file in this repository, beside the contracts. It changes only by commits that the owner makes or approves, and every merge is checked for changes to it. | 31 Dec 2026 |

## The store

The store's own part of all of these is built
([store/DECISIONS.md](../store/DECISIONS.md)), and `app` is the first daemon that uses it
([how](../daemons/app/docs/move-to-the-project-store.md)).

| Decided | Date |
|---|---|
| One database file for each daemon, "with the hope to combine them if Turso becomes reliable on many writers and many readers". The usage figures of applications are the one exception: they have a second file. The shared-file layout and the canary tests for Turso's faults stay, so a later release can be judged. | 31 Dec 2026 |
| Nobody reads a database beside its writer. `nm-daemon debug logs` always asks the daemon; with the daemon stopped there are no logs. A `--follow` that is running waits for the daemon to come back. | 31 Dec 2026 |
| `update`: the observations server does all the writing, and the short-lived commands send to it. | 31 Dec 2026 |
| The writing connection gets a cache of 64 MiB where a daemon writes large batches. Readers keep 1 MiB. | 31 Dec 2026 |
| When a database cannot be opened, nothing is replaced on its own. The shell tells the person and offers three choices: restore the last snapshot, start with an empty database, or wait. Two files have no snapshots and rules of their own: the clipboard's history and the usage figures of applications. | 31 Dec 2026 |
| `store.queue.turns_go_round` is stated for many turns, not for one: over any run of turns, nobody who waits is passed over by more than one turn of each other who waits. The new wording is `store.queue.nobody_is_passed_twice`, and it is proved. It is the owner's to approve; until then the old contract stays beside it. | 31 Dec 2026 |

## Every daemon

| Decided | Date |
|---|---|
| A prompt, such as one for a pairing code or a network password, belongs to whoever started the pairing or the connection. If nobody here started it, it belongs to the shell's panel. A caller that connects late is told which prompts are open, and everyone else is told when one was taken. The rule comes from the Bluetooth and network daemons. | 31 Dec 2026 |
| A refusal never repeats a secret. When a secret was sent in the wrong form, the refusal names the field and what was expected, never the value. Only the wording of these errors changes. The rule comes from the network daemon. | 31 Dec 2026 |
| While something a daemon needs is away, such as the system bus, its service never gives up, but slows down: systemd has no limit on the starts, and waits 2 seconds before the first and at most 30 before a later one. Built for the services of the session ([how](../daemons/README.md#when-a-daemon-ends-with-an-error)). | 1 Jan 2027 |

## The clipboard

| Decided | Date |
|---|---|
| The full-text index goes. | 31 Dec 2026 |
| Contents above 64 KiB are kept as files beside the database. | 31 Dec 2026 |
| The clipboard's file has no snapshots, so nothing that was wiped comes back and a damaged history cannot be restored from a copy. | 31 Dec 2026 |
| The limit of 100,000 entries stays. A search runs in the background and shows the first page at once. | 31 Dec 2026 |
| When the history is damaged at the start, the person is asked each time. The daemon starts with no history, and the panel offers three choices: delete the damaged one, keep it aside, or try again. Until the choice is made nothing is recorded. | 31 Dec 2026 |
| Deleting a single entry takes it out of the list and does not overwrite its text. The text may stay in the database file until something else is written there. The panel and the documents say so. There is no moment after a deletion in which a copy is not recorded. | 31 Dec 2026 |
| "Wipe everything" starts a new file and also removes the folders that an earlier "reset store" moved aside. After a wipe no copied text is left anywhere the daemon put it. | 31 Dec 2026 |
| A wipe also clears what is on the clipboard at that moment. After a wipe nothing can be pasted, and nothing from before the wipe can come back into the history. | 31 Dec 2026 |
| The plain-text history folder of the earlier daemon stays where it is. The new daemon starts empty, does not mention the folder, and a wipe does not touch it. | 31 Dec 2026 |

## The application daemon

| Decided | Date |
|---|---|
| The list of all installed programs is no longer stored. The daemon keeps only what a scan cannot find again: the preferences and the usage history. | 31 Dec 2026 |
| The usage figures (24 hours of processor and memory, 7 days of energy) are stored, so that the graphs are not empty after a restart. They get a database file of their own, without snapshots. If that file is damaged, the graphs start empty and nothing else is lost. The preferences keep their small snapshots. | 31 Dec 2026 |
| "the application resource data may be being recorded too often - reduce it in the background & increase it when the panel is visible". The Applications panel tells the daemon when it is visible. When this was decided, the daemon recorded one point every 15 seconds for each running application. The two new rates were not named. Built: one point a minute, and one every 15 seconds while a panel watches ([how](../daemons/app/docs/history-storage.md#how-often)). | 31 Dec 2026 |

## The network and Bluetooth daemons

| Decided | Date |
|---|---|
| The Bluetooth panel does not offer file transfer for now. Three known faults of the daemon stay recorded and are not mended: an offered file is announced only on D-Bus, the reason for a failed transfer is lost on the socket, and an incoming file cannot be cancelled. | 31 Dec 2026 |
| The network daemon does not wipe passwords from its memory after use (as built). | 31 Dec 2026 |
| `nm-daemon debug logs --follow` connects again by itself. When the daemon goes away, the command says so in one line, waits, and carries on from the last record it showed. | 31 Dec 2026 |

## The engine (`ui/kit-core`)

| Decided | Date |
|---|---|
| `kit.draft.not_lost`: a second F1 keeps the draft that already waits. Built; the contract stayed as written. | 31 Dec 2026 |
| `kit.focus.in_sight`: when the search box goes inactive, the marker moves to the first thing that can be used. Built; the contract stayed as written. | 31 Dec 2026 |
| `kit.time.cut`: a countdown that follows another starts at the moment the first ran out. Built; the contract stayed as written. | 31 Dec 2026 |
| Escape in a panel's list closes the panel. An open page is folded away first. Built; the contract is `kit.focus.escape`. | 31 Dec 2026 |
| Fields and commands of one drawing have different names. This stays a rule for panels; a build for tests stops at a drawing that breaks it. | 31 Dec 2026 |
| Tab and Shift Tab keep what is in the hand and go to the next field or the one before. Only Escape puts the old value back. This holds for every panel. Built in the engine, where a field that does something says so by itself, and in Audio, Battery, Media and Time & Weather; the contract is `kit.draft.tab`. | 31 Dec 2026 |
| Tab keeps a changed setting of Media, and leaves a picture of Time & Weather at the time it was moved to. Tab on Media's place in the track jumps there, as Enter does, so that Tab does the same in every field. Built. | 2 Jan 2027 |
| Everything that can be asleep says why. So the engine holds the reason of an option and of the search box too. Built; what the engine does with a key or a press is the same, and the proofs hold with the new types: all 49 were checked again. | 1 Jan 2027 |
| A draft that waits while the value of its field changes is kept, and Escape gives the new value. The cost is known: Enter then saves the older text over the newer value, and the text is in sight before that. Built, for a draft behind the log, the settings or a question; the contract is `kit.draft.waited`. | 1 Jan 2027 |
| When a new value comes under an edit that is open and that nothing covers, the text stays and Escape gives the new value there too. Built; the contract is `kit.draft.news`. | 1 Jan 2027 |
| An edit in which nothing was typed, and which waited behind something, comes back holding what its field holds now. Enter can then not save an old value that nobody typed. Built; the contract is `kit.draft.untouched`. | 1 Jan 2027 |
| Enter in an open edit in which nothing was typed, and whose field has come to hold another value, saves nothing: the edit closes and the new value shows. Built; the contract is `kit.draft.enter`. | 1 Jan 2027 |
| When a field that is open already is opened again, what was typed stays typed, and Escape gives what the field holds now. Built; the contract is `kit.draft.again`. | 1 Jan 2027 |
| When the field comes to hold exactly the text that was typed, Escape gives the older value until the next news. This is accepted: the engine cannot tell such news from a panel that draws the draft. | 1 Jan 2027 |

## Every panel

| Decided | Date |
|---|---|
| When a panel's daemon goes away, the panel keeps its last data for about a second and only then says that the data is not available. | 31 Dec 2026 |
| A warning has an amber ground and words in their normal colour. | 31 Dec 2026 |
| A title that is too long is cut after two lines; a tip shows it whole. | 31 Dec 2026 |
| On a low screen a panel's picture gets smaller so that its controls stay in sight. | 31 Dec 2026 |
| Dark only for version 1. A light set of colours can follow. | 31 Dec 2026 |
| Shortcuts as drawn: Super I opens the Tray, Super O Audio, Super F1 Messages, Super comma goes to a pop-up. | 31 Dec 2026 |
| Words are never coloured. A small amber sign stands before a countdown, and before "Blocked", "Held" and "Limited" at the end of a row. The kit and the pictures of every panel change. This differs from the drawing. | 31 Dec 2026 |
| Everything that can be asleep says why. Built. In the kit the compiler holds it. That a panel gives the engine the reason, only tests hold. | 1 Jan 2027 |
| A reason has at most 8 words. A name that is filled in counts as one, and there is no lower limit. Reasons that were longer are reworded. Built. A sentence that is too long does not compile. One that becomes too long with another inside it is drawn, and the tests find it. | 1 Jan 2027 |
| In the kit a list of buttons is called `buttons`, and the key that presses something is called `key`. Built. Two lists keep the name of their place, `inside` the search box and the `seats` of a page. | 1 Jan 2027 |
| In the kit the word for an amount from 0 to 1 is `share`. Built. | 1 Jan 2027 |

## Media

| Decided | Date |
|---|---|
| The media keys act on the player that has the bar (as built). | 31 Dec 2026 |
| The pin and the chosen buttons are remembered for each player. | 31 Dec 2026 |
| "No news" is shown only after the connection to the daemon broke. The daemon sends no sign of life. | 31 Dec 2026 |
| A stopped player shows as paused, and a refused command gets a line at the bottom (as built). | 31 Dec 2026 |
| Cover pictures may come from the internet. The daemon fetches them, behind a switch that is on by default. | 31 Dec 2026 |
| Players get a sign for what they play. No company marks. | 31 Dec 2026 |
| Alt K stays (as built). | 31 Dec 2026 |

## Time and weather

| Decided | Date |
|---|---|
| The daemon sends the next change of a clock, so the panel counts across it. | 31 Dec 2026 |
| The name of the place where the person is gets looked up, behind a switch that is on by default. | 31 Dec 2026 |
| An old forecast is shown, marked with its hour, until its hours run out. | 31 Dec 2026 |
| F5 says the truth when nothing new was read. The daemon keeps 24 hours of a forecast (as built). | 31 Dec 2026 |
| A place that is only looked at gets its weather. | 31 Dec 2026 |

## Battery

| Decided | Date |
|---|---|
| A level that is switched off keeps its number and its mode, and switching it on brings both back. The daemon stores for each level whether it is on (`warning_enabled`). | 31 Dec 2026 |
| When the charge is normal again after a level switched the mode, the mode that the person chose last comes back. The daemon stores that mode and tells it, and the panel shows it, for example as "You: Performance". | 31 Dec 2026 |
| A reading is called old after three minutes (as built). The daemon adds the time of the reading to what it tells. | 31 Dec 2026 |
| The history has a point every minute for the last 24 hours and one every 15 minutes for the older part of the week, about 2,000 points in all. The panel's bound of 1,500 points is raised to fit. | 31 Dec 2026 |
| The daemon tells the way ahead as points of a curve. For charging, the curve slows down near full, as learnt from earlier charges. The panel only draws it, and the bar and the notices use the same forecast. | 31 Dec 2026 |
| The scale of the flow is fixed by what this computer can do: the largest flow ever seen, rounded up to a round number. It is the same in every view, and the axis says it. The daemon tells the largest flow. | 31 Dec 2026 |
| Moving a limit while protection is off saves the limit and does not switch protection on. The page says that protection is off, with Alt B beside it (as built). | 31 Dec 2026 |
| An application's reason for blocking sleep, which can name what is played or edited: "show it & keep it". It is shown on the Sleep page and may be kept in the panel's messages. Whether it may also be written to a log on disk was not decided; until it is, it is not written there. | 31 Dec 2026 |
| With two packs, calibration acts on the chosen one, and the button names it (as built). | 31 Dec 2026 |
| A countdown to hibernating is shown while the panel is closed. The bar shows it in place of the battery's figure, with the amber sign that stands before every countdown. The Battery panel opens by itself on the row where Alt C cancels, without taking the keyboard. The daemon's notice stays for when the shell is not running. | 31 Dec 2026 |
| In the narrow list Alt B, L, U and H act at once. Alt O, P, C and A first open the page and name the command (as built). | 31 Dec 2026 |

## Audio

Two more decisions about Audio are under "Other panels".

| Decided | Date |
|---|---|
| In the narrow list a key that only opens another view and changes no sound acts on the first press, as Alt B does (as built). | 31 Dec 2026 |
| 100% is the most the panel asks for. It shows a level that is above 100% (as built). | 31 Dec 2026 |
| A switch in the panel's settings, off by default, lists the sockets with nothing in them, greyed, with "Nothing plugged in". The daemon tells which sockets are empty. | 31 Dec 2026 |
| While a level is moved, quieter is heard at once, and so is louder in small steps. A jump upwards of more than 30% in one move (End, a typed number, a far click on the waves) is only shown, and asked for with Enter or on letting go. | 31 Dec 2026 |
| Alt W, switched off, shuts every microphone of this computer, also one that only a single program uses (as built). | 31 Dec 2026 |
| The panel opens no full mixer; it is meant to be enough. Alt A and its button are removed. A recording that is too quiet cannot be raised above 100% from here. | 31 Dec 2026 |
| A step is 5%, and 1% with Shift, for the panel's keys and for the volume keys. | 31 Dec 2026 |

## Other panels, from the design's open choices

| Decided | Date |
|---|---|
| Audio: quieter, louder and mute follow the two-press rule of the other panels in the narrow list. This differs from the drawing. | 31 Dec 2026 |
| Audio: only connected devices are listed. Sockets with nothing in them are listed only when a setting, off by default, asks for it. This differs from the drawing. | 31 Dec 2026 |
| Tray: Enter on a program without a window opens its menu; the live picture of a window is on and can be switched off (as drawn). | 31 Dec 2026 |
| Updates: new versions are built in the background and used at the next restart (as drawn). | 31 Dec 2026 |
| Calendar and Storage: picking in the picture moves the list there and hides nothing (as drawn). | 31 Dec 2026 |
| Bar: the date opens Calendar, the time opens Time and weather; below about 1450 px of width only the list opens (as drawn). | 31 Dec 2026 |
| Message log: the page shows the bad lines, with a key for all lines. This differs from the drawing. | 31 Dec 2026 |

## Still with the owner

- The twenty questions in `ui/kit-core/ENGINE.md`, section 15, other than Escape in the list: they are best judged by trying the gallery.
- The checks at the real keyboard in `ui/README.md`, "To check by hand".
- Reading and signing the contracts.
