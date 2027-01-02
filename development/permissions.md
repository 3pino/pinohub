# 権限の不足の表示と通知（Android）

最終更新: v0.3.19-beta.4

使っている機能に必要な権限が無いとき、そのアプリのナビに印を出し、アプリを開いていない間は Pinohub が通知します。

## 表示と通知

| | 内容 |
| --- | --- |
| 印 | ナビの点（`--danger`）。押すと、不足している権限の行を開いて表示する |
| 通知 | チャンネル「権限」。アプリごとに 1 件で、題は「〜 の権限が必要」、本文は不足している権限の名前。押すと、そのアプリの権限の行が開く |
| 通知する回 | 同じ権限の不足は 1 回。アプリを開いている間は出さない。すべて付くと消える。付けた後に外すと、もう一度出る |
| 確認する時 | 15 分ごと（`PermissionJob`）、Pinohub のコアの起動、設定の保存、「修正」、アプリが `permissions` で呼んだとき |

Pinohub に通知の許可が無いときは、通知は出ず、印のみです。許可した後に通知します。

## 必要な権限

| アプリ | 権限 | 必要なとき | 印の場所 |
| --- | --- | --- | --- |
| Pinohub | 通知 | 初期設定の後 | Settings |
| Pinohub | 電池の最適化から除外 | 初期設定の後で、起動中か自動起動がオン | Settings |
| Pinohub | すべてのファイルへのアクセス | 初期設定の後（Android 11 以降） | Settings |
| Pinohub | VPN の利用 | AdGuard を使わず、起動中 | Settings |
| Pinohub | 他のアプリの上に重ねて表示 | Pinohub Clip 送信がオンか、マウスとキーボードの操作を許可したデバイスがある | Settings |
| Pinohub | Shizuku の許可 | Pinohub Clip 送信がオンか、マウスとキーボードの操作を許可したデバイスがある | Settings |
| Widfull | すべてのファイルへのアクセス | 常に（Android 11 以降） | Home |
| Widfull | ユーザー補助サービス・他のアプリの上に重ねて表示・電池の最適化から除外 | カスタムロック画面がオン | Home |
| Widfull | 通知へのアクセス | カスタムロック画面がオンで、通知リストを配置 | Home |
| Widfull | カメラ | カスタムロック画面がオンで、ライトかカメラを配置 | Home |
| Widfull | サイレントモードへのアクセス | カスタムロック画面がオンで、「通知オフ」か「着信モード」を配置 | Home |
| Widfull | Shizuku の許可 | カスタムロック画面がオンで、Shizuku を使うアクションを配置 | Home |
| Fixplor | すべてのファイルへのアクセス | 常に | 場所の欄の Fixplor の行 |

アプリのインストールの許可は、入れるときに Android が確認するので対象外です。Shizuku が停止中の間は、Shizuku の許可は不足にしません。

## 仕組み

- Pinohub 自身の必要な権限は `permissions/PermissionNeeds.kt`。画面はコアの `permissions` で読む
- 他のアプリは、必要な権限を tauri-plugin-shizuku の `watch` に渡す。Pinohub は `content://<アプリの ID>.permissions` の `missing` で不足を読む（tauri-kit の README「権限の通知」）。このプロバイダーの無い版のアプリは、通知しない
- 読むのは、カタログの署名と合うアプリのみ。停止されたアプリ（強制停止、または一度も開いていない）は起こさない
- 通知の記録は `permissions/PermissionNotices.kt`
