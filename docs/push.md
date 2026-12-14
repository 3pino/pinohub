# 通知の配達と Pinohub Clip（push）

pinohub は 3pino Works Server（[pino-works-server](https://github.com/3pino/pino-works-server) の `/pinohub`）に WebSocket を 1 本つなぎ、サーバーからのメッセージを受け取る。Google の FCM の代わり。サーバー側の決まりは、pino-works-server の `crates/pinohub/README.md`。

## つなぎ方（`push/PushClient.kt`）

- 設定 → サーバー の「アドレス」（`http://サーバー:8100` など）。空なら、つながない
- 常駐サービスのコアが起動したらつなぎ、停止したら切る
- pinohub 自身のプロキシ（`127.0.0.1:<プロキシのポート>`、SOCKS5）を通す。サーバーの tailnet の名前とアドレスが、AdGuard の有無にかかわらず使える
- 利用者は、サーバーから見た接続元（pinohub の tailnet のノード）の Tailscale のアカウント。パスワードやトークンは無い
- デバイスの ID は、最初に作る乱数（32 文字）。サーバーは、デバイスごとに「どこまで受け取ったか」を持つ
- 切れたら、2 秒から 1 分まで、待つ時間を倍にしながらつなぎ直す
- サーバーが `ready` で `"up": true` と言えば、アプリのメッセージをサーバーへ送る（`{"type":"up","app":…,"data":…}`）。アプリからの受け口は [docs/link.md](link.md) の「サーバーに送る」

## 受け取ったメッセージ（`push/Delivery.kt`）

| `app` | 渡し先 |
| --- | --- |
| `pinohub` | pinohub 自身: Pinohub Clip（自分のほかのデバイスのテキストはクリップボードへ、ほかは通知と［コピー］・［保存］）、取り消し、テスト |
| `disnans` など | カタログ（`installer/Catalog.kt`）の、そのアプリ。インストールされていて、**カタログの署名と合うときだけ** |

ほかのアプリへは、明示的なブロードキャスト（`dev.pinohub.action.PUSH`、`setPackage`）で渡す。アプリのレシーバーは、pinohub が定める署名レベルの権限 `dev.pinohub.permission.DELIVER` で守る。pinohub と同じ鍵で署名したアプリしかこの権限を持てないので、ほかのアプリはそのレシーバーに送れない。

レシーバーは、tauri-kit の `tauri-plugin-pinohub` がアプリのマニフェストに入れる（アプリはハンドラを書くだけ）。

追加データ: `v`（[版](link.md)）・`app`・`seq`（Long）・`at`（Long、ミリ秒）・`data`（JSON の文字列）。通知を出すのは、受け取ったアプリ。

受け取ったメッセージは、渡してから `ack` する。つなぎ直したときに同じ番号が来たら、渡さずに `ack` だけする（`TunnelSettings.lastSeq`。サーバーを変えると 0 に戻す）。

## Pinohub Clip

KDE Connect のクリップボードの同期の代わり。自分のデバイスのクリップボードをそろえるのが一番の目的で、テキストとファイルを友達に送ることもできる。

- PC でコピーしたテキストは、そのまま Clip の履歴に入り、自分のほかのデバイスに送られる（`server/clipsync.rs`。クリップボードを 1 秒ごとに読む。pinohub の起動時にあったもの・空・1 MB を超えるものは送らない。サーバーにつながっていない間にコピーしたものは、あとで送らない）
- 自分のほかのデバイスから来たテキストは、通知を出さずに、そのデバイスのクリップボードに入れる（PC は入れたものを覚えて、送り返さない）。ファイルと、友達から来たものは、これまでどおり通知する
- スマホでコピーしたものは、いまは送らない（Android はクリップボードの変化を、裏で読めないため）

下の（PC は左の）「Clip」のタブ（`Clips.svelte`）。サーバーにつながっているときだけ使える。

- 送る: 宛先（サーバーの利用者。選ばなければ自分のデバイスだけ。自分のデバイスには、いつも届く）を選び、テキストかファイルを送る。送ったら、宛先は自分のデバイスだけに戻る。ファイルは Android のファイルの選択から選び、そのまま流して送る（大きさの制限は無い）
- 履歴: 送った・受け取ったもの（新しい順、50 件ずつ）。テキストはコピー、どれも「ダウンロード/pinohub」へ保存。送ったものは消せる（相手の履歴からも消える）
- 共有メニュー: ほかのアプリの「共有」で pinohub を選ぶと、テキストかファイル（いくつでも）が「Clip」のタブで待つ。宛先を選んで「送る」か「やめる」。ファイルは共有を受けたときに pinohub のキャッシュへ写す（共有した側の読む許可は、そのあと消えるため）。次の共有が来ると、前のものは捨てる（`push/ShareRequest.kt`）
- サーバーとのやり取りは Kotlin（`push/Clips.kt`）が、通知の接続と同じプロキシを通して行う（画面の WebView からは、サーバーに届かないことがあるため）
- PC: 共有メニューの代わりに、ファイルをウィンドウにドロップして送る。保存先は「ダウンロード/pinohub」（Linux は XDG の設定、なければ `~/Downloads`）で、保存したら「開く」でファイルマネージャーに出す。コピーは OS のクリップボードへ

## PC（`app/src-tauri/src/server/`）

デスクトップ版も、同じ決まりで 1 本の WebSocket をつなぐ。Android との違いだけを書く。

- アドレスとデバイスの ID は、`<設定のフォルダ>/pinohub/config.json` の `server_url`・`device_id`（[link.md](link.md) の PC。アプリが読むのと同じファイル）。「設定」→「サーバー」で保存すると、すぐにつなぎ直す
- プロキシは通さない。tailnet には OS の Tailscale でつながっている前提（サーバーの「探す」は Android だけ）
- pinohub が起動している間つなぐ。ウィンドウを閉じてもトレイに残り、接続は続く（`tray.rs`）。閉じたウィンドウは、隠さずに WebView ごと破棄する（隠した WebView は、接続を続けるだけのときも数百 MB を持つ）。開くときに作り直す（トレイの「開く」・2 回目の起動）。ログイン時の起動（`--hidden`）では、ウィンドウを作らない。ウィンドウの設定は `tauri.linux.conf.json` と `tauri.windows.conf.json`（`create: false`）に置き、Android は `tauri.conf.json` のまま。終了はトレイのメニューから。トレイが使えない環境（Linux で libayatana-appindicator が無いなど）では、閉じると終了する
- 「ログイン時に起動」（tauri-plugin-autostart）は `--hidden` で起動し、ウィンドウを出さない。もう一度起動すると、ウィンドウが出る（tauri-kit の単一インスタンス）
- `hello` の `platform` は `linux` か `windows`、`name` はホスト名
- `pinohub` 宛て: クリップとテストは、OS の通知にする（ボタンは無い。コピーと保存は画面で）。自分の PC から送ったものは出さない。自分のほかのデバイスから来たテキストは、通知せずにクリップボードに入れる。クリップが来た・消えたときは、画面に `pinohub://clips` を送り、開いている履歴を読み直す
- ほかのアプリ宛て: 起動していれば、ローカルのソケット（Windows は名前付きパイプ）でそのアプリに渡す（[link.md](link.md) の「起動しているアプリとの受け渡し（PC）」）。起動していなければ渡さない。どちらも `ack` する
- アプリの `up` は、この接続で送る（サーバーが `ready` で `"up": true` と言ったときだけ）
- 受け取った番号は覚えない（サーバーが、デバイスごとに `ack` の位置を持つ）

## まだ確かめていないこと

- Tailscale Serve（https）のアドレスでつながるか
- 止まっているアプリにブロードキャストが届くか（`FLAG_INCLUDE_STOPPED_PACKAGES`）

## アプリごとのメッセージ

- disnans: 通知（`notify`）と既読の位置（`read`）。形と保持の時間は、サーバー（pino-works-server）の `crates/pinohub/README.md`。サーバーは、これまでの WebSocket にも同じ通知を流す（古いアプリのため。しばらく残す）。アプリは `message_id` で重複を見分ける。
  - アプリ（Android）は、pinohub がサーバーにつながっている間、自分の常駐サービスを止める。つながっていない・pinohub が無いときは、これまでどおり自分でつなぐ
  - 通知を出すのは、いつもアプリ。pinohub は出さない

## これから

- offsave: アプリは `up` でサーバーとやり取りする（ハートビート・使用時間など）。サーバーは、答えと方針の変更を、このデバイスだけに送る。アプリ側の受け口（`PushReceiver` → `PinohubHandler`）は、tauri-kit の `tauri-plugin-pinohub`（[docs/link.md](link.md)）
- Android のクリップボードの変化を、ユーザー補助で検知して「送る？」と尋ねる
