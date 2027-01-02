# What the daemon takes for the end of a session, said by the real systemd: it cleans when the
# person logs out or the machine is turned off, and not when somebody stops or restarts it.
{ self, pkgs }:
pkgs.testers.runNixOSTest {
  name = "storage-session-end";
  globalTimeout = 300;
  nodes.machine = {
    imports = [ self.nixosModules.default ];
    users.users.owner = {
      isNormalUser = true;
      uid = 1000;
      password = "";
    };
    services.getty.autologinUser = "owner";
    services.storage-daemon = {
      enable = true;
      package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      user = "owner";
      workspaceRoots = [ "/home/owner/Projects" ];
    };
    # What a compositor does for the session: a target that the session's own one is bound to.
    systemd.user.targets.desktop = {
      bindsTo = [ "graphical-session.target" ];
      before = [ "graphical-session.target" ];
      unitConfig.PropagatesStopTo = "graphical-session.target";
    };
    programs.bash.loginShellInit = ''
      [ "$(id -u)" = 1000 ] && systemctl --user start desktop.target
    '';
  };
  testScript = ''
    import json, shlex

    state = "/home/owner/.local/state/she3list-storage"
    as_owner = "systemctl --user --machine=owner@ "

    def kept(name):
        code, text = machine.execute(f"cat {state}/{name}.json")
        return json.loads(text)["is"] if code == 0 else None

    def runs():
        return [(run["id"], run["trigger"]) for run in kept("history") or []]

    def started():
        machine.wait_until_succeeds("test -S /run/user/1000/storage-daemon.sock", timeout=60)
        machine.wait_until_succeeds(as_owner + "is-active storage-daemon.service", timeout=60)

    def stopped():
        machine.wait_until_fails("pgrep -x .storage-daemon", timeout=60)

    def cleaned(before):
        now = runs()
        assert now and now[0][1] == "Shutdown" and now != before, f"{before} {now}"
        return now

    # Something is known, and a person has switched the last cleanup on.
    started()
    machine.succeed("su owner -c 'XDG_RUNTIME_DIR=/run/user/1000 storage-daemon scan'")
    machine.succeed(as_owner + "stop storage-daemon.service")
    policy = kept("snapshot")["policy"] | {"shutdown_enabled": True}
    armed = {"format": 3, "is": {"generation": 1, "policy": policy}}
    # To the letter as the daemon writes it. Anything else would switch it off.
    armed = json.dumps(armed, separators=(",", ":"))
    machine.succeed(f"printf %s {shlex.quote(armed)} > {state}/policy.json")
    machine.succeed(f"chmod 600 {state}/policy.json; chown owner {state}/policy.json")

    for by_hand in ["stop", "restart", "kill --signal=TERM"]:
        machine.succeed(as_owner + "start storage-daemon.service")
        started()
        machine.succeed(as_owner + by_hand + " storage-daemon.service")
        if by_hand == "restart":
            started()
            machine.succeed(as_owner + "stop storage-daemon.service")
        stopped()
        assert runs() == [], f"{by_hand}: {runs()}"
        assert not kept("policy") is None and kept("policy")["policy"] == policy

    # The compositor goes, the person's whole systemd goes, the machine is turned off.
    machine.succeed(as_owner + "start storage-daemon.service")
    started()
    machine.succeed(as_owner + "stop desktop.target")
    stopped()
    last = cleaned([])
    machine.succeed(as_owner + "start desktop.target")
    started()
    machine.succeed("systemctl stop user@1000.service")
    stopped()
    last = cleaned(last)
    machine.shutdown()
    machine.start()
    started()
    machine.shutdown()
    machine.start()
    machine.wait_for_unit("multi-user.target")
    cleaned(last)
  '';
}
