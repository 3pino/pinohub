---
name: pinohub-wording
description: Use when writing or fixing Japanese text that users see in pinohub (buttons, states, check items, settings, README). Lists good and bad wording.
---

# Wording of pinohub's screens and README

Keep the text short. End with a noun or 「〜しています」. No explanatory paragraphs, no description under every row. A check item says only what is wrong, plus a short fix or a button.

`scripts/check-wording.sh` (pre-commit and CI) blocks part of the tables below in the UI sources and README.md. Add only words that never give false hits. Put `check-wording:ignore` on a line that uses one on purpose.

## States and buttons

| Bad | Good |
| --- | --- |
| 止まっています | 停止中 |
| 動いています | 動作中 |
| 停止しています (while stopping) | 停止処理中 |
| 始める (button) | 起動 |
| やり直す | 再起動 |
| 止める | 停止 (icon: lucide `power`) |
| つなぐ・つながっています | 接続・接続済み. Where it fits: 開始・切断 |
| 使えます (Shizuku etc.) | 接続済み |
| 入れる・入っています | インストール・インストールされています. For a value: 指定 |
| 確かめる・調べる | 確認 |
| 端末 | デバイス |
| 穴（比喩） | 未対応・未整備・未実装・対応範囲外・制約など、直接の語 |
| デバイスの起動時に開始 | 自動起動 |

## Settings

| Bad | Good |
| --- | --- |
| 電池の使い方 | 通信 |
| 自動 | 推奨 |
| Tailscale のまま (「まま」 sounds childish) | Tailscale 準拠 |
| 中継・DERP | Tailscale のサーバー経由 (no jargon) |
| 直接の道 | 直接接続 |
| 出口 (heading) | AdGuard VPN |
| AdGuard VPN を通す | AdGuard VPN を経由 |
| オートメーション | 自動化 (AdGuard's own name for it) |

Use the other apps' own Japanese names for their features. Passwords that the other app shows in plain text are not hidden in pinohub either.

Order choices from the least battery use: 省電力 → 推奨 → バランス → Tailscale 準拠.

Settings go where the user expects them: things about Android itself (notifications, battery, 自動起動, VPN) belong under 「Android の設定」.

## Check items and the home screen

- No mechanism words or counts: not 「プロキシに届いています（12 件）」 but 「AdGuard の通信が pinohub を経由しています」
- Do not append addresses or account names to a state (「接続済み」, not 「接続済み（user@example.com）」)
- Name the place to fix with the other app's Japanese screen names, joined by arrows: 「AdGuard → アプリの管理 → pinohub をオフにする」
- Right after a start (also after a settings change) show 「起動中」, never the problems. Do not make the user think something is still wrong
- When nothing is wrong, no heading and no 「すべて問題ありません」: a check mark left of 「動作中」, in the color of that text. Problems go right under 「動作中」
- A button that opens an app is that app's icon plus 「開く」 (`OpenAppButton`)
- A dialog has only the buttons for that scene (a note about AdGuard settings has only ［AdGuard を開く］)
- Companion apps are optional: never call them missing as an error. In lists use the badges 「必須」 and 「任意」

## README

- Headings: 「機能」 (not 「いまできること」), 「インストールと初期設定」 (not 「使いはじめ」)
- No history or internals in parentheses (「neptuel の後継」, 「libbox が GPL-3.0 のため」, 「作りはじめ」)
- 「鎖」 → 「通信」. 「3pino のアプリ」 → 「3pino Works」 (link it at the first mention)
- Steps start with a link to what to install: 「最新のリリース（link）からアプリをインストール」

## Things not to show

- Internal details the user does not decide on (Shizuku's adb rights, app and core versions)
- Buttons to places the user never looks at (GitHub releases)
