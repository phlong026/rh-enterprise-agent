#!/usr/bin/env bash
# 仅整理离线素材，正式试用构建另见 scripts/build-trial.mjs。
set -euo pipefail
if ! command -v node >/dev/null 2>&1; then
  echo '[FAIL] 整理素材需要本机现有的 Node，未下载任何组件。' >&2
  exit 1
fi
exec node "$(dirname "$0")/offline-materials.mjs" "$@"
