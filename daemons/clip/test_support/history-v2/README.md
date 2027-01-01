# A history of layout 2

A history file as the daemon wrote it until December 2026, with its full-text index. The
daemon can no longer make one, because it is built without that index. Everything in it is
made up. `src/history_store/upgrade.rs` tests with it what becomes of such a file.

The daemon was killed while it had this file open, so the newest entries are only in the
write-ahead log. Oldest first:

| Entry | |
|---|---|
| `made-up first entry, Straße ΑΒΓ` | |
| `made-up pinned entry` | pinned |
| `made-up large entry lorem …` | 70,020 bytes of text |
| `made-up large entry threshold …` | 65,535 bytes of text, just small enough for a row |
| `made-up image bytes, not a picture` | `image/png`; an image file and an inline echo are registered for it |
| `\0\xff\r\nbinary` | from here on only in the log |
| `file:///nonexistent/made-up/owned-image.png` | names that image file |
| `made-up deleted entry, deletedmarker` | deleted again; its text is still in the log |
| 80,000 bytes | binary |
| `made-up newest entry, only in the write-ahead log` | |
