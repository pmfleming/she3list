pkgs:
{
  name,
  runtimeInputs ? [ ],
  replacements ? { },
}:
let
  keys = builtins.attrNames replacements;
in
pkgs.writeShellApplication {
  inherit name runtimeInputs;
  text = builtins.replaceStrings keys (map (key: replacements.${key}) keys) (
    builtins.readFile (../scripts + "/${name}.sh")
  );
}
