# Canonical ownership for NixOS, Home Manager, standalone units and activation. A daemon whose
# callers come over its socket has no `bus`, and systemd starts it with the session. The one of the
# notifications has the name that every desktop program sends them to.
{
  bar-daemon = {
    role = "status";
    bus = "org.laufan.BarStatusDaemon";
    description = "Desktop status and actions";
  };
  notification-daemon = {
    role = "notifications";
    bus = "org.freedesktop.Notifications";
    description = "Desktop notifications";
  };
  power-daemon = {
    role = "power";
    description = "Desktop power and sleep policy";
  };
  compositor-daemon = {
    role = "compositor";
    bus = "org.laufan.BarCompositorDaemon";
    description = "Compositor integration and display policy";
  };
  activity-daemon = {
    role = "activity";
    description = "Agenda, locations, clocks and weather";
  };
}
