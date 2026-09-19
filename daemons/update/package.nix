{
  pkgs,
  hostName,
  username,
  manualInputs,
  deploymentLockHelper,
  localBuildHelper,
  sourceStateHelper,
}:
let
  inherit (pkgs) lib;
  runtimeInputs = with pkgs; [
    coreutils
    diffutils
    git
    gnutar
    jq
    libnotify
    nix
    python3
    util-linux
  ];
  substitute =
    replacements: text:
    builtins.replaceStrings (builtins.attrNames replacements) (builtins.attrValues replacements) text;
  systemEffects = pkgs.writeShellApplication {
    name = "update-system-effects";
    inherit runtimeInputs;
    text = substitute {
      "@DEPLOYMENT_LOCK_HELPER@" = toString deploymentLockHelper;
      "@FLAKE_ATTR@" = hostName;
      "@MANUAL_INPUTS@" = lib.concatStringsSep " " manualInputs;
      "@LOCAL_BUILD_HELPER@" = toString localBuildHelper;
      "@SOURCE_STATE_HELPER@" = toString sourceStateHelper;
    } (builtins.readFile ./helpers/delayed-nixos-update.sh);
  };
  aiConfiguration = pkgs.writeText "update-ai-tools-config.json" (
    builtins.toJSON {
      flake_directory = "/etc/nixos";
      state_directory = "/var/lib/nixos-ai-tools";
      notify_user = username;
    }
  );
  aiEffects = pkgs.stdenvNoCC.mkDerivation {
    name = "update-ai-effects";
    dontUnpack = true;
    nativeBuildInputs = [ pkgs.makeWrapper ];
    installPhase = ''
      mkdir -p $out/bin $out/libexec
      cp ${./ai_tools.py} $out/libexec/update-ai-tools.py
      makeWrapper ${pkgs.python3}/bin/python3 $out/bin/update-ai-effects \
        --add-flags "-I $out/libexec/update-ai-tools.py" \
        --set AI_TOOLS_CONFIG ${aiConfiguration} \
        --set PATH ${lib.makeBinPath runtimeInputs}
    '';
  };
  configuration = pkgs.writeText "update-worker-config.json" (
    builtins.toJSON {
      state_directory = "/var/lib/nixos-delayed-updates-v2";
      system_engine = "${systemEffects}/bin/update-system-effects";
      ai_engine = "${aiEffects}/bin/update-ai-effects";
      runtime_path = lib.makeBinPath runtimeInputs;
    }
  );
  tests =
    pkgs.runCommand "update-worker-tests"
      {
        nativeBuildInputs = with pkgs; [
          python3
          bash
          coreutils
          diffutils
          git
          jq
          nix
          util-linux
        ];
      }
      ''
        cp -r ${lib.cleanSource ./.} source
        chmod -R u+w source
        cd source
        export PYTHONDONTWRITEBYTECODE=1
        python3 -m unittest discover -s tests -v
        NIXOS_DEPLOYMENT_LOCK_HELPER=${deploymentLockHelper} \
          NIXOS_SOURCE_STATE_HELPER=${sourceStateHelper} \
          bash tests/delayed-nixos-update.sh helpers/delayed-nixos-update.sh
        touch $out
      '';
in
pkgs.stdenvNoCC.mkDerivation {
  pname = "update-worker";
  version = "0.1.0";
  dontUnpack = true;
  nativeBuildInputs = [ pkgs.makeWrapper ];
  installPhase = ''
    mkdir -p $out/bin $out/libexec
    cp ${./worker.py} $out/libexec/update-worker.py
    makeWrapper ${pkgs.python3}/bin/python3 $out/bin/update-worker \
      --add-flags "-I $out/libexec/update-worker.py" \
      --set UPDATE_WORKER_CONFIG ${configuration}
    # Preserve rebuild's established approval-helper calling convention.
    ln -s update-worker $out/bin/delayed-nixos-update
  '';
  passthru = { inherit tests; };
  meta = {
    description = "Privileged finite update jobs with structured progress and private transaction helpers";
    platforms = lib.platforms.linux;
    mainProgram = "update-worker";
  };
}
