{
  self,
  nixpkgs,
  pkgs,
  system,
}:
let
  host =
    (nixpkgs.lib.nixosSystem {
      inherit system;
      modules = [
        self.nixosModules.default
        {
          users.users.owner = {
            isNormalUser = true;
            home = "/home/owner";
          };
          services.storage-daemon = {
            enable = true;
            package = pkgs.emptyDirectory;
            user = "owner";
            workspaceRoots = [ "/home/owner/Projects" ];
          };
        }
      ];
    }).config;
  inherit (host) environment systemd;
  daemon = systemd.user.services.storage-daemon;
  ofStorage = nixpkgs.lib.filterAttrs (name: _: nixpkgs.lib.hasPrefix "storage-" name);
  names = units: builtins.attrNames (ofStorage units);
  retired = map (name: systemd.services.${name}) [
    "storage-shutdown"
    "build-cache-trim"
  ];
  configuration = builtins.fromJSON environment.etc."storage-daemon.json".text;
in
# With the session, and it comes back after an error.
assert daemon.wantedBy == [ "graphical-session.target" ];
assert daemon.partOf == [ "graphical-session.target" ];
assert daemon.unitConfig.ConditionUser == "owner";
assert daemon.unitConfig.StartLimitIntervalSec == 0;
assert daemon.serviceConfig.Restart == "on-failure";
assert daemon.serviceConfig.RestartSec == 2;
assert daemon.serviceConfig.RestartSteps == 4;
assert daemon.serviceConfig.RestartMaxDelaySec == 30;
# It hears when the daemon has run well for a minute, and waits for 2 seconds again.
assert daemon.serviceConfig.NotifyAccess == "main";
assert !(daemon.serviceConfig ? BusName);
# No switch stops it, perhaps in the middle of a cleanup.
assert !daemon.restartIfChanged && !daemon.stopIfChanged;
assert nixpkgs.lib.hasInfix "X-RestartIfChanged=false" (
  host.systemd.user.units."storage-daemon.service".text
);
# Long enough for the 45 seconds of the cleanup at the end.
assert daemon.serviceConfig.TimeoutStopSec == "60s";
assert configuration.home == "/home/owner";
# The filters of these take away what a removal needs to be safe: openat2, statx, renameat2.
assert daemon.serviceConfig.NoNewPrivileges;
assert builtins.all (name: !(daemon.serviceConfig ? ${name})) [
  "RestrictSUIDSGID"
  "RestrictFileSystems"
  "SystemCallFilter"
  "SystemCallArchitectures"
];
# Nobody else measures or cleans, and what an older version has armed is disarmed.
assert names systemd.services == [ "storage-shutdown" ];
assert names systemd.timers == [ ];
assert builtins.all (
  unit:
  !(unit.serviceConfig ? ExecStop)
  && unit.wantedBy == [ ]
  && !unit.restartIfChanged
  && !unit.stopIfChanged
  && unit.unitConfig.StopWhenUnneeded
) retired;
pkgs.runCommand "storage-daemon-module-contract" { } "touch $out"
