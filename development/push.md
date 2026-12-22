# 通知の配達と Pinohub Clip（push）

最終更新: v0.3.15-beta.2

Pinohub は 3pino Works Server（[pino-works-server](https://github.com/3pino/pino-works-server) の `/pinohub`）に WebSocket を 1 本つなぎ、サーバーからのメッセージを受け取る。Google の FCM の代わり。サーバー側の仕様は [pino-works-server の Pinohub クレート](https://github.com/3pino/pino-works-server/blob/master/crates/pinohub/README.md) を参照。

## つなぎ方（`push/PushClient.kt`）

- 設定 → サーバー の「アドレス」（`http://サーバー:8100` など）。空なら、つながない
- 常駐サービスのコアが起動したらつなぎ、停止したら切る
- Pinohub 自身のプロキシ（`127.0.0.1:<プロキシのポート>`、SOCKS5）を通す。サーバーの tailnet の名前とアドレスが、AdGuard の有無にかかわらず使える
- 利用者は、サーバーから見た接続元（Pinohub の tailnet のノード）の Tailscale のアカウント。パスワードやトークンは無い
- デバイスの ID は、最初に作る乱数（32 文字）。サーバーは、デバイスごとに「どこまで受け取ったか」を持つ
- 切れたら、2 秒から 1 分まで、待つ時間を倍にしながらつなぎ直す
- サーバーが `ready` で `"up": true` と言えば、アプリのメッセージをサーバーへ送る（`{"type":"up","app":…,"data":…}`）。アプリからの送信インターフェースは [development/link.md](link.md) の「サーバーに送る」

## 受け取ったメッセージ（`push/Delivery.kt`）

| `app` | 渡し先 |
| --- | --- |
| `pinohub` | Pinohub 自身: Pinohub Clip（自分の他のデバイスのテキストはクリップボードへ、それ以外は通知と［コピー］・［保存］）、取り消し、テスト |
| `disnans` など | カタログ（`installer/Catalog.kt`）の、そのアプリ。インストールされていて、**カタログの署名と合うときのみ** |

他のアプリへは、明示的なブロードキャスト（`dev.pinohub.action.PUSH`、`setPackage`）で渡す。アプリのレシーバーは、Pinohub が定める署名レベルの権限 `dev.pinohub.permission.DELIVER` で守る。Pinohub と同じ鍵で署名したアプリしかこの権限を持てないので、他のアプリはそのレシーバーに送れない。

レシーバーは、tauri-kit の `tauri-plugin-pinohub` がアプリのマニフェストに入れる（アプリはハンドラを書くのみ）。

追加データ: `v`（[版](link.md)）・`app`・`seq`（Long）・`at`（Long、ミリ秒）・`data`（JSON の文字列）。通知を出すのは、受け取ったアプリ。

受け取ったメッセージは、渡してから `ack` する。つなぎ直したときに同じ番号が来たら、渡さずに `ack` のみ行う（`TunnelSettings.lastSeq`。サーバーを変えると 0 に戻す）。

## Pinohub Clip

KDE Connect のクリップボードの同期の代わり。自分のデバイスのクリップボードをそろえるのが一番の目的で、テキストとファイルを友達に送ることもできる。

- PC でコピーしたテキストは、そのまま Clip の履歴に入り、自分の他のデバイスに送られる（`server/clipsync.rs`。クリップボードを 1 秒ごとに読む。Pinohub の起動時にあったもの・空・1 MB を超えるものは送らない。起動時に読めるテキストが無かったとき（空・画像）も、最初に見た時点で「起動時」は終わり、そのあとの最初のコピーから送る。サーバーにつながっていない間にコピーしたものは、あとで送らない）
- 自分の他のデバイスから来たテキストは、通知を出さずに、そのデバイスのクリップボードに入れる（PC は入れたものを覚えて、送り返さない）。ファイルと、友達から来たものは、これまでどおり通知する
- Android でコピーしたものは、「Pinohub Clip 送信」がオンのとき、自動で送る（下の「Android でコピーしたもの」）

下の（PC は左の）「Clip」のタブ（`Clips.svelte`）。サーバーにつながっているときのみ使える。

- 送る: 友達ごとの「○○ にも送信」（切り替え。オフなら自分のデバイスのみ。自分のデバイスには、いつも届く）を選び、ファイルを送る。送ったら、すべてオフに戻る。ファイルは Android のファイルの選択から選び、そのまま流して送る（大きさの制限は無い）。テキストの送信欄は無い（自分のデバイスへは PC のコピーで、友達へは Android の共有メニューで送る）
- 履歴: 送った・受け取ったもの（新しい順、50 件ずつ）。画像（種類が `image/<名前>` のもの。SVG も画像）は、一覧に出す。`<img>` で描くので、スクリプトは動かず、外のものも読まない（Fixplor のプレビューと同じ扱い。サーバーは、中身を `attachment` で返す）。透けるので、市松模様の上に置く。大きさの制限は無い。ただし 4 MB を超える画像は、一覧が勝手に読まず（毎回のダウンロードになるため）、「表示」のボタンで読む。コピーは、テキストはテキストとして、画像は画像として（PC は WebView で描いてピクセルにする。SVG は長辺が 1024 px になるまで拡大する。WebView が描けない形式は、画像としてはコピーできない）。Android は、ファイルもコピーできる（キャッシュに写した 1 つを、コンテンツのアドレスで渡す。画像としてもファイルとしても貼れる）。PC のファイルのコピーは未対応（保存して「開く」）。どれも「ダウンロード/pinohub」へ保存。送ったものは消せる（相手の履歴からも消える）
- 通知の題は、友達なら「名前 から」、自分の他のデバイスなら、そのデバイスの名前（`fromDeviceName`。サーバーが言わないときは「他のデバイスから」）
- 共有メニュー: 他のアプリの「共有」で Pinohub を選ぶと、テキストかファイル（いくつでも）が「Clip」のタブで待つ。宛先を選んで「送る」か「やめる」。ファイルは共有を受けたときに Pinohub のキャッシュへ写す（共有した側の読む許可は、そのあと消えるため）。次の共有が来ると、前のものは捨てる（`push/ShareRequest.kt`）
- サーバーとのやり取りは Kotlin（`push/Clips.kt`）が、通知の接続と同じプロキシを通して行う（画面の WebView からは、サーバーに届かないことがあるため）
- PC: 共有メニューの代わりに、ファイルをウィンドウにドロップして送る。保存先は「ダウンロード/pinohub」（Linux は XDG の設定、なければ `~/Downloads`）で、保存したら「開く」でファイルマネージャーに出す。コピーは OS のクリップボードへ（画像は、WebView で読んでピクセルにして書く。`lib/clipImage.ts`）

### Android でコピーしたもの（`copy/`）

「設定」→「Android の設定」→「Pinohub Clip 送信」。未付与の権限（「他のアプリの上に重ねて表示」と `READ_LOGS`）があるときのみ Shizuku で付与する（tauri-kit の `SettingChecks` の `overlay` と `permission:android.permission.READ_LOGS`）。Shizuku が無い・許可できないときは、オンにしない。`READ_LOGS` は AOSP 上で `log` グループを付けるため、初回の付与時に Android がアプリのプロセスを終了させる（`overlay` を先に付与し、設定と再開通知を書き込んでから `READ_LOGS` を付与する）。付与後は Shizuku が停止していても動作する。Accessibility は使わない（PayPay など、Accessibility が有効だと動かないアプリがあるため）。

- コピーの検知（`CopyWatch`）: Android 10 以降は、裏のアプリにクリップボードの変化を知らせない。そのかわり、知らせを受けるはずだったアプリごとに、システムのログに `Denying clipboard access to <パッケージ>, …` と書く。コアのプロセスがクリップボードの変化を待つ（受け取る処理は空）ことでこの行が出るので、アプリ自身の `READ_LOGS` 権限で `logcat` を直接読んで、Pinohub の行を見つけたらコピーとみなす（KDE Connect と同じ方法。判定は `CopyRules.isClipChange`）。どのアプリで、どうコピーしても分かる
- 絞り込みは、Android 15 以前が `ClipboardService:E`、Android 16 以降が `E ClipboardService`（KDE Connect の対応に合わせる。AOSP `android16-release` の `liblog` は空白で分けて解釈するため、`ClipboardService` の全レベルに一致する）。読むのは、監視を始めた時刻より後の行のみ（`-T`）。Shizuku の shell ではなくアプリ自身で読む単一の経路にしている
- Android 12 以前は確認が出ないため、裏から起動したコアのプロセスでも監視を開始できる。Android 13 以降は `LogcatManagerService` が最前面（`PROCESS_STATE_TOP`）のときのみ確認ダイアログを出し、許可・拒否を 60 秒間使い回す。拒否されても `logcat` は終了せず自アプリのログのみに制限されるため、先に `logcat -d -b main,system -v process,uid -t 200` で他の UID のログが読めるかを確認し（この確認で 1 回のみダイアログが出る）、許可されたら直後の 60 秒以内に常駐の `logcat` を開いたままにする。拒否や予期せぬ終了のときは、裏で開き直しを繰り返さず、専用の通知チャンネル（旧 `pinohub-copy`、起動時に削除）を廃止して「Pinohub Clip」チャンネル（`pinohub-clips`）に無音・振動なし・別グループ・単一タグの通知（題名「Pinohub Clip」）を出す（停止中は「送信が停止中です。タップして再開」、権限が無いときは「送信の権限がありません。タップして設定」で設定画面を開く）。受け取ったクリップの通知とはグループ・タグを分けて干渉させず、再開したら消す。拒否直後の 60 秒間に「再開」を押した場合は「起動中」にして期限を待ち（`logcat` は開き直さない）、期限後に最前面かつ画面点灯中なら自動で再確認する（オフにされた場合や画面を離れた場合は出さず、戻ったら続ける）
- 検知したら、150 ms のみ間引いて（同じコピーの重複行をまとめつつ、連続のコピーを拾う）、見えない 1×1 の `TYPE_APPLICATION_OVERLAY` ウィンドウ（`alpha = 0f`、`FLAG_NOT_TOUCHABLE | FLAG_NOT_TOUCH_MODAL | FLAG_ALT_FOCUSABLE_IM`）を一瞬のみ追加してフォーカスを受け取り、`primaryClip` を読んで即座に外す（`CopyReader`。Android 8〜9 はウィンドウなしで直接読む）。Activity を起動しないため、前のアプリの `onPause`・履歴への表示・遷移アニメーションを避けられる。`FLAG_ALT_FOCUSABLE_IM` でキーボードの向き先を変えず、`alpha = 0f` でシステムバーへの影響も避ける。読み取りに「他のアプリの上に重ねて表示」の権限が必要。`HIDE_NON_SYSTEM_OVERLAY_WINDOWS` を付けた画面（銀行アプリ・権限画面など）ではフォーカスが取れず、800 ms で外して送らずに終わる
- 読んだ内容（空でないテキストはテキストとして、それ以外のコンテンツのアドレスはファイルとして、大きさの制限なし）を、順番に自分のデバイスのみへ送る。パスワード管理アプリなどが `ClipDescription.EXTRA_IS_SENSITIVE` を付けた内容は自動で送らない。Pinohub 自身がクリップボードに入れたもの（他のデバイスから来たテキストやファイル）は、3 秒間は読み取りを止め（貼り付け通知も抑える）、さらに直近の内容の署名（テキストは SHA-256、ファイルは URI）を覚えて送り返しと二重送信を防ぐ。送信は直列のワーカーで行い、失敗時は署名を進めない
- 未確認: 実機（Android 12 以前・13〜15・16 以降）での `READ_LOGS` 付与時の終了・再起動、ダイアログ、拒否時の挙動、常駐中のログ読み取りの継続、および 1×1 オーバーレイで読む際のキーボード・全画面・カーソル／選択・連続コピー・機密内容・送り返しループの挙動（AOSP `android16-release` と `main` の `ClipboardService.java` には `Denying clipboard access to ` の `Slog.e` が残っている）

## PC（`app/src-tauri/src/server/`）

デスクトップ版も、同じ決まりで 1 本の WebSocket をつなぐ。Android との違いのみを書く。

- アドレスとデバイスの ID は、`<設定のフォルダ>/pinohub/config.json` の `server_url`・`device_id`（[link.md](link.md) の PC。アプリが読むのと同じファイル）。「設定」→「サーバー」で保存すると、すぐにつなぎ直す
- 内蔵コアが動作中なら、WebSocket と HTTP はコアの SOCKS5 プロキシを通る。Tailscale アプリが動作中、または内蔵コアが無い場合は OS のネットワークを使う（[PC の経路](tunnel.md#pc)）。
- Pinohub が起動している間つなぐ。ウィンドウを閉じてもトレイに残り、接続は続く（`tray.rs`）。閉じたウィンドウは、隠さずに WebView ごと破棄する（隠した WebView は、接続を続けるのみのときも数百 MB を持つ）。開くときに作り直す（トレイの「開く」・2 回目の起動）。ログイン時の起動（`--hidden`）では、ウィンドウを作らない。ウィンドウの設定は `tauri.linux.conf.json` と `tauri.windows.conf.json`（`create: false`）に置き、Android は `tauri.conf.json` のまま。終了はトレイのメニューから。トレイが使えない環境（Linux で libayatana-appindicator が無いなど）では、閉じると終了する
- 「ログイン時に起動」（tauri-plugin-autostart）は `--hidden` で起動し、ウィンドウを出さない。もう一度起動すると、ウィンドウが出る（tauri-kit の単一インスタンス）
- `hello` の `platform` は `linux` か `windows`、`name` はホスト名
- `pinohub` 宛て: クリップとテストは、OS の通知にする（ボタンは無い。コピーと保存は画面で）。自分の PC から送ったものは出さない。自分の他のデバイスから来たテキストは、通知せずにクリップボードに入れる。クリップが来た・消えたときは、画面に `pinohub://clips` を送り、開いている履歴を読み直す
- 他のアプリ宛て: 起動していれば、ローカルのソケット（Windows は名前付きパイプ）でそのアプリに渡す（[link.md](link.md) の「起動しているアプリとの受け渡し（PC）」）。起動していなければ渡さない。どちらも `ack` する
- アプリの `up` は、この接続で送る（サーバーが `ready` で `"up": true` と言ったときのみ）
- 受け取った番号は覚えない（サーバーが、デバイスごとに `ack` の位置を持つ）

## アプリごとのメッセージ

- Disnans: 通知（`notify`）と既読の位置（`read`）。形と保持の時間は、サーバー（pino-works-server）の `crates/pinohub/README.md`。サーバーは互換用の WebSocket にも同じ通知を流す。アプリは `message_id` で重複を見分ける。
  - アプリ（Android）は、Pinohub がサーバーにつながっている間、自分の常駐サービスを止める。つながっていない・Pinohub が無いときは、これまでどおり自分でつなぐ
  - 通知を出すのは、いつもアプリ。Pinohub は出さない
- Offsave（Android）: 同じサーバーに Pinohub が接続中なら、アプリはハートビート・使用時間などを `up` で送る。応答と方針の変更は対象デバイスにのみ届く。友達への通知は既存の WebSocket と push の両方に配達し、アプリ側で重複を除く。
