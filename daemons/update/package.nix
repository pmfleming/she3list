{
  pkgs,
  hostName,
  username,
  manualInputs,
  # Accepted for existing host callers; no legacy tests use it.
  deploymentLockHelper ? null,
  localBuildHelper,
  localBuildTestHelper ? localBuildHelper,
  sourceStateHelper,
  deploymentLockFile ? "/run/lock/nixos-deployment/lock",
}:
let
  inherit (pkgs) lib;
  runtimeInputs = with pkgs; [
    coreutils
    git
    libnotify
    nix
    python3
    util-linux
  ];
  configuration = pkgs.writeText "update-worker-config.json" (
    builtins.toJSON {
      flake_directory = "/etc/nixos";
      state_directory = "/var/lib/nixos-delayed-updates-v2";
      ai_state_directory = "/var/lib/nixos-ai-tools";
      inherit username;
      host_name = hostName;
      runtime_path = lib.makeBinPath runtimeInputs;
      manual_inputs = manualInputs;
      local_build_helper = toString localBuildHelper;
      source_state_helper = toString sourceStateHelper;
      deployment_lock = deploymentLockFile;
      active_system = "/run/current-system";
      system_profile = "/nix/var/nix/profiles/system";
      delay_seconds = 3 * 24 * 60 * 60;
      check_seconds = 24 * 60 * 60;
      stale_seconds = 4 * 60 * 60;
      notify_interval = 6 * 60 * 60;
    }
  );
  worker = pkgs.rustPlatform.buildRustPackage {
    pname = "update-worker";
    version = "0.2.0";
    src = lib.fileset.toSource {
      root = ./.;
      fileset = lib.fileset.unions [
        ./Cargo.toml
        ./Cargo.lock
        ./build.rs
        ./src
        ./tests
      ];
    };
    cargoLock.lockFile = ./Cargo.lock;
    UPDATE_WORKER_CONFIG_FILE = configuration;
    nativeCheckInputs = with pkgs; [
      git
      python3
      util-linux
    ];
    doCheck = true;
    preCheck = ''
      export UPDATE_WORKER_TEST_LOCAL_BUILD_HELPER=${localBuildTestHelper}
    '';
    postInstall = ''
      ln -s update-worker $out/bin/delayed-nixos-update
    '';
    # Building the package runs the complete Rust suite, including the embedded
    # runtime probe and shared-helper regression. Do not run duplicate oracles.
    passthru.tests = worker;
    meta = {
      description = "Rust privileged finite update worker with durable transactions";
      platforms = lib.platforms.linux;
      mainProgram = "update-worker";
    };
  };
in
worker
