{ pkgs, worker }:
let
  programs = [
    "claude"
    "codex"
    "codex-code-mode-host"
    "agy"
    "pi"
    "t3"
    "t3code-desktop"
  ];
  fallback = pkgs.runCommand "ai-launcher-fallback-fixture" { } ''
    mkdir -p "$out/bin"
    for program in ${builtins.concatStringsSep " " programs}; do
      printf '#!${pkgs.bash}/bin/bash\n' > "$out/bin/$program"
      if [ "$program" = agy ]; then
        printf 'test "$AGY_CLI_DISABLE_AUTO_UPDATE" = 1 || exit 1\n' >> "$out/bin/$program"
      fi
      printf 'printf "%%s\\n" bootstrap "$@"\n' >> "$out/bin/$program"
      chmod +x "$out/bin/$program"
    done
  '';
  launchers = import ./vendor-launchers.nix {
    inherit pkgs;
    state = "$TMPDIR/state";
    fallbacks = {
      claude-code = fallback;
      codex = fallback;
      antigravity-cli = fallback;
      pi-coding-agent = fallback;
      t3code = fallback;
    };
  };
in
pkgs.runCommand "vendor-ai-launcher-tests" { } ''
  env -i PATH=/missing ${worker}/bin/ai-tools status --json > /dev/null
  test ! -e ${launchers}/bin/gemini
  for pair in claude:claude codex:codex codex:codex-code-mode-host antigravity:agy pi:pi t3:t3 t3:t3code-desktop; do
    tool=''${pair%:*}
    command=''${pair#*:}
    launcher=${launchers}/bin/$command
    test "$($launcher --probe 'with space')" = "$(printf '%s\n' bootstrap --probe 'with space')"
    for layer in legacy vendor; do
      target="$TMPDIR/state/current/bin"
      if [ "$layer" = vendor ]; then target="$TMPDIR/state/vendor/$tool/current/bin"; fi
      mkdir -p "$target"
      printf '#!${pkgs.bash}/bin/bash\n' > "$target/$command"
      if [ "$command" = agy ]; then
        printf 'test "$AGY_CLI_DISABLE_AUTO_UPDATE" = 1 || exit 1\n' >> "$target/$command"
      fi
      printf 'printf "%%s\\n" %s "$@"\n' "$layer" >> "$target/$command"
      chmod +x "$target/$command"
      test "$($launcher --probe 'with space')" = "$(printf '%s\n' "$layer" --probe 'with space')"
    done
  done
  touch "$out"
''
