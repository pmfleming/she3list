# Keep readiness at the actual initialization barrier, not in ExecStartPost.
# Patch application intentionally fails on incompatible upstream changes.
package: package.overrideAttrs (old: {
  patches = (old.patches or []) ++ [ ./hypridle-control.patch ./hypridle-ready.patch ];
  postPatch = (old.postPatch or "") + ''
    cp ${./hypridle-ready.hpp} src/helpers/ShelllistReady.hpp
    cp ${./hypridle-control.cpp} src/core/ShelllistIdle.cpp
    # What it tells systemd, tried without a session.
    $CXX -std=c++23 -I src/helpers ${./hypridle-ready-test.cpp} -o ready-test
    ./ready-test
    rm ready-test notify
  '';
})
