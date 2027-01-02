# Generic result ranking

The `shelllist-search` framework library owns the fuzzy/typo matching algorithm. `bar-daemon`
keeps lists of its callers and looks in them, with `search.catalog`, `search.query` and
`search.release`. Domain queries that a provider has ranked keep their own order.

The name of a list belongs to the connection that gave it. Revisions go up, the same list may come
twice, an older one is refused, and a query is for the revision that is there now. When the
connection ends, all its lists go. A release takes one list away, and nobody else's of the same
name. Nothing of a list or of a query is kept on disk or told by a stream.

A caller has at most 128 lists and 4 MiB in all of them, with what the daemon needs to keep an
entry. A list has at most 20,000 entries. At most 64 callers have lists, and two rankings run at
once. `Busy` is for asking again; `Full` and a list that is not in order are for the caller to
mend.

`src/daemon/status/catalogs/tests.rs` covers the lists, their revisions, whose they are, the limits
and the release. `tests/session/bar.rs` asks the finished daemon.
