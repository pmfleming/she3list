# Update API delegation

update-daemon is the owner of update-specific behavior and wire types. The methods
for updates and the news that something changed are those of its session service.
No bar daemon has them, and none forwards to it: who wants to know about updates
asks update-daemon. Generic desktop notification delivery and transport remain
reusable services. No bar program reads the files or the store of update-daemon, interprets
update phases, merges rebuild history or decides which update incidents notify.

See [the update daemon's contract](../../update/contracts/ownership.md) for the privilege/storage contract.
