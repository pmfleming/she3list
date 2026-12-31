{ pkgs }:
let
  make = version: pkgs.runCommand "eligible-editor-${version}" { inherit version; } ''
    mkdir -p $out
    echo ${version} > $out/version
  '';
  a = make "1.0";
  b = make "2.0";
  selection = {
    package = "editor";
    source_path = "snapshot-11-nov";
    architecture = pkgs.stdenv.hostPlatform.system;
    attribute = [ "editor" ];
    version = "1.0";
    derivation = a.drvPath;
  };
  selected = import ../package-selections.nix {
    selections = [ selection ];
    system = pkgs.stdenv.hostPlatform.system;
    importSource = path: { editor = if path == "snapshot-11-nov" then a else b; };
  };
in
pkgs.runCommand "package-selection-check" { } ''
  test "$(cat ${selected.editor}/version)" = 1.0
  test "${builtins.unsafeDiscardStringContext selected.editor.drvPath}" = "${builtins.unsafeDiscardStringContext a.drvPath}"
  mkdir $out
''
