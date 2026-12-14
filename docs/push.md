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

レシーバーは、tauri-kit の `tauri-plugin-pinohub` がアプリのマニフェストに入れる（アプリはハンドラを書くだけ）。

追加データ: `v`（[版](link.md)）・`app`・`seq`（Long）・`at`（Long、ミリ秒）・`data`（JSON の文字列）。通知を出すのは、受け取ったアプリ。

受け取ったメッセージは、渡してから `ack` する。つなぎ直したときに同じ番号が来たら、渡さずに `ack` だけする（`TunnelSettings.lastSeq`。サーバーを変えると 0 に戻す）。

## クリップの画面（Android）

下の「クリップ」のタブ（`Clips.svelte`）。サーバーにつながっているときだけ使える。

- 送る: 宛先（サーバーの利用者。選ばなければ自分のデバイスだけ。自分のデバイスには、いつも届く）を選び、テキストかファイルを送る。ファイルは Android のファイルの選択から選び、そのまま流して送る（大きさの制限は無い）
- 履歴: 送った・受け取ったもの（新しい順、50 件ずつ）。テキストはコピー、どれも「ダウンロード/pinohub」へ保存。送ったものは消せる（相手の履歴からも消える）
- 共有メニュー: ほかのアプリの「共有」で pinohub を選ぶと、テキストかファイル（いくつでも）が「クリップ」のタブで待つ。宛先を選んで「送る」か「やめる」。ファイルは共有を受けたときに pinohub のキャッシュへ写す（共有した側の読む許可は、そのあと消えるため）。次の共有が来ると、前のものは捨てる（`push/ShareRequest.kt`）
- サーバーとのやり取りは Kotlin（`push/Clips.kt`）が、通知の接続と同じプロキシを通して行う（画面の WebView からは、サーバーに届かないことがあるため）

## まだ確かめていないこと

- Tailscale Serve（https）のアドレスでつながるか
- 止まっているアプリにブロードキャストが届くか（`FLAG_INCLUDE_STOPPED_PACKAGES`）

## アプリごとのメッセージ

- disnans: 通知（`notify`）と既読の位置（`read`）。形と保持の時間は、サーバー（pino-works-server）の `crates/pinohub/README.md`。サーバーは、これまでの WebSocket にも同じ通知を流す（古いアプリのため。しばらく残す）。アプリは `message_id` で重複を見分ける。
  - アプリ（Android）は、pinohub がサーバーにつながっている間、自分の常駐サービスを止める。つながっていない・pinohub が無いときは、これまでどおり自分でつなぐ
  - 通知を出すのは、いつもアプリ。pinohub は出さない

## これから

- offsave のサーバーが `Pinohub::send` で送る。アプリ側の受け口（`PushReceiver` → `PinohubHandler`）は、tauri-kit の `tauri-plugin-pinohub`（[docs/link.md](link.md)）
- Android のクリップボードの変化を、ユーザー補助で検知して「送る？」と尋ねる
