# Root's three programs as they are installed: started by their sockets, in the sandbox of
# their units, and asked by real accounts. The battery is the one that the kernel plays.
{ self, pkgs }:
let
  inherit (pkgs) lib;
  worker = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
  lock = self.lib.deploymentLock { inherit pkgs; };
  # The first program that a build starts. It never ends here, so the build goes on until it is
  # stopped, and nothing is built.
  held = pkgs.writeShellScript "held" "exec ${pkgs.coreutils}/bin/sleep infinity";
  runuser = "${lib.getBin pkgs.util-linux}/bin/runuser";
in
pkgs.testers.runNixOSTest {
  name = "update-units";
  globalTimeout = 600;
  nodes.machine =
    { lib, ... }:
    {
      imports = [
        self.nixosModules.session
        (args: self.nixosModules.system (args // { updateWorker = worker; }))
      ];
      services.update-daemon = {
        enable = true;
        package = worker;
      };
      systemd.tmpfiles.rules = lock.tmpfilesRules;
      boot.kernelModules = [ "test_power" ];
      boot.extraModprobeConfig = "options test_power ac_online=off usb_online=off battery_status=discharging";
      users.users = {
        # Whose system it is: the package was built for this name.
        example-user = {
          isNormalUser = true;
          extraGroups = [ "wheel" ];
        };
        another-admin = {
          isNormalUser = true;
          extraGroups = [ "wheel" ];
        };
        guest.isNormalUser = true;
      };
      # Nothing is built or installed here. That it was begun is all there is to see.
      systemd.services."nixos-update-apply@".serviceConfig.ExecStart =
        lib.mkForce "${pkgs.coreutils}/bin/touch /run/begun-%i";
      systemd.services.nixos-update-build.serviceConfig.BindReadOnlyPaths = [ "${held}:${runuser}" ];
      systemd.timers.nixos-update-check.enable = false;
      # Root has less than three seconds for an answer, and writes each word to the disk. How busy
      # the disk of whoever runs this is, is no part of it.
      virtualisation.fileSystems."/var/lib/nixos-delayed-updates-v2" = {
        fsType = "tmpfs";
        options = [ "mode=0755" ];
      };
    };

  testScript = ''
    UNIT = "nixos-update-actions@"
    BUILD = "nixos-update-build.service"
    NOT_KNOWN = "what the computer runs on is not known, so it counts as the battery"
    KNOWN = "what the computer runs on is known again"
    TSHM = "/var/lib/nixos-delayed-updates-v2/updates-turso-v1.db-tshm"

    def ask(words, who="example-user"):
        return machine.succeed(f"runuser -u {who} -- ${worker.testSupport}/bin/update-worker-ask-root {words}").strip()

    def journal_says(text):
        return text in machine.succeed(f"journalctl --no-pager -o cat -u '{UNIT}*'")

    def build_was_started():
        """How often the unit was. Most of them end at once."""
        said = machine.succeed(f"journalctl --no-pager -o cat -u {BUILD}")
        return said.count("Starting Build the pending updates")

    def begins():
        asked = "runuser -u guest -- ${worker.testSupport}/bin/update-worker-ask-root background"
        machine.wait_until_succeeds(f"{asked} | grep -F 'state: Begun'", timeout=30)

    machine.wait_for_unit("sockets.target")
    machine.wait_for_unit("multi-user.target")
    machine.succeed("ln -sfn $(readlink -f /run/current-system) /nix/var/nix/profiles/system")
    machine.fail("systemd-ac-power")
    # Here nothing starts it before somebody asks it, and then it has one second for an answer.
    machine.succeed("systemctl start upower.service")
    plan = machine.succeed("${worker.testSupport}/bin/update-worker-ask-root prepare ${worker.testConfig}").strip().splitlines()[-1]
    begun = f"/run/begun-{plan}"

    with subtest("Who has not chosen the battery is warned"):
        t.assertIn("NotOnMains { power: Battery }", ask(f"press {plan}"))
        machine.fail(f"test -e {begun}")

    with subtest("The policy unit writes the choice and the reader's unit reads it"):
        t.assertIn("on_battery: true", ask("builds off on"))
        t.assertIn("on_battery: true", ask("builds", "guest"))
        machine.succeed(f"test -e {TSHM}")

    with subtest("The action unit reads the choice in its sandbox"):
        for name, value in [("ProtectSystem", "strict"), ("ReadWritePaths", f"-{TSHM}")]:
            shown = machine.succeed(f"systemctl show -P {name} '{UNIT}1.service'").strip()
            t.assertEqual(shown, value)
        t.assertEqual(ask(f"press {plan}"), "Ok(())")
        machine.wait_for_file(begun)
        machine.succeed(f"rm {begun}")
        t.assertFalse(journal_says("cannot be read"))

    with subtest("Without the one file the choice is not known, and the journal says so"):
        drop_in = f"/run/systemd/system/{UNIT}.service.d"
        machine.succeed(
            f"mkdir -p {drop_in}",
            f"printf '[Service]\\nReadWritePaths=\\n' > {drop_in}/without.conf",
            "systemctl daemon-reload",
        )
        t.assertIn("NotOnMains { power: Battery }", ask(f"press {plan}"))
        machine.fail(f"test -e {begun}")
        t.assertTrue(journal_says("whether to build on battery cannot be read"))
        t.assertEqual(ask(f"press-warned {plan}"), "Ok(())")
        machine.wait_for_file(begun)
        machine.succeed(f"rm -r {begun} {drop_in}", "systemctl daemon-reload")
        t.assertEqual(ask(f"press {plan}"), "Ok(())")
        machine.wait_for_file(begun)
        machine.succeed(f"rm {begun}")

    with subtest("Another account begins nothing and decides nothing"):
        t.assertIn("NotYours", ask(f"press-warned {plan}", "another-admin"))
        t.assertIn("NotYours", ask("builds off off", "another-admin"))
        for words in [f"press-warned {plan}", "builds off off"]:
            machine.fail(f"runuser -u guest -- ${worker.testSupport}/bin/update-worker-ask-root {words}")
        t.assertIn("NotYours", ask("policy", "another-admin"))
        t.assertIn("on_battery: true", ask("builds", "guest"))
        machine.fail(f"test -e {begun}")

    with subtest("Where UPower does not answer, mains power counts as the battery"):
        t.assertIn("on_battery: false", ask("builds off off"))
        machine.succeed("echo on > /sys/module/test_power/parameters/ac_online")
        machine.wait_until_succeeds("systemd-ac-power", timeout=30)
        t.assertEqual(ask(f"press {plan}"), "Ok(())")
        machine.wait_for_file(begun)
        gone = "/run/systemd/system/upower.service.d"
        machine.succeed(
            f"rm {begun}",
            f"mkdir -p {gone}",
            f"printf '[Service]\\nExecStart=\\nExecStart=${pkgs.coreutils}/bin/false\\n' > {gone}/gone.conf",
            "systemctl daemon-reload",
            "systemctl stop upower.service",
        )
        t.assertFalse(journal_says(NOT_KNOWN))
        started = build_was_started()
        t.assertIn("NotOnMains { power: Unknown }", ask(f"press {plan}"))
        machine.fail(f"test -e {begun}")
        t.assertTrue(journal_says(NOT_KNOWN))
        t.assertEqual(ask(f"press-warned {plan}"), "Ok(())")
        machine.wait_for_file(begun)
        machine.succeed(f"rm {begun}")
        # Each of the two has made systemd try to start UPower, and that is no reason to build.
        t.assertIn("Failed to start Daemon for power management", machine.succeed("journalctl -o cat -u upower.service"))
        t.assertEqual(build_was_started(), started)

    with subtest("A build in the background waits for UPower and begins when it answers"):
        t.assertIn("in_background: true", ask("builds on off"))
        machine.wait_until_succeeds(f"journalctl -o cat -u {BUILD} | grep -F '{NOT_KNOWN}'", timeout=30)
        t.assertEqual(ask("background"), "Ok(None)")
        machine.succeed(
            f"rm -r {gone}",
            "systemctl daemon-reload",
            "systemctl reset-failed upower.service",
            "systemctl start upower.service",
        )
        machine.wait_until_succeeds(f"journalctl -o cat -u {BUILD} | grep -F '{KNOWN}'", timeout=30)
        t.assertEqual(machine.succeed(f"journalctl -o cat -u {BUILD} | grep -cF '{NOT_KNOWN}'").strip(), "1")

    with subtest("Who turns it off while it builds is warned first, and then the build is stopped"):
        begins()
        t.assertIn("NotYours", ask("builds-warned off off", "another-admin"))
        t.assertIn("BuildRuns", ask("builds off off"))
        t.assertIn("in_background: true", ask("builds", "guest"))
        machine.succeed(f"systemctl show -P ActiveState {BUILD} | grep -x activating")
        t.assertIn("stops: true", ask("builds-warned off off"))
        machine.wait_until_succeeds(f"systemctl show -P ActiveState {BUILD} | grep -x inactive", timeout=30)
        t.assertEqual(machine.succeed(f"systemctl show -P Result {BUILD}").strip(), "success")
        t.assertIn("state: Stopped", ask("background"))
        t.assertIn("in_background: false", ask("builds", "guest"))

    with subtest("It begins again when it is turned on, and without a build it is off at once"):
        machine.succeed(f"systemctl start {BUILD}")
        t.assertIn("state: Stopped", ask("background"))
        t.assertIn("in_background: true", ask("builds on off"))
        begins()
        t.assertIn("stops: true", ask("builds-warned off off"))
        machine.wait_until_succeeds(f"systemctl show -P ActiveState {BUILD} | grep -x inactive", timeout=30)
        t.assertIn("stops: false", ask("builds off off"))

    with subtest("UPower that has started makes the computer look again"):
        started = build_was_started()
        machine.succeed("systemctl restart upower.service")
        machine.wait_until_succeeds(f"test $(journalctl --no-pager -o cat -u {BUILD} | grep -c 'Starting Build the pending updates') -gt {started}", timeout=30)
  '';
}
