# Generation reads

`updates.listGenerations` and `updates.getGeneration` are session read APIs.
Both accept a bounded query with generation, page, offset, query and revision.
List replies contain items, total, next_offset and a revision of profile identities.
Detail pages are system, local, applications, libraries and changes. A stale
revision or removed generation requires a fresh list; it never selects another
system silently. List pages contain at most 50 rows and inventory pages 100.

The worker enumerates retained system profile links, resolving active, booted and
next-boot separately. Missing metadata is unavailable, not an empty installed
inventory. Contents come from the selected system's immutable etc manifest.
Current alone includes cached availability and local checkout comparisons.
The app catalog supplies labels; it never replaces historical package facts.

Rebuild captures local source fingerprints into the system's local-sources.json.
Library/dependency store paths are captured after building into a system-keyed
worker-owned record; unavailable names and versions remain null. Existing rebuild
logs may add exact-system operation evidence, but never authorize activation.
Read APIs do not fetch, evaluate, build, create storage or change policy.

Rollback accepts an exact retained system path, never an inferred generation
number. It serializes with deployment and pruning, roots the previous system,
journals active/profile preimages, and restores both on activation failure.
Interrupted recovery remains journalled until successful. Transition evidence is
recorded separately from immutable installed inventories. Pruning protects the
previous target and any in-progress recovery roots. Independent AI profiles keep
their own rollback ownership.
