# Generations implementation qualification — 12 November 2026

Stages 1–6 are committed separately in update-daemon and their consumers.
Stage 7 adds explicit retained-system rollback, recovery journals, predecessor
retention, and regression fixes found by package and UI qualification.

## Acceptance evidence

- Nix worker package: 195 tests passed, five environment-dependent tests ignored;
  packaged runtime probes and rebuild script checks passed.
- Nix Shelllist checks `qmlTests`, `qmlLint`, `protocolBindings`,
  `generatedContracts`, and `packagedImports` passed. Qt reported 772 passed,
  zero failed, one skipped. The bar-daemon dependency built and passed its tests.
- The resolver and persistent-ledger fixtures select the 11 November stable
  version on 14 November despite intervening rebuilds and a newer waiting
  version. Recipe changes preserve version age while explicit pins retain the
  exact derivation. The Nix selection fixture builds that chosen derivation.
- Native worker tests exercise manual approval, scheduled staging, policy
  revisions, vendor pin/unpin, explicit rollback with nonconsecutive generation
  numbers, activation failure recovery, and deployment-lock contention.
- Rebuild-report, source snapshot, deployment-lock, and pruning script checks
  pass. Pruning retains the previous system and interrupted recovery targets.
- Pure inventory fixtures cover missing metadata, explicit package identity,
  ambiguous names, and registry entries that must not evaluate unrelated
  packages. The assertions also pass against the evaluated host inventory.
- Host toplevel evaluation succeeds using frozen local sources and an earlier
  Scratchpad fixture. This is module evaluation, not a checked host rebuild.
- Read-only probing finds 15 retained generations, with 467 current. Its Local
  apps page returns 18 records, including 16 available Git comparisons. Two
  desktop wrappers without recorded repository mappings remain unavailable.
- Qt interaction checks cover generation navigation, app policy save/discard,
  request fencing, the generation-to-CLI-app settings route, and application
  actions. Historical generations do not receive live comparison data.

## Deployment status

The full checked host rebuild, activation, real scheduled-update staging and
next-boot verification remain pending. The user requested waiting until the
concurrent Scratchpad work is finished. No Scratchpad files were staged or
committed by this implementation, and no system activation was performed.

Resume with the checked rebuild after Scratchpad is ready, then verify the
deployed generation reader, policy service, persistent package ages, local
source inventory, and scheduled staging before completing stage 7.
