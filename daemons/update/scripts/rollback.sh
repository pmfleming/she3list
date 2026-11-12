set -euo pipefail
if (( $# != 1 )) || [[ $1 != /nix/store/* ]]; then
  printf 'Usage: rollback /nix/store/SELECTED-NIXOS-SYSTEM\n' >&2
  exit 2
fi
exec /run/wrappers/bin/sudo @UPDATE_WORKER@ rollback-generation "$1"
