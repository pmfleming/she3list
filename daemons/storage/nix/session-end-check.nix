# The daemon in its real unit: what it removes when a person asks for it, and what it takes for
# the end of a session, said by the real systemd. It cleans when the person logs out or the
# machine is turned off, and not when somebody stops, restarts or kills it.
{ self, pkgs }:
let
  package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
in
pkgs.testers.runNixOSTest {
  name = "storage-session-end";
  # Only for what hangs: how long it takes is the affair of the machine that runs it.
  globalTimeout = 1800;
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
      inherit package;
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

    client = "${package.testSupport}/bin/storage-clean"

    state = "/home/owner/.local/state/she3list-storage"
    as_owner = "systemctl --user --machine=owner@ "

    def kept(name):
        code, text = machine.execute(f"cat {state}/{name}.json")
        return json.loads(text)["is"] if code == 0 else None

    def runs():
        return [(run["id"], run["trigger"]) for run in kept("history") or []]

    def started():
        machine.wait_until_succeeds("test -S /run/user/1000/storage-daemon.sock", timeout=300)
        machine.wait_until_succeeds(as_owner + "is-active storage-daemon.service", timeout=300)

    def stopped():
        machine.wait_until_fails("pgrep -x .storage-daemon", timeout=300)

    def owner(command):
        return machine.succeed(f"su owner -c {shlex.quote('XDG_RUNTIME_DIR=/run/user/1000 ' + command)}")

    # A project with a cache that nobody has used for 40 days, as this machine counts them.
    def cold_cache(name):
        project = f"/home/owner/Projects/{name}"
        owner(f"true; mkdir -p {project}/node_modules/pkg/lib {project}/node_modules/other")
        for file in ["package.json", "package-lock.json"]:
            owner(f"true; echo '{{}}' > {project}/{file}")
        for file in ["pkg/a.js", "pkg/lib/b.js", "other/c.js"]:
            owner(f"true; echo text > {project}/node_modules/{file}")
        machine.succeed("date --set='+40 days'")
        return project + "/node_modules"

    def files(cache):
        return int(machine.succeed(f"find {cache} -type f | wc -l"))

    # Nothing that it should have done went wrong, and nothing of it is left on its way.
    def no_error():
        log = machine.succeed("journalctl --no-pager _UID=1000 | grep storage-daemon || true")
        assert "ERROR" not in log and "not implemented" not in log, log
        assert machine.succeed(f"ls {state}/removals") == ""

    def cleaned(before, cache):
        now = kept("history")
        last = now[0]
        assert last["trigger"] == "Shutdown" and last["id"] not in str(before), f"{before} {now}"
        assert last["error"] is None and last["details"] == [], f"{last}"
        assert (last["removed"], last["skipped"], files(cache)) == (3, 0, 0), f"{last}"
        no_error()
        return now

    # A person asks for a cleanup, and all of it happens in the limits of the unit.
    started()
    cache = cold_cache("by-hand")
    print(owner(client))
    run = kept("history")[0]
    assert (run["trigger"], run["error"], run["details"]) == ("Manual", None, []), f"{run}"
    assert (run["removed"], run["skipped"], files(cache)) == (3, 0, 0), f"{run}"
    no_error()
    by_hand_only = runs()

    # Something is known, and a person has switched the last cleanup on.
    cache = cold_cache("end-of-the-desktop")
    owner("storage-daemon scan")
    machine.succeed(as_owner + "stop storage-daemon.service")
    policy = kept("snapshot")["policy"] | {"shutdown_enabled": True}
    armed = {"format": 3, "is": {"generation": 1, "policy": policy}}
    # To the letter as the daemon writes it. Anything else would switch it off.
    armed = json.dumps(armed, separators=(",", ":"))
    machine.succeed(f"printf %s {shlex.quote(armed)} > {state}/policy.json")
    machine.succeed(f"chmod 600 {state}/policy.json; chown owner {state}/policy.json")

    for by_hand in ["stop", "restart", "kill --signal=TERM", "kill --signal=KILL"]:
        machine.succeed(as_owner + "start storage-daemon.service")
        started()
        machine.succeed(as_owner + by_hand + " storage-daemon.service")
        if by_hand == "restart" or "KILL" in by_hand:
            # After a kill the unit brings it back.
            machine.sleep(3)
            started()
            machine.succeed(as_owner + "stop storage-daemon.service")
        stopped()
        assert runs() == by_hand_only, f"{by_hand}: {runs()}"
        assert files(cache) == 3, by_hand
        assert not kept("policy") is None and kept("policy")["policy"] == policy
        no_error()

    # The compositor goes, the person's whole systemd goes, the machine is turned off.
    machine.succeed(as_owner + "start storage-daemon.service")
    started()
    machine.succeed(as_owner + "stop desktop.target")
    stopped()
    last = cleaned([], cache)
    machine.succeed(as_owner + "start desktop.target")
    started()
    cache = cold_cache("end-of-the-person")
    owner("storage-daemon scan")
    machine.succeed("systemctl stop user@1000.service")
    stopped()
    last = cleaned(last, cache)
    machine.shutdown()
    machine.start()
    started()
    cache = cold_cache("end-of-the-machine")
    owner("storage-daemon scan")
    machine.shutdown()
    machine.start()
    started()
    cleaned(last, cache)

    # A full disk is when a person asks for a cleanup: first one without a block left for the
    # owner, then one without a file.
    full = "/home/owner/full"

    def given_up():
        log = machine.succeed("journalctl --no-pager _UID=1000 | grep 'kept for that are given up' || true")
        print(log)
        return len(log.splitlines())

    def fill_blocks():
        for size in ["1M", "4k"]:
            owner(f"true; dd if=/dev/zero bs={size} status=none >> {full}/blocks || true")

    def fill_files():
        owner(f"true; cd {full}; seq 1 200000 | xargs touch 2>/dev/null || true")

    for way, fill in [("blocks", fill_blocks), ("files", fill_files)]:
        cache = cold_cache("on-a-disk-full-of-" + way)
        owner("storage-daemon scan")
        owner(f"true; mkdir {full}")
        before = given_up()
        fill()
        machine.fail(f"su owner -c 'mkdir {full}/more && echo no room > {full}/more/text'")
        print(machine.succeed("df /home/owner; df -i /home/owner"))
        said = owner(client + " --as-measured")
        print(said)
        assert "removed: 3, skipped: 0" in said, said
        # Without a file there is room for what is known of it as soon as some have gone.
        through = "The cleanup went through, but only" in said
        assert through or (way == "files" and said.endswith("None\n")), said
        # And then the run is in the history. It is not when the state says so.
        assert through or "History not saved" not in said, said
        assert "only its record and" not in said or "History not saved" in said, said
        assert files(cache) == 0
        assert machine.succeed(f"ls {state}/removals") == ""
        assert given_up() > before, "it had room without that"
        machine.succeed(f"rm -r {full}")
  '';
}
