# Canonical ownership for NixOS, Home Manager, standalone units and activation. A daemon whose
# callers come over its socket has no `bus`, and systemd starts it with the session.
{
  bar-daemon = {
    role = "status";
    bus = "org.laufan.BarStatusDaemon";
    description = "Desktop status and actions";
    aliases = [ ];
  };
  notification-daemon = {
    role = "notifications";
    bus = "org.laufan.BarNotificationDaemon";
    description = "Desktop notifications";
    aliases = [ "org.freedesktop.Notifications" ];
  };
  power-daemon = {
    role = "power";
    description = "Desktop power and sleep policy";
    aliases = [ ];
  };
  compositor-daemon = {
    role = "compositor";
    bus = "org.laufan.BarCompositorDaemon";
    description = "Compositor integration and display policy";
    aliases = [ ];
  };
  activity-daemon = {
    role = "activity";
    bus = "org.laufan.BarActivityDaemon";
    description = "Agenda, locations, clocks and weather";
    aliases = [ "org.laufan.BarDaemon" ];
  };
}
