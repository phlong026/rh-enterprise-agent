#!/usr/bin/env bash
# T02 / T41 离线交付包前置核查与 SHA-256 清单生成脚本。
# 严格 fail-closed：缺少任一必需随包组件即非零退出，绝不尝试联网下载。
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="${1:-$REPO_ROOT/dist-offline}"
BUNDLE_NODE="${BUNDLED_NODE_PATH:-}"

MISSING=()
[ -f "$REPO_ROOT/packages/agent-host/agent-host.mjs" ] || MISSING+=("packages/agent-host/agent-host.mjs")
[ -d "$REPO_ROOT/samples" ] || MISSING+=("samples/")
[ -n "$BUNDLE_NODE" ] && [ -f "$BUNDLE_NODE" ] || MISSING+=("BUNDLED_NODE_PATH（随包 Node 二进制）")
[ -d "${BUNDLED_FONTS_DIR:-/nonexistent}" ] || MISSING+=("BUNDLED_FONTS_DIR（获准离线中文字体目录）")
[ -f "${TRUSTED_PUBKEY_FILE:-/nonexistent}" ] || MISSING+=("TRUSTED_PUBKEY_FILE（企业 Ed25519 受信公钥）")

if [ ${#MISSING[@]} -gt 0 ]; then
  echo "[FAIL] 离线包前置检查未通过，缺少必需组件（不尝试联网下载）：" >&2
  for item in "${MISSING[@]}"; do
    echo "  - $item" >&2
  done
  exit 1
fi

mkdir -p "$OUT_DIR/agent-host" "$OUT_DIR/samples" "$OUT_DIR/runtime" "$OUT_DIR/fonts" "$OUT_DIR/trust"
cp "$REPO_ROOT/packages/agent-host/agent-host.mjs" "$OUT_DIR/agent-host/"
cp -R "$REPO_ROOT/samples/." "$OUT_DIR/samples/"
cp "$BUNDLE_NODE" "$OUT_DIR/runtime/"
cp -R "$BUNDLED_FONTS_DIR/." "$OUT_DIR/fonts/"
cp "$TRUSTED_PUBKEY_FILE" "$OUT_DIR/trust/trusted_enterprise_pubkey.hex"

(
  cd "$OUT_DIR"
  find . -type f ! -name 'SHA256SUMS' | sort | xargs shasum -a 256 > SHA256SUMS
)
echo "[OK] 离线交付素材已汇总至 $OUT_DIR（含 SHA256SUMS），请继续执行 tauri build 并在清洁机禁网取证。"
