# Notifications

What `notification-daemon` does, as far as the types in `bar_api::notifications` do not say it.
[Their store](notifications-storage.md) has a page of its own, and the socket is described
[with the others](../README.md#the-sockets).

## What is taken in

The daemon is the server of `org.freedesktop.Notifications`. Limits in bytes of UTF-8: summary
4 KiB, body 64 KiB, app name, desktop entry, sound name and action key 1 KiB, category 256 bytes,
icon, image path, sound file and action label 4 KiB, and at most 64 actions. A whole notification is
at most 128 KiB in the binary form of the socket. A request that is too large changes nothing, in
memory or on the disk.

The strings are untrusted **plain text**, not HTML: show them as plain text, summaries and labels of
actions too. The server advertises `body`, and neither `body-markup` nor `body-images`. An image path
in the hints is not the identity of an app, and icons come from local files and themes, never from a
remote address.

`notifications.notifyUpdate` takes a notification about an update, once for each name: the name is on
the disk before it is answered. So the sender can ask again after any failure.

## The two states

`notifications.changed` is small: how many there are, whether it is quiet and until when, who shows
them, the settings, and `history_revision`. `notifications.active.changed` has all notifications that
are live and not snoozed, with the key of their group and the monitor that had the focus when they
came. Both give the newest state, so who is slow has missed nothing that counts.

* `toast_visible` and `toast_expires_unix_ms` are about the popup, `expires_unix_ms` about the
  notification itself. An ordinary one hides its popup after the configured time and stays in the
  center, where its actions still work. A positive timeout of the sender closes it. Zero never
  expires, and a critical one stays on the screen.
* Quiet hides popups, not notifications. After a snooze the popup has its full time again.
* At most 200 are live. The oldest then closes with the reason `UNDEFINED`, and stays in the history.
* After a restart the live ones of before are closed history: no action and no popup comes back. The
  highest number that was ever given is kept, also of transient ones, so no number is used twice.
* Only the action `inline-reply` allows `notifications.reply`. Other keys use
  `notifications.invokeAction`.
* A group that is dismissed or expires is published once, when all of it is done; on the bus each one
  is closed by itself. Hiding a popup and the end of a quiet time do not change `history_revision`.
* Who reads the history for a revision that was just published gets what belongs to it: a read waits
  until the change before it is on its way to the disk.

## Pages of the history

`notifications.queryHistory` and `notifications.queryCenter` look at the live notifications that are
not snoozed and at the newest **5,000** on the disk, the newest first. The same one, by number and
time, is given once. The text is searched in app name, summary and body, without regard to case;
`%` and `_` are letters like others. At most two reads run at a time.

After each change what is beyond the newest 5,000 and closed is deleted, and what is older than the
configured time. The latter goes also if it is still live, without closing it in memory. Closed
transient notifications are not kept.

* A page of `queryHistory` is at most 512 KiB and can have fewer records than were asked for; there is
  always a cursor to go on. One record that is larger fails.
* `Cursor` is a place, not a lease: it costs nothing, several callers can read at the same time, and
  after a change, a restart or two minutes it is refused with `Changed`. Then begin again with the
  first page. Nothing that changes something is to be repeated because of it.
* With an `anchor`, such as the oldest notification on the screen, each page says whether it has come
  to that place, even if that one was deleted. So a caller can read a list again in the background,
  and change it for the old one in one step.
* `notifications.list` has no search and no promise about changes between two pages.

`notifications.queryCenter` puts them together by app and says nothing about having been read.

* **`Apps`**: the apps by their newest match, never by how many there are. `total_count` counts all,
  `count` the matches.
* **`App`**: the newest three, and a page of five with a number. A page beyond the end is the last
  one. With `page_anchor` it is the page that has this notification now. `selected` gives one in
  full, whatever page is open. Without an `app_key`, `group_key` or `selected` finds the app.
* **`Timeline`**: one day, the newest if none is asked for, 20 entries a page. Notifications with the
  same text, category and urgency, without actions and not cut off, are one entry of at most 50,
  never across two days.
* With `period_groups` the days are today, the week from Monday, the month, and what is older, each in
  this order even when it is empty. What is in `recent` is not in them. Without a `date` no period is
  open. `period_day` is the day from which they were counted, and after midnight the next page is
  refused.

One answer is at most 512 KiB and fails rather than lack something. A read of the center has three
seconds for everything and tries a busy store three times; then it is `Busy`. Keep what is on the
screen and let the user ask again, instead of trying again by a clock. After a change that could not
be written, reads fail until the daemon is started again.

Previews are cut: name 128 characters, icon and image path 512, summary 160, body 240. The search uses
the full text.

**An app** is its desktop entry, else its name as it is written. Icons do not count, because a sender
can change them with each message. Two desktop entries stay two apps, also with the same name. Without
either, or when that is longer than 1024 bytes, each notification is an app of its own. The key groups
and nothing more: it is no proof of who sent it. A kept notification has no actions any more.

The icon of an app is that of its desktop file when the notification came, and it stays as it was. The
desktop files are read again with a new notification, at most every 30 seconds.

## Settings and deletion

`notifications.setAppPolicy` holds for at most 256 apps, and quiet for at most seven days. It is saved
before it is answered. A quiet app never shows a popup, not even for a moment, and popups that are
open close. With `dnd_bypass` an app is shown while it is quiet.

`notifications.prepareDelete` counts **everything that is kept**, not only what a search looks at, so
nothing older appears after a deletion: up to 100,000 on the disk and the 200 live ones. The token
belongs to the connection that asked: another connection cannot use or cancel it, and it goes with
its connection. At most eight questions of one connection wait, each for a minute.
`notifications.cancelDelete` refuses a token that is not known, or not any more.
`notifications.delete` uses the token once, deletes what was
counted, closes the live ones on the bus and publishes one revision. What came later and the policies
stay. If the store fails, the live ones stay too. After an error ask again with `prepareDelete`.

A deadline beyond the year 9999 is refused.
