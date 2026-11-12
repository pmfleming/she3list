# Package selection

update-daemon owns source-qualified availability and explicit policy. Manual
rebuild and scheduled updates select the newest eligible observed package from
the configured source/architecture. A version available on 11 November with a
three-day wait becomes eligible on 14 November. Local rebuilds, approval changes,
newer releases and daemon restarts do not change that timestamp.

Availability records contain a release identity, source snapshot and exact Nix
derivation. Source chronology orders provider observations; version strings are
not guessed to be semantic versions. A source rollback is a new observation.
Package publication evidence is preferred; otherwise durable first observation
is the conservative age basis. A newer waiting release never erases an eligible
release. Generated selections import the chosen derivation with its dependencies,
then verify architecture, version and derivation identity during evaluation.

Stable applications default to 259200 seconds. AI routes have no wait. Local
applications use the local-build snapshot, including tracked edits, without a
wait or persistent pin. System components have an explicit source/track and delay.
An explicit application pin selects an exact recorded release; unavailable pins
block resolution instead of silently falling forward. Removing a pin reuses age.

Build receipts freeze resolutions; they are not user pins. Source changes and
policy changes invalidate built results, not availability evidence. Neither
public observations nor app-daemon's user database authorize privileged changes.
Policy mutations validate identities and an expected policy revision at the
update owner. Existing deployment locks, approvals and recovery remain binding.

The app Settings panel resolves installation paths against the active immutable
inventory, then calls a bounded root-owned Unix socket. Peer credentials must
match the configured source user. Requests contain an allowlisted package/source,
optional known release, and expected policy revision. The deployment and per-tool
locks serialize changes with activation. Saves never modify availability records.
AI pins hold the independently installed provider release; its NixOS fallback is
separate. Unpinning also clears a rollback hold. Read replies do not authorize writes.

Source choices are allowlisted per package. Packages absent from stable Nixpkgs
may keep an explicitly configured flake provider, with the same ordinary waiting
period. Locked flake references retain their NAR hash, revision and timestamp;
selection evaluation checks the exact resulting derivation. Recipe changes reuse
the version's availability age but retain separate artifacts for existing pins.
