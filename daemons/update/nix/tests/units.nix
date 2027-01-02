# Root's three programs as they are installed: started by their sockets, in the sandbox of
# their units, and asked by real accounts. The battery is the one that the kernel plays.
{ self, pkgs }:
let
  worker = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
  lock = self.lib.deploymentLock { inherit pkgs; };
in
pkgs.testers.runNixOSTest {
  name = "update-units";
  globalTimeout = 600;
  nodes.machine =
    { config, lib, ... }:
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
      systemd.timers.nixos-update-check.enable = false;
    };

  testScript = ''
    UNIT = "nixos-update-actions@"
    TSHM = "/var/lib/nixos-delayed-updates-v2/updates-turso-v1.db-tshm"

    def ask(words, who="example-user"):
        return machine.succeed(f"runuser -u {who} -- ${worker.testSupport}/bin/update-worker-ask-root {words}").strip()

    def journal_says(text):
        return text in machine.succeed(f"journalctl --no-pager -o cat -u '{UNIT}*'")

    machine.wait_for_unit("sockets.target")
    machine.wait_for_unit("multi-user.target")
    machine.succeed("ln -sfn $(readlink -f /run/current-system) /nix/var/nix/profiles/system")
    machine.fail("systemd-ac-power")
    plan = machine.succeed("${worker.testSupport}/bin/update-worker-ask-root prepare ${worker.testConfig}").strip().splitlines()[-1]
    begun = f"/run/begun-{plan}"

    with subtest("Who has not chosen the battery is warned"):
        t.assertIn("NotOnMains { power: Battery }", ask(f"press {plan}"))
        machine.fail(f"test -e {begun}")

    with subtest("The policy unit writes the choice and the reader's unit reads it"):
        t.assertIn("on_battery: true", ask("on-battery yes"))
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
        t.assertIn("NotYours", ask("on-battery no", "another-admin"))
        for words in [f"press-warned {plan}", "on-battery no"]:
            machine.fail(f"runuser -u guest -- ${worker.testSupport}/bin/update-worker-ask-root {words}")
        t.assertIn("on_battery: true", ask("builds", "guest"))
        machine.fail(f"test -e {begun}")
  '';
}
