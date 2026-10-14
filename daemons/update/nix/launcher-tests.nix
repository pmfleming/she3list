{ pkgs, worker }:
let
  programs = [
    "claude"
    "codex"
    "codex-code-mode-host"
    "gemini"
    "pi"
    "t3"
    "t3code-desktop"
  ];
  fallback = pkgs.runCommand "ai-launcher-fallback-fixture" { } ''
    mkdir -p "$out/bin"
    for program in ${builtins.concatStringsSep " " programs}; do
      printf '#!${pkgs.bash}/bin/bash\nprintf "%%s\\n" bootstrap "$@"\n' > "$out/bin/$program"
      chmod +x "$out/bin/$program"
    done
  '';
  launchers = import ./vendor-launchers.nix {
    inherit pkgs;
    state = "$TMPDIR/state";
    fallbacks = {
      claude-code = fallback;
      codex = fallback;
      gemini-cli = fallback;
      pi-coding-agent = fallback;
      t3code = fallback;
    };
  };
in
pkgs.runCommand "vendor-ai-launcher-tests" { } ''
  env -i PATH=/missing ${worker}/bin/ai-tools status --json > /dev/null
  for pair in claude:claude codex:codex codex:codex-code-mode-host gemini:gemini pi:pi t3:t3 t3:t3code-desktop; do
    tool=''${pair%:*}
    command=''${pair#*:}
    launcher=${launchers}/bin/$command
    test "$($launcher --probe 'with space')" = "$(printf '%s\n' bootstrap --probe 'with space')"
    for layer in legacy vendor; do
      target="$TMPDIR/state/current/bin"
      if [ "$layer" = vendor ]; then target="$TMPDIR/state/vendor/$tool/current/bin"; fi
      mkdir -p "$target"
      printf '#!${pkgs.bash}/bin/bash\nprintf "%%s\\n" %s "$@"\n' "$layer" > "$target/$command"
      chmod +x "$target/$command"
      test "$($launcher --probe 'with space')" = "$(printf '%s\n' "$layer" --probe 'with space')"
    done
  done
  touch "$out"
''
