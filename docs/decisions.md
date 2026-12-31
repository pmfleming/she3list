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
| Commits carry no credit for AI tools. | 31 Dec 2026 |

## Verification and the lenses

| Decided | Date |
|---|---|
| Specifications are on the code and point to proofs. A higher tier of evidence needs no lower one. | 31 Dec 2026 |
| Only the owner approves or retires a contract. No tool or agent runs `tv approve` or `tv approve --retire`. | 31 Dec 2026 |
| For now the key that signs approvals is unlocked by the desktop keyring as it is. That does not stop a program running as the owner from signing, so the rule above is a rule and not a lock. Stronger protection follows if the project matures. | 31 Dec 2026 |
| The proofs move into this repository, in a folder of their own, and the signed approvals are kept there too. | 31 Dec 2026 |
| The quality and performance lenses stay in their own repositories and run once for each finished panel, not on every change. | 31 Dec 2026 |
| The quality lens gates on "no worse than the baseline": every imported package is held to its own baseline, and new crates to the lens's limits. | 31 Dec 2026 |

## The store

The store's own part of all of these is built
([store/DECISIONS.md](../store/DECISIONS.md)), and `app` is the first daemon that uses it
([how](../daemons/app/docs/move-to-the-project-store.md)). What is left is said in each row.

| Decided | Date |
|---|---|
| One database file for each daemon, "with the hope to combine them if Turso becomes reliable on many writers and many readers". The shared-file layout and the canary tests for Turso's faults stay, so a later release can be judged. | 31 Dec 2026 |
| Nobody reads a database beside its writer. `nm-daemon debug logs` always asks the daemon; with the daemon stopped there are no logs. The store refuses such a read; `nm` has to change. | 31 Dec 2026 |
| `update`: the observations server does all the writing, and the short-lived commands send to it. To be done in `update`. | 31 Dec 2026 |
| The writing connection gets a cache of 64 MiB where a daemon writes large batches. Readers keep 1 MiB. | 31 Dec 2026 |
| When a database cannot be opened, nothing is replaced on its own. The shell tells the person and offers three choices: restore the last snapshot, start with an empty database, or wait. The store asks and obeys; `app` passes it on over its socket, the other daemons and the shell have to follow. | 31 Dec 2026 |
| `app`: nothing is carried over from the old files, not even the categories and workspaces the person chose. The old files stay and are not touched. | 31 Dec 2026 |
| A namespace can do without snapshots; damaged, it then starts empty without a question. | 31 Dec 2026 |
| `app`: the list of installed programs is not stored: "Drop them." A scan finds it again at each start. | 31 Dec 2026, 17:22 |
| `app`: the usage history is "stored, not in backups": in a file of its own without snapshots. If that is damaged the graphs begin empty. The preferences keep their snapshots. | 31 Dec 2026, 17:25 |
| `app`: "the application resource data may be being recorded too often - reduce it in the background & increase it when the panel is visible". One point a minute, and one every 15 s while a panel watches ([how](../daemons/app/docs/history-storage.md#how-often)). | 31 Dec 2026, 17:28 |

## The clipboard

| Decided | Date |
|---|---|
| The full-text index goes. | 31 Dec 2026 |
| Contents above 64 KiB are kept as files beside the database. | 31 Dec 2026 |
| The clipboard's file has no snapshots. A wipe is a wipe; a damaged history starts empty. | 31 Dec 2026 |
| The limit of 100,000 entries stays. A search runs in the background and shows the first page at once. | 31 Dec 2026 |

## The engine (`ui/kit-core`)

| Decided | Date |
|---|---|
| `kit.draft.not_lost`: a second F1 keeps the draft that already waits. The engine changes; the contract stays as written. | 31 Dec 2026 |
| `kit.focus.in_sight`: when the search box goes inactive, the marker moves to the first thing that can be used. The engine changes; the contract stays as written. | 31 Dec 2026 |
| `kit.time.cut`: a countdown that follows another starts at the moment the first ran out. The engine changes; the contract stays as written. | 31 Dec 2026 |
| Escape in a panel's list closes the panel. | 31 Dec 2026 |

## Every panel

| Decided | Date |
|---|---|
| When a panel's daemon goes away, the panel keeps its last data for about a second and only then says that the data is not available. | 31 Dec 2026 |
| A warning has an amber ground and words in their normal colour. | 31 Dec 2026 |
| A title that is too long is cut after two lines; a tip shows it whole. | 31 Dec 2026 |
| On a low screen a panel's picture gets smaller so that its controls stay in sight. | 31 Dec 2026 |
| Dark only for version 1. A light set of colours can follow. | 31 Dec 2026 |
| Shortcuts as drawn: Super I opens the Tray, Super O Audio, Super F1 Messages, Super comma goes to a pop-up. | 31 Dec 2026 |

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

## Other panels, from the design's open choices

| Decided | Date |
|---|---|
| Audio: quieter, louder and mute follow the two-press rule of the other panels in the narrow list. This differs from the drawing. | 31 Dec 2026 |
| Audio: only connected devices are listed. This differs from the drawing. | 31 Dec 2026 |
| Tray: Enter on a program without a window opens its menu; the live picture of a window is on and can be switched off (as drawn). | 31 Dec 2026 |
| Updates: new versions are built in the background and used at the next restart (as drawn). | 31 Dec 2026 |
| Calendar and Storage: picking in the picture moves the list there and hides nothing (as drawn). | 31 Dec 2026 |
| Bar: the date opens Calendar, the time opens Time and weather; below about 1450 px of width only the list opens (as drawn). | 31 Dec 2026 |
| Message log: the page shows the bad lines, with a key for all lines. This differs from the drawing. | 31 Dec 2026 |

## Still with the owner

- The twenty questions in `ui/kit-core/ENGINE.md`, section 14, other than Escape: they are best judged by trying the gallery.
- The checks at the real keyboard in `ui/README.md`, "To check by hand".
- Reading and signing the contracts.
