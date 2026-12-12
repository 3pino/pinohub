#!/usr/bin/env bash
# Check user-facing Japanese wording in UI and Android plugin sources, and README.md.
#
#   scripts/check-wording.sh           # check all tracked target files
#   scripts/check-wording.sh --staged  # check staged target files (for pre-commit)
#
# Add `check-wording:ignore` on a line to exempt an intentional match.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
staged=0
if [ "${1:-}" = "--staged" ]; then
  staged=1
elif [ $# -gt 0 ]; then
  echo "usage: $0 [--staged]" >&2
  exit 2
fi

# Format: "<ERE pattern>|<preferred wording>"
RULES=(
  '動いて|動け|動作中 / 動作しています / 動作できません'
  'つながって|つながり|つなぎ方|つなぐ|つながります|接続済み / 接続 / 接続できます'
  'やり直し|やり直して|やり直す|再起動'
  '止まって|止めて|止める|停止中 / 停止しています / 停止'
  '始めて|始める|始まり|開始 / 起動'
  '入れて|入れる|インストール / 指定 / 設定'
  '入って|入る|インストールされて / 導入されて'
  '要り|要る|必要'
  '確かめ|確認'
  '調べて|調べる|確認 / 診断'
  '外から見える|外部 IP'
  '直接の道|直接接続'
  '読めません|取得できません'
  '端末|デバイス'
  '(^|[^そ])のまま|準拠 / 同じ'
  '出口|AdGuard VPN / 経由先'
  '届いて|届く|届きます|経由しています'
  '中継|DERP|Tailscale のサーバー経由'
  '電池の使い方|通信'
  '3pino のアプリ|3pino Works'
  '鎖|通信 / 経路'
  '起動時に開始|自動起動'
  'いまできること|使いはじめ|機能 / インストールと初期設定'
  'オートメーション|自動化'
)
# Rules for every app belong in 3pino/works scripts/typos.tsv (check-typos); these are pinohub's own.

is_target_file() {
  case "$1" in
    app/src/*.test.ts|app/src/*.spec.ts) return 1 ;;
    app/src/*.svelte|app/src/*.ts) return 0 ;;
    README.md) return 0 ;;
    app/src-tauri/plugins/*/android/src/main/*.kt|app/src-tauri/plugins/*/android/src/main/*.xml) return 0 ;;
    *) return 1 ;;
  esac
}

list_files() {
  if [ "$staged" -eq 1 ]; then
    git -C "$root" diff --cached --name-only --diff-filter=ACMR
  else
    git -C "$root" ls-files
  fi
}

read_target() {
  local rel="$1"
  if [ "$staged" -eq 1 ]; then
    git -C "$root" show ":$rel"
  else
    cat "$root/$rel"
  fi
}

failed=0

while IFS= read -r rel; do
  [ -z "$rel" ] && continue
  is_target_file "$rel" || continue
  [ "$staged" -eq 0 ] && [ ! -f "$root/$rel" ] && continue

  filtered="$(read_target "$rel" | awk '
    /check-wording:ignore/ { next }
    /^[[:space:]]*(\/\/|\/\*|\*|<!--)/ { next }
    { print NR ":" $0 }
  ')"
  [ -z "$filtered" ] && continue

  for rule in "${RULES[@]}"; do
    pat="${rule%|*}"
    hint="${rule##*|}"
    hits="$(printf '%s\n' "$filtered" | grep -E "^[0-9]+:.*($pat)" || true)"
    if [ -n "$hits" ]; then
      while IFS= read -r hit; do
        echo "$rel:$hit  (use: $hint)" >&2
      done <<< "$hits"
      failed=1
    fi
  done
done < <(list_files)

if [ "$failed" -ne 0 ]; then
  echo "wording check failed (add check-wording:ignore to exempt a line)" >&2
  exit 1
fi

echo "wording check passed"
