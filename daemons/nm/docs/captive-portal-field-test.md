# Captive-portal field test

Use this checklist on a network that permits testing. Never record or share portal credentials, cookies, authorization tokens, or QR payloads.

## Capture

1. Start from a disconnected state and note the local time.
2. Follow the daemon log while connecting with Shelllist:

   ```sh
   nm-daemon debug logs --since 1 --follow
   ```

3. Optionally look at what the daemon says now, in a separate terminal. `network connectivity`
   makes NetworkManager check again, so use it sparingly:

   ```sh
   nm-daemon wifi status
   nm-daemon network connectivity
   ```

4. Connect with Shelllist, wait for the sign-in page in your default browser, authenticate, and wait until internet access is available.
5. Note the frontend status and time at prepare and at browser opening. The frontend now uses `network.portalPrepare`, `portalClaim` and
   `portalComplete`; the retired shell helper's journal tag/timing fields no
   longer exist. The native UI helper reports `opened`, `failed` or `uncertain`.

The private runtime ledger contains URLs and connection identifiers: do not
publish it unredacted. Test UI/daemon disappearance after prepare/claim without
replaying automatic launches; use Sign in or the bar's explicit fallback to retry.
See [launch intent policy](portal-intents.md). A quickly opened tab followed
by a visibly late login page points to hotspot redirection rather than process
startup. Live tests are manual and must not be run by automated unit tests.

## Expected sequence

- Wi-Fi activation succeeds independently of internet readiness.
- The correlated `wifi.connect` ends with `Connected`, and its result has the connectivity state `portal`, `captive_portal` and `suggest_open_portal`.
- The continuous `network.connectivity` stream reports `portal` while authentication is pending.
- After authentication, `network.connectivity` changes from `portal` to `full`; Shelllist can then present unqualified connected/internet-ready copy.

Relevant daemon records include:

- `NetworkManager connectivity check completed`, with `elapsed_ms`, state, and code;
- `collected post-activation Wi-Fi and connectivity status`, with status latency and source;
- `emitting NetworkManager connectivity transition`, with previous and current states;
- `network DNS servers do not reply; using a fallback for this connection`, with
  `probe_ms` and `reapply_ms`. A long `reapply_ms` means NetworkManager was slow
  to accept the change, not that the probe was slow;
- `portal launch prepared`, `claimed`, `completed`, `suppressed` or `refused`.
  `reason` tells an automatic launch from a manual one, and `launch_id` ties the
  steps of one launch together.

If the sequence differs, retain timestamps and state/code fields. Before sharing logs, redact SSIDs, BSSIDs, object paths, and any hotspot-specific identifiers that should remain private.
