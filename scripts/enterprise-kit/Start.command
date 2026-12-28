#!/bin/sh
set -eu
base=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)
runtime=""
if [ -n "${RH_KIT_NODE:-}" ]; then
  runtime="${RH_KIT_NODE:-}"
else
  for app in "/Applications/荣赫企业Agent.app" "$HOME/Applications/荣赫企业Agent.app" "$base/../荣赫企业Agent.app"; do
    if [ -x "$app/Contents/Resources/runtime/node" ]; then
      runtime="$app/Contents/Resources/runtime/node"
      break
    fi
  done
  if [ -z "$runtime" ]; then runtime=$(command -v node || true); fi
fi
case "$runtime" in
  /*) if [ -x "$runtime" ]; then exec "$runtime" "$base/start.mjs"; fi ;;
esac
echo "请先安装桌面试用版，或用 RH_KIT_NODE 指定已有 Node.js 24 的绝对路径。" >&2
exit 1
