{
  pkgs,
  # Workspace source builder, Rust toolchain and lockfile from the root flake.
  workspace,
  rustPlatform,
  lockFile,
  hostName,
  username,
  manualInputs,
  localBuildHelper,
  localBuildTestHelper ? localBuildHelper,
  piExtensions,
  fallbacks,
  deploymentLockFile ? "/run/lock/nixos-deployment/lock",
  notificationOwner ? "desktop",
  packageRegistry ? { architecture = pkgs.stdenv.hostPlatform.system; sources = { }; packages = [ ]; },
}:
let
  inherit (pkgs) lib;
  # Select these packages only: `--workspace` would merge in features that other
  # daemons request.
  packageFlags = lib.concatMap (name: [ "-p" name ]) [
    "update-worker"
    "shelllist-update-session"
    "shelllist-update-status"
    "shelllist-update-store"
  ];
  runtimeInputs = with pkgs; [
    coreutils
    git
    libnotify
    nix
    systemd
    util-linux
  ];
  configuration = pkgs.writeText "update-worker-config.json" (
    builtins.toJSON {
      flake_directory = "/etc/nixos";
      package_registry = packageRegistry;
      state_directory = "/var/lib/nixos-delayed-updates-v2";
      ai_state_directory = "/var/lib/nixos-ai-tools";
      inherit username;
      host_name = hostName;
      runtime_path = lib.makeBinPath runtimeInputs;
      manual_inputs = manualInputs;
      local_build_helper = toString localBuildHelper;
      vendor = {
        nixpkgs = "${pkgs.path}";
        recipe = "${./nix/vendor-package.nix}";
        extensions = "${piExtensions}";
        ca_bundle = "${pkgs.cacert}/etc/ssl/certs/ca-bundle.crt";
        bootstrap = {
          claude = "/run/current-system/sw/bin/claude";
          codex = "/etc/profiles/per-user/${username}/bin/codex";
          antigravity = "/etc/profiles/per-user/${username}/bin/agy";
          pi = "/run/current-system/sw/bin/pi";
          t3 = "/run/current-system/sw/bin/t3";
        };
      };
      deployment_lock = deploymentLockFile;
      active_system = "/run/current-system";
      booted_system = "/run/booted-system";
      system_profile = "/nix/var/nix/profiles/system";
      delay_seconds = 3 * 24 * 60 * 60;
      check_seconds = 24 * 60 * 60;
      stale_seconds = 26 * 60 * 60;
      notify_interval = 6 * 60 * 60;
      notification_owner = notificationOwner;
    }
  );
  worker = rustPlatform.buildRustPackage {
    pname = "update-worker";
    version = "0.3.0";
    outputs = [
      "out"
      "testSupport"
    ];
    src = workspace.source {
      members = [
        # The notifications that the session sends.
        "api/bar"
        "api/update"
        "daemons/update"
      ];
      files = lib.fileset.unions [
        ../../api/bar
        ./Cargo.toml
        ./build.rs
        ./crates
        ./src
        ./tests
        ./scripts
        # Embedded by the session action and timer contract tests.
        ./nix/session-module.nix
        ./nix/system-updates.nix
        ./nix/tool-updates.nix
        ../../api/update
        # The bus that the tests of the session daemon start for themselves.
        ../app/tests/support/private_bus.rs
      ];
    };
    cargoLock = { inherit lockFile; };
    cargoBuildFlags = packageFlags;
    cargoTestFlags = packageFlags;
    nativeBuildInputs = [ pkgs.llvmPackages.libclang ];
    LIBCLANG_PATH = "${pkgs.llvmPackages.libclang.lib}/lib";
    BINDGEN_EXTRA_CLANG_ARGS = "-isystem ${pkgs.stdenv.cc.libc.dev}/include";
    UPDATE_WORKER_CONFIG_FILE = configuration;
    nativeCheckInputs = with pkgs; [
      git
      util-linux
      dbus
      python3
      jq
      gawk
    ];
    doCheck = true;
    preCheck = ''
      export UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER=${localBuildTestHelper}
    '';
    postCheck = ''
      fixture=$(find target -type f -path '*/release/examples/test-effects' -print -quit)
      test -n "$fixture"
      fixture=$PWD/$fixture
      pushd daemons/update
      python3 -B scripts/tests/rebuild-report.py
      bash scripts/tests/prune-nixos-generations.sh scripts/prune-nixos-generations.sh
      bash scripts/tests/deployment-lock.sh scripts "$fixture" "$UPDATE_WORKER_CONFIG_FILE"
      python3 -B scripts/tests/rebuild-sources.py scripts "$fixture" "$UPDATE_WORKER_CONFIG_FILE"
      popd
    '';
    postInstall = ''
      ln -s update-worker $out/bin/delayed-nixos-update
      mkdir -p "$testSupport/bin"
      fixture=$(find target -type f -path '*/release/examples/test-effects' -print -quit)
      test -n "$fixture"
      cp "$fixture" "$testSupport/bin/update-worker-test-effects"
      cp "$(dirname "$fixture")/ask-root" "$testSupport/bin/update-worker-ask-root"
      env -i PATH=/missing $out/bin/update-worker check-runtime
      env -i PATH=/missing $out/bin/ai-tools status > /dev/null
    '';
    # Building the package runs the complete Rust suite, including the embedded
    # runtime probe and shared-helper regression. Do not run duplicate oracles.
    passthru = {
      tests = worker;
      testDriver = "${worker.testSupport}/bin/update-worker-test-effects";
      testConfig = configuration;
      vendorAiTools = {
        updater = worker;
        tests = import ./nix/launcher-tests.nix { inherit pkgs worker; };
        launchers = import ./nix/vendor-launchers.nix {
          inherit pkgs fallbacks;
          state = "/var/lib/nixos-ai-tools";
        };
      };
    };
    meta = {
      description = "Rust privileged finite update worker with durable transactions";
      platforms = [ "x86_64-linux" ];
      mainProgram = "update-worker";
      outputsToInstall = [ "out" ];
    };
  };
in
assert lib.assertMsg (builtins.elem notificationOwner [ "legacy" "desktop" ]) "notificationOwner must be legacy or desktop";
assert lib.assertMsg (
  pkgs.stdenv.hostPlatform.system == "x86_64-linux"
) "update-worker supports x86_64-linux (primarily modern Intel/AMD PCs) only";
worker
