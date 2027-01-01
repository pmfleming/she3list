# The shell, the gallery, their checks and the shells to work on them.
{
  pkgs,
  toolchain,
  craneLib,
  buildRustPackage,
  # The finished daemon, for the client to talk to.
  appDaemon,
}:
let
  inherit (pkgs) lib;
  # Every crate below this folder, and where it is. ui/gallery/tests/no_tokio.rs keeps
  # tokio out of them.
  folders = {
    audio = "panels/audio";
    audio-core = "panels/audio/core";
    battery = "panels/battery";
    battery-core = "panels/battery/core";
    client = "client";
    client-gpui = "client-gpui";
    frame = "frame";
    gallery = "gallery";
    kit = "kit";
    kit-core = "kit-core";
    media = "panels/media";
    media-core = "panels/media/core";
    platform = "platform";
    sample = "sample";
    shell = "shell";
    time-weather = "panels/time-weather";
    time-weather-core = "panels/time-weather/core";
  };
  crates = lib.attrNames folders;
  # From elsewhere: the messages of a daemon that speaks frames, which the client's tests speak
  # to the real one, those of another, which must not compile there, those of the bar, whose sockets it finds, the
  # made-up api that speaks frames, and the macro of the contracts in kit-core with what it
  # is made of.
  borrowed = [
    "api/app"
    "api/bar"
    "api/clip"
    "framework/crates/sample-api"
    "lenses/tv/crates/tv-contract"
    "lenses/tv/crates/tv-contract-syntax"
    "lenses/tv/crates/tv-policy"
  ];

  # Linked at build time.
  buildInputs = [
    pkgs.fontconfig
    pkgs.freetype
    pkgs.libxkbcommon
    pkgs.wayland
  ];
  # Opened with dlopen at run time, so they must be on the rpath.
  runtimeLibs = [
    pkgs.libglvnd
    pkgs.libxkbcommon
    pkgs.vulkan-loader
    pkgs.wayland
  ];
  # Screenshots are drawn on the processor, so they are the same on every
  # machine and need no graphics card.
  testEnv = {
    LD_LIBRARY_PATH = lib.makeLibraryPath runtimeLibs;
    VK_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
  };

  common = {
    version = "0.1.0";
    members = map (folder: "ui/${folder}") (lib.attrValues folders) ++ borrowed;
    files = lib.fileset.unions (
      [
        ../design
        # Only the shell and the kit are bound by it.
        ./clippy.toml
      ]
      ++ map (folder: ./. + "/${folder}") (lib.attrValues folders)
      ++ map (folder: ../. + "/${folder}") borrowed
    );
    nativeBuildInputs = [ pkgs.pkg-config ];
    inherit buildInputs;
  };

  # One package at a time, see "No tokio" in README.md.
  program =
    package: name:
    buildRustPackage (
      common
      // {
        pname = "she3list-${package}";
        cargoPackages = [ package ];
        # `tests` below runs them, with GPUI's test support.
        doCheck = false;
        postFixup = ''
          patchelf --add-rpath ${lib.makeLibraryPath runtimeLibs} $out/bin/${name}
        '';
        meta = {
          mainProgram = name;
          license = lib.licenses.mit;
          platforms = [ "x86_64-linux" ];
        };
      }
    );

  tested =
    pname: cargoPackages: testTargets:
    buildRustPackage (
      common
      // testEnv
      // {
        inherit pname cargoPackages testTargets;
        # Only this profile optimises GPUI and nothing else.
        CARGO_PROFILE = "dev";
        nativeCheckInputs = [ pkgs.dbus ];
        installPhase = "touch $out";
      }
    );
  tests = tested "she3list-ui-tests" crates [ ];
  selection = lib.concatMapStringsSep " " (name: "-p ${name}") crates;
in
{
  # For a shell that can test the whole workspace.
  inherit buildInputs testEnv;

  packages = {
    gallery = program "gallery" "gallery";
    shell = program "shell" "she3list";
  };

  checks = {
    ui-tests = tests;
    # The shell's D-Bus with the features of the daemons merged into zbus, as a build
    # of the whole workspace has it. The other way round it does not work: see
    # "Never build both together" in README.md.
    ui-beside-daemons =
      tested "she3list-ui-beside-daemons"
        [
          "platform"
          "shelllist-daemon-tokio"
        ]
        [
          "--test"
          "bus"
        ];
    # The client against the real daemon, in a session that the test makes. Two builds,
    # because the two must never share one. The program of the package without its wrapper: that
    # puts the real launchers before the one that the test plays.
    ui-client-real-daemon =
      (tested "she3list-ui-client-real-daemon" [ "client" ] [ "--test" "real_daemon" ]).overrideAttrs
        { SHE3LIST_APP_DAEMON = "${appDaemon}/bin/.app-daemon-wrapped"; };
    ui-clippy = craneLib.cargoClippy {
      pname = "she3list-ui";
      version = "0.1.0";
      inherit (tests) src cargoArtifacts cargoVendorDir;
      strictDeps = true;
      nativeBuildInputs = [ pkgs.pkg-config ];
      inherit buildInputs;
      CARGO_PROFILE = "dev";
      cargoExtraArgs = "--locked --offline ${selection}";
      cargoClippyExtraArgs = "--all-targets -- --deny warnings";
    };
    ui-format = craneLib.cargoFmt {
      pname = "she3list-ui";
      version = "0.1.0";
      inherit (tests) src;
      cargoExtraArgs = selection;
    };
  };

  devShells = {
    # What `./dev` uses. Apart from the default shell, because its LD_LIBRARY_PATH
    # and Vulkan driver are no business of the daemons.
    ui = pkgs.mkShell (
      testEnv
      // {
        nativeBuildInputs = toolchain.packages ++ [
          pkgs.dbus
          pkgs.pkg-config
        ];
        inherit buildInputs;
        CARGO_BUILD_JOBS = "6";
      }
    );
    # Tools for nested/run: an isolated headless Hyprland to test in.
    nested = pkgs.mkShell {
      packages = [
        pkgs.bubblewrap
        pkgs.dbus
        pkgs.foot
        pkgs.grim
        pkgs.jq
        pkgs.labwc
        pkgs.wl-clipboard
      ];
      LD_LIBRARY_PATH = lib.makeLibraryPath runtimeLibs;
    };
  };
}
