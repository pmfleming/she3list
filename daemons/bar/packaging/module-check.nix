{
  self,
  nixpkgs,
  system,
  pkgs,
}:
let
  evaluate =
    settings:
    (nixpkgs.lib.nixosSystem {
      inherit system;
      modules = [
        self.nixosModules.default
        settings
      ];
    }).config;
  session = evaluate {
    services.bar-daemon = {
      enable = true;
      displays.enable = true;
      suspend.enable = true;
      media.youtubeMetadata.enable = true;
    };
  };
  helper = evaluate { services.bar-daemon.batteryHelper.enable = true; };
  location =
    (nixpkgs.lib.nixosSystem {
      inherit system;
      modules = [
        self.nixosModules.location-timezone
        {
          services.location-timezone.enable = true;
          networking.networkmanager.enable = true;
        }
      ];
    }).config;
  # Never given up, and waited for longer each time; after a clean end never started again.
  comesBack =
    unit:
    unit.unitConfig.StartLimitIntervalSec == 0
    && unit.serviceConfig.Restart == "on-failure"
    && unit.serviceConfig.RestartSec == 2
    && unit.serviceConfig.RestartSteps == 4
    && unit.serviceConfig.RestartMaxDelaySec == 30;
  sessionServices = builtins.attrNames (import ./service-specs.nix) ++ [ "hypridle" ];
in
assert builtins.all (name: comesBack session.systemd.user.services.${name}) sessionServices;
assert builtins.elem "BAR_DAEMON_DISPLAY_CONTROL=1"
  session.systemd.user.services.compositor-daemon.serviceConfig.Environment;
assert builtins.elem "BAR_DAEMON_YOUTUBE_METADATA=1"
  session.systemd.user.services.bar-daemon.serviceConfig.Environment;
assert builtins.elem "hypr-monitor-auto.service"
  session.systemd.user.services.compositor-daemon.unitConfig.Conflicts;
assert
  session.systemd.user.services.notification-daemon.serviceConfig.BusName
  == "org.freedesktop.Notifications";
assert session.systemd.user.services.bar-daemon.conflicts == [ ];
# Their callers come over their sockets.
assert session.systemd.user.services.bar-daemon.serviceConfig.Type == "simple";
assert !(session.systemd.user.services.bar-daemon.serviceConfig ? BusName);
assert session.systemd.user.services.power-daemon.serviceConfig.Type == "simple";
assert !(session.systemd.user.services.power-daemon.serviceConfig ? BusName);
assert session.systemd.user.services.activity-daemon.serviceConfig.Type == "simple";
assert !(session.systemd.user.services.activity-daemon.serviceConfig ? BusName);
assert session.systemd.user.services.compositor-daemon.serviceConfig.Type == "simple";
assert !(session.systemd.user.services.compositor-daemon.serviceConfig ? BusName);
assert builtins.elem "BAR_DAEMON_IDLE_CONFIG=%h/.config/hypr/hypridle.conf"
  session.systemd.user.services.power-daemon.serviceConfig.Environment;
assert
  !(builtins.elem "BAR_DAEMON_NOTIFICATION_BACKEND=native" session.systemd.user.services.bar-daemon.serviceConfig.Environment);
assert session.systemd.user.services.hypridle.serviceConfig.Type == "notify";
assert !(helper.systemd.user.services ? bar-daemon);
assert !(location.systemd.user.services ? bar-daemon);
assert location.systemd.services ? location-timezone-agent;
assert location.services.geoclue2.enable;
assert !location.services.geoclue2.enableDemoAgent;
assert !(location.systemd.user.services ? geoclue-agent);
assert builtins.elem "geoclue-demo-agent" location.services.geoclue2.whitelistedAgents;
assert location.systemd.services.location-timezone-agent.serviceConfig.ProtectSystem == "strict";
assert location.systemd.services.location-timezone-agent.serviceConfig.ProtectHome;
assert location.systemd.services.location-timezone-agent.serviceConfig.PrivateNetwork;
assert
  location.systemd.services.location-timezone-agent.serviceConfig.RestrictAddressFamilies
  == [ "AF_UNIX" ];
assert location.services.geoclue2.appConfig.location-timezone.isSystem;
assert
  location.services.geoclue2.appConfig.location-timezone.users
  == [ (toString location.ids.uids.automatic-timezoned) ];
assert builtins.elem ./geoclue/provenance.patch location.services.geoclue2.package.patches;
assert builtins.elem ./geoclue/freshness.patch location.services.geoclue2.package.patches;
assert
  location.services.geoclue2.package.drvPath
  == (self.packages.${system}.locationGeoclue.override { withDemoAgent = false; }).drvPath;
assert
  (location.services.geoclue2.package.override { withDemoAgent = true; }).drvPath
  == self.packages.${system}.locationGeoclue.drvPath;
assert
  !(nixpkgs.lib.hasInfix "org.freedesktop.NetworkManager.wifi.scan" location.security.polkit.extraConfig);
assert !(builtins.elem self.packages.${system}.default location.services.dbus.packages);
pkgs.runCommand "bar-daemon-module-contract" { } ''
  runtime=${self.packages.${system}.default}
  test ! -e "$runtime/share/dbus-1/system-services"
  test ! -e "$runtime/share/dbus-1/system.d"
  test ! -e "$runtime/share/polkit-1"
  test -f "$runtime/share/dbus-1/services/org.freedesktop.Notifications.service"
  for name in Status Notification Power Activity Compositor; do
    test ! -e "$runtime/share/dbus-1/services/org.laufan.Bar''${name}Daemon.service"
  done
  for name in bar-daemon notification-daemon power-daemon compositor-daemon activity-daemon; do
    test -x "$runtime/bin/$name"
    test -f "$runtime/share/systemd/user/$name.service"
    for setting in StartLimitIntervalSec=0 Restart=on-failure RestartSec=2 RestartSteps=4 RestartMaxDelaySec=30; do
      grep -qx "$setting" "$runtime/share/systemd/user/$name.service"
    done
  done
  battery=${self.packages.${system}.batteryIntegration}
  location=${self.packages.${system}.locationIntegration}
  test -f "$battery/share/dbus-1/system-services/org.laufan.BarBatteryHelper.service"
  test -f "$battery/share/polkit-1/actions/org.laufan.bar-daemon.policy"
  test ! -e "$battery/share/dbus-1/services"
  test -f "$location/share/dbus-1/system.d/org.laufan.LocationTimezone.conf"
  test ! -e "$location/share/dbus-1/system-services"
  test ! -e "$location/share/dbus-1/services"
  touch $out
''
