{
  self,
  pkgs,
  target,
  backend,
  nmPackage,
  testCaller,
}:
let
  package = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
  secureMirroring = backend == "iwd" && target != "minimum";
in
pkgs.testers.runNixOSTest {
  name = "nm-compat-${target}-${backend}";
  globalTimeout = 420;
  nodes.machine = { lib, ... }: {
    imports = [ self.nixosModules.default ];
    services.nm-cast-policy.enable = true;
    networking.nftables.enable = true;
    networking.networkmanager = {
      enable = true;
      package = nmPackage;
      unmanaged = [ "interface-name:wlan1" ];
      wifi.backend = backend;
      # The minimum adapter target is not a recommended unpatched deployment.
      # Disable the known-unsafe NM mirror writer there; IWD retains its own state.
      settings.main.iwd-config-path = if secureMirroring then "/var/lib/iwd" else "";
    };
    networking.wireless.enable = lib.mkOverride 0 (backend == "wpa_supplicant");
    networking.wireless.iwd.settings.General.EnableNetworkConfiguration = false;
    systemd.services.iwd.serviceConfig.ExecStart = lib.mkIf (backend == "iwd") (
      lib.mkForce [
        ""
        "${pkgs.iwd}/libexec/iwd --interfaces wlan0"
      ]
    );
    boot.kernelModules = [ "mac80211_hwsim" ];
    environment.systemPackages = [
      package
      pkgs.hostapd
      pkgs.iw
      pkgs.nftables
      pkgs.python3
      testCaller
    ];
    environment.etc."nm-test/secret-recovery.py".source = ./secret-recovery.py;
    environment.etc."nm-test/hostapd.conf".text = ''
      interface=wlan1
      driver=nl80211
      ssid=CAFE
      hw_mode=g
      channel=1
      wpa=2
      wpa_key_mgmt=WPA-PSK
      wpa_passphrase=ABCD1234
      rsn_pairwise=CCMP
    '';
    systemd.tmpfiles.rules = [ "d /var/lib/iwd 0700 root root -" ];
    systemd.services.compat-test-ap.serviceConfig.ExecStart =
      "${pkgs.hostapd}/bin/hostapd /etc/nm-test/hostapd.conf";
    systemd.services.compat-test-daemon = {
      wantedBy = [ "multi-user.target" ];
      after = [ "NetworkManager.service" ];
      environment = {
        XDG_RUNTIME_DIR = "/run/nm-compat-test";
        USER = "root";
        LOGNAME = "root";
      };
      serviceConfig = {
        ExecStart = "${package}/bin/nm-daemon daemon";
        RuntimeDirectory = "nm-compat-test";
        RuntimeDirectoryMode = "0700";
        Restart = "on-failure";
      };
    };
  };
  testScript = ''
    import shlex

    start_all()
    machine.wait_for_unit("NetworkManager.service")
    machine.succeed("NetworkManager --print-config | grep -Fx 'connection.mdns=0'")
    machine.wait_for_unit("compat-test-daemon.service")
    assert machine.succeed("stat -c '%u:%a' /run/nm-compat-test").strip() == "0:700"
    # The socket is there before the daemon serves, so only an answer says that it does.
    ask = "XDG_RUNTIME_DIR=/run/nm-compat-test nm-test-caller "
    machine.wait_until_succeeds(ask + "registered")
    machine.wait_until_succeeds("test -e /sys/class/net/wlan1/phy80211")
    machine.succeed("nmcli radio wifi on; nmcli device set wlan0 managed yes; systemctl start compat-test-ap")
    # Avoid competing nmcli rescans during backend startup. A timed-out initial
    # backend scan may be retried once; the gate still requires strict success.
    for attempt in range(2):
        code, output = machine.execute("nm-daemon --direct wifi scan --ifname wlan0 --strict --timeout 30 2>&1", timeout=40)
        if code == 0:
            break
        assert "It took too long." in output, output
    else:
        raise AssertionError("strict startup scan never completed: " + output)
    machine.wait_until_succeeds("nmcli -t -f SSID device wifi list ifname wlan0 --rescan no | grep -qx CAFE", timeout=30)

    registered = ask + "registered | grep -q registered=true"
    machine.wait_until_succeeds(registered)
    daemon_pid = machine.succeed("systemctl show -p MainPID --value compat-test-daemon").strip()

    if ${if secureMirroring then "True" else "False"}:
        # No matching AP exists: only NM, not a successful IWD activation, can
        # have created this new file. A later IWD rewrite cannot mask bad modes.
        machine.succeed("nmcli connection add type wifi con-name mirror-only ssid MirrorOnly connection.autoconnect no wifi-sec.key-mgmt wpa-psk wifi-sec.psk TEST1234")
        machine.wait_until_succeeds("test -f /var/lib/iwd/MirrorOnly.psk")
        assert machine.succeed("stat -c '%u:%a' /var/lib/iwd/MirrorOnly.psk").strip() == "0:600"
        machine.succeed("nmcli connection delete mirror-only")

    dns4 = ["192.0.2.53"]
    dns6 = ["2001:db8:1::53", "2001:db8:1::54"]

    def check_dns(expected6):
        # Real NM IP6Config exposes Nameservers (aay), not NameserverData.
        # Check the direct adapter AND the running daemon's status cache.
        lines = ["Device: wlan0", "IPv4 DNS: " + ", ".join(dns4)]
        direct = "nm-daemon --direct wifi status"
        for line in lines + ["IPv6 DNS: " + ", ".join(expected6)] * bool(expected6):
            machine.wait_until_succeeds(direct + " | grep -Fx " + shlex.quote(line), timeout=15)
        if not expected6:
            machine.wait_until_fails(direct + " | grep -q '^IPv6 DNS:'", timeout=15)
        line = "ok active=true ip4=" + ",".join(dns4) + " ip6=" + ",".join(expected6)
        machine.wait_until_succeeds(ask + "dns | grep -Fx " + shlex.quote(line), timeout=15)
        # Independently verify the effective backend data, not just our output.
        # nmcli -g uses tabular output: arrays are joined by " | ", not newlines.
        effective4 = machine.succeed("nmcli --escape no -g IP4.DNS device show wlan0").strip()
        effective6 = machine.succeed("nmcli --escape no -g IP6.DNS device show wlan0").strip()
        assert effective4 == " | ".join(dns4), (effective4, dns4)
        assert effective6 == " | ".join(expected6), (effective6, expected6)

    # To the network CAFE, with the addresses and the DNS of above.
    machine.succeed(ask + "connect personal", timeout=90)
    machine.succeed("nmcli -g GENERAL.STATE device show wlan0 | grep -q '^100 '")
    check_dns(dns6)
    profile = machine.succeed("nmcli -g GENERAL.CON-PATH connection show compatibility-test").strip()
    shared = machine.succeed("nm-daemon --direct wifi profile share " + profile)
    assert "QR text: WIFI:T:WPA;S:CAFE;P:ABCD1234;;" in shared.splitlines(), shared
    machine.succeed(ask + "priority " + profile + " -7")
    assert machine.succeed("nmcli -g connection.autoconnect-priority connection show compatibility-test").strip() == "-7"
    diagnosis = machine.succeed("nm-daemon --direct debug diagnose")
    versions = "running NetworkManager: ${nmPackage.version}; installed nmcli: ${nmPackage.version}"
    assert versions in diagnosis, diagnosis
    assert "version warning:" not in diagnosis, diagnosis
    machine.succeed("nm-daemon --direct hotspot capabilities")

    machine.wait_until_succeeds("nft list set inet nm_cast_policy wifi | grep -q wlan0")
    machine.fail("nft list set inet nm_cast_policy enabled | grep -q wlan0")
    machine.succeed("nm-daemon --direct wifi profile casting " + profile + " true")
    machine.succeed("nft list set inet nm_cast_policy enabled | grep -q wlan0")
    machine.wait_until_succeeds("resolvectl status wlan0 | grep -q 'mDNS=resolve'")
    machine.succeed("systemctl stop NetworkManager")
    machine.sleep(3)
    machine.fail("systemctl is-active --quiet NetworkManager")
    machine.fail("nft list set inet nm_cast_policy enabled | grep -q wlan0")
    machine.succeed(ask + "registered | grep -q registered=false")
    machine.succeed("systemctl start NetworkManager")
    machine.wait_until_succeeds(registered)
    assert machine.succeed("systemctl show -p MainPID --value compat-test-daemon").strip() == daemon_pid
    machine.succeed("nmcli --wait 30 connection up compatibility-test")
    check_dns(dns6)
    profile = machine.succeed("nmcli -g GENERAL.CON-PATH connection show compatibility-test").strip()
    machine.succeed("nm-daemon --direct wifi profile casting " + profile + " false")
    machine.fail("nft list set inet nm_cast_policy enabled | grep -q wlan0")
    # Clearing DNS must invalidate both live status paths without disconnecting
    # Wi-Fi or resurrecting stale IPv6 servers. IPv4 DNS must remain intact.
    machine.succeed('nmcli connection modify compatibility-test ipv6.dns ""')
    machine.succeed("nmcli device reapply wlan0")
    check_dns([])
    if "${backend}" == "wpa_supplicant":
        # Pending generic activation interruption, fresh prompt and deactivation.
        # IWD retains its own known-network secrets: do not pretend this fixture
        # certifies IWD's independent prompting/storage behavior.
        machine.succeed("XDG_RUNTIME_DIR=/run/nm-compat-test python3 /etc/nm-test/secret-recovery.py", timeout=180)
        assert machine.succeed("systemctl show -p MainPID --value compat-test-daemon").strip() == daemon_pid
    machine.succeed("nmcli connection delete compatibility-test")
    machine.fail("nm-daemon --direct wifi profile share " + profile)
  '';
}
