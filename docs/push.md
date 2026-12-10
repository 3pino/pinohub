# 通知の配達とクリップの共有（push）

pinohub は 3Pino Works Server（[pino-works-server](https://github.com/3pino/pino-works-server) の `/pinohub`）に WebSocket を 1 本つなぎ、サーバーからのメッセージを受け取る。Google の FCM の代わり。サーバー側の決まりは、pino-works-server の `crates/pinohub/README.md`。

## つなぎ方（`push/PushClient.kt`）

- 設定 → サーバー の「アドレス」（`http://サーバー:8100` など）。空なら、つながない
- 常駐サービスのコアが起動したらつなぎ、停止したら切る
- pinohub 自身のプロキシ（`127.0.0.1:<プロキシのポート>`、SOCKS5）を通す。サーバーの tailnet の名前とアドレスが、AdGuard の有無にかかわらず使える
- 利用者は、サーバーから見た接続元（pinohub の tailnet のノード）の Tailscale のアカウント。パスワードやトークンは無い
- デバイスの ID は、最初に作る乱数（32 文字）。サーバーは、デバイスごとに「どこまで受け取ったか」を持つ
- 切れたら、2 秒から 1 分まで、待つ時間を倍にしながらつなぎ直す

## 受け取ったメッセージ（`push/Delivery.kt`）

| `app` | 渡し先 |
| --- | --- |
| `pinohub` | pinohub 自身: クリップ（通知と［コピー］・［保存］）、取り消し、テスト |
| `disnans` など | カタログ（`installer/Catalog.kt`）の、そのアプリ。インストールされていて、**カタログの署名と合うときだけ** |

ほかのアプリへは、明示的なブロードキャスト（`dev.pinohub.action.PUSH`、`setPackage`）で渡す。アプリのレシーバーは、pinohub が定める署名レベルの権限 `dev.pinohub.permission.DELIVER` で守る。pinohub と同じ鍵で署名したアプリしかこの権限を持てないので、ほかのアプリはそのレシーバーに送れない。

```xml
<receiver android:name=".PushReceiver" android:exported="true"
    android:permission="dev.pinohub.permission.DELIVER">
  <intent-filter><action android:name="dev.pinohub.action.PUSH" /></intent-filter>
</receiver>
```

追加データ: `app`・`seq`（Long）・`at`（Long、ミリ秒）・`data`（JSON の文字列）。通知を出すのは、受け取ったアプリ。

受け取ったメッセージは、渡してから `ack` する。つなぎ直したときに同じ番号が来たら、渡さずに `ack` だけする（`TunnelSettings.lastSeq`。サーバーを変えると 0 に戻す）。

## まだ確かめていないこと

- 実機で、サーバーにつながるか（プロキシ経由の WebSocket と、tailnet の名前）
- Tailscale Serve（https）のアドレスでつながるか
- 止まっているアプリにブロードキャストが届くか（`FLAG_INCLUDE_STOPPED_PACKAGES`）

## これから

- disnans・offsave のサーバーが `Pinohub::send` で送る。アプリ側の受け口（レシーバー）は tauri-kit に置く
- クリップの送信と履歴の画面。Android のクリップボードの変化を、ユーザー補助で検知して「送る？」と尋ねる
