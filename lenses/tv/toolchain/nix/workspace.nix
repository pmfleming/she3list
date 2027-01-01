# The Lake files of the workspace that a check runs in. The checker supplies
# them, because the ones beside the proofs are writable by whoever writes the
# proofs. @MODULE@ stands for the library being checked.
{
  runCommand,
  writeText,
  aeneas-lean,
}:
let
  lakefile = writeText "lakefile.toml" ''
    name = "check"
    version = "0.1.0"
    defaultTargets = ["@MODULE@"]

    [[require]]
    name = "aeneas"
    path = "${aeneas-lean}/packages/aeneas"

    [[lean_lib]]
    name = "@MODULE@"
    globs = ["@MODULE@.+"]
  '';
in
runCommand "check-workspace" { } ''
  mkdir $out
  cp ${lakefile} $out/lakefile.toml
  {
    printf '{"name": "check", "lakeDir": ".lake", "packagesDir": ".lake/packages", '
    tail -c +2 ${aeneas-lean}/package-overrides.json
  } > $out/lake-manifest.json
''
