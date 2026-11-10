# Manual rebuild orchestration is update-owned; the host supplies machine paths.
{ pkgs, worker, deploymentLockHelper, configDirectory }:
let
  report = pkgs.writeText "rebuild-report.py" (builtins.replaceStrings
    [ "@LEDGER_HELPER@" ] [ "${worker}/bin/update-ledger" ]
    (builtins.readFile ../scripts/rebuild-report.py));
in pkgs.writeShellApplication {
  name = "rebuild";
  runtimeInputs = with pkgs; [ coreutils findutils git jq nix nixos-rebuild nix-output-monitor python3 util-linux ];
  text = builtins.replaceStrings
    [ "@DEPLOYMENT_LOCK_HELPER@" "@CONFIG_DIRECTORY@" "@SOURCE_STATE_HELPER@" "@REPORT_HELPER@" "@APPROVAL_HELPER@" ]
    [ "${deploymentLockHelper}" configDirectory "${worker}/bin/update-worker" "${report}" "${worker}/bin/delayed-nixos-update" ]
    (builtins.readFile ../scripts/rebuild.sh);
}
