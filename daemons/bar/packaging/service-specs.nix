# Canonical ownership for NixOS, Home Manager, standalone units and activation. The callers of these
# daemons come over their sockets, and systemd starts them with the session. Only the one of the
# notifications has a `bus`: the name that every desktop program sends them to.
{
  bar-daemon = {
    role = "status";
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
    description = "Compositor integration and display policy";
  };
  activity-daemon = {
    role = "activity";
    description = "Agenda, locations, clocks and weather";
  };
}
