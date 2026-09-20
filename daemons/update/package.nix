{
  pkgs,
  hostName,
  username,
  manualInputs,
  deploymentLockHelper,
  localBuildHelper,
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
      bash
      coreutils
      git
      python3
      util-linux
    ];
    doCheck = true;
    postInstall = ''
      ln -s update-worker $out/bin/delayed-nixos-update
    '';
    passthru.tests =
      pkgs.runCommand "update-worker-regression-tests"
        {
          nativeBuildInputs = with pkgs; [
            bash
            coreutils
            diffutils
            git
            jq
            nix
            python3
            util-linux
          ];
        }
        ''
          export PYTHONDONTWRITEBYTECODE=1
          cp -r ${./tests/legacy} legacy
          chmod -R u+w legacy
          # Historical Python and shell implementations are test oracles only.
          mkdir helpers
          cp ${./helpers/delayed-nixos-update.sh} helpers/delayed-nixos-update.sh
          cp ${./flake.nix} flake.nix
          LEGACY_PROJECT_ROOT="$PWD" python3 -m unittest discover -s legacy -v
          NIXOS_DEPLOYMENT_LOCK_HELPER=${deploymentLockHelper} \
            NIXOS_SOURCE_STATE_HELPER=${sourceStateHelper} \
            bash ${./tests/delayed-nixos-update.sh} helpers/delayed-nixos-update.sh
          env -i PATH=/missing ${worker}/bin/update-worker check-runtime
          touch $out
        '';
    meta = {
      description = "Rust privileged finite update worker with durable transactions";
      platforms = lib.platforms.linux;
      mainProgram = "update-worker";
    };
  };
in
worker
