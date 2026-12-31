{
  pkgs,
  fallbacks,
  state,
}:
let
  launch =
    tool: command: fallback:
    pkgs.writeShellScriptBin command ''
      ${pkgs.lib.optionalString (tool == "antigravity") "export AGY_CLI_DISABLE_AUTO_UPDATE=1"}
      candidate=${state}/vendor/${tool}/current/bin/${command}
      if test -x "$candidate"; then exec "$candidate" "$@"; fi
      legacy=${state}/current/bin/${command}
      if test -x "$legacy"; then exec "$legacy" "$@"; fi
      exec ${fallback}/bin/${command} "$@"
    '';
in
pkgs.symlinkJoin {
  name = "vendor-ai-tool-launchers";
  paths = [
    (launch "claude" "claude" fallbacks.claude-code)
    (launch "codex" "codex" fallbacks.codex)
    (launch "codex" "codex-code-mode-host" fallbacks.codex)
    (launch "antigravity" "agy" fallbacks.antigravity-cli)
    (launch "pi" "pi" fallbacks.pi-coding-agent)
    (launch "t3" "t3" fallbacks.t3code)
    (launch "t3" "t3code-desktop" fallbacks.t3code)
  ];
}
