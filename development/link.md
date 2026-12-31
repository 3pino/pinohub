# アプリとの連携（link）

最終更新: v0.3.22-beta.1

対応する 3pino Works のアプリは、サーバーのアドレスと接続状態を Pinohub に尋ねられる。アプリごとの設定と利用範囲は [サーバー連携](server-link.md) を参照。Pinohub は、サーバーとの接続（[development/push.md](push.md)）と、アプリへの通知の受け渡しを引き受ける。全体の分担と決めたことは [development/server-link.md](server-link.md)。

アプリ側は、tauri-kit の `tauri-plugin-pinohub` を使えば、この文書の中身を直接は扱わない。ここは、Pinohub 側の決まり。

## 版

答えとブロードキャストの `v`（整数）が、このインターフェースの版。いまは `1`。互換性を失う変更のときのみ上げる（項目の追加では上げない）。Pinohub は、古い版も受け付ける。

## 相手の確認

Pinohub が答える相手と、渡す相手は、インストール済みで、署名の証明書がカタログ（`installer/Catalog.kt`）の `certSha256` と一致するアプリに限る。

逆に、アプリが Pinohub を確認するときは、`dev.pinohub.app.link` を動かしているパッケージが `dev.pinohub.app` で、署名の証明書が Pinohub のものであることを見る。

## サーバーを尋ねる（Android）

`content://dev.pinohub.app.link/server` を `query` する。1 行返る。

| 列 | 中身 |
| --- | --- |
| `v` | 版 |
| `url` | サーバーのアドレス（`http://host:8100`）。未設定なら空 |
| `login` | サーバーでの自分のログイン名。接続するまで空 |
| `state` | `connected`・`connecting`・`off`（サービスの停止中・サーバー未設定） |
| `error` | 最後に接続できなかった理由 |
| `tailnet` | [tailnet の状態](#tailnet-の状態) |
| `server_peer` | サーバーのデバイス |
| `problem` | 経路の問題（Android は常に空） |
| `device_id` | このデバイスの Pinohub の ID（サーバーのデバイスの一覧と同じもの） |
| `device_name` | このデバイスの名前（[デバイスの名前](tunnel.md#デバイスの名前)） |

アプリは、`url` に自分のパス（`/disnans`・`/offsave`）を足して使う。カタログのアプリでなければ、`SecurityException`。

### tailnet の状態

Android の列と PC の受け渡しで同じ項目（`device_id`・`device_name` も同じ）。他のデバイスの名前とアドレスは渡さない。アプリは、デバイスの名前を自分で決めず、tailnet にも聞かずに、この 2 項目を使う。v0.3.17 以前の Pinohub にはこの 3 項目が無く、読み手は空・`unknown`・空とする（版 `v` は 1 のまま）。

| 項目 | 値 |
| --- | --- |
| `tailnet` | `off`（停止）・`starting`（起動中。PC は、コアが終わって起動し直しを待つ間も）・`login`（ログイン待ち）・`approval`（承認待ち）・`running`（動作中）・`os`（PC: OS の Tailscale に任せている、またはコアを含まないビルド）。空: コアが答えない |
| `server_peer` | `url` のホストのデバイス: `online`・`offline`・`unknown`（tailnet が `running` でない、または見つからない）。デバイスは、tailnet のアドレス・完全な名前・短い名前で探す |
| `problem` | 他のアプリが tailnet を使えない理由の文（アプリはそのまま画面に出す）。無ければ空。PC の管理者権限が無い場合は「Pinohub に管理者権限が必要」、その他の理由で tun を使えない場合は「Pinohub の tailnet に接続できません」 |

`tailnet` の変化は、Android は知らせない（表示中のアプリが読み直す）。

Android は、アプリがメインスレッドから尋ねることがあるので、コアの答えを 200 ミリ秒まで待つ。間に合わなければ `tailnet` は空・`server_peer` は `unknown`。コアが答えない間は重ねて尋ねず、30 秒で諦めて尋ね直す。

## 変更の知らせ（Android）

サーバーのアドレスか、サーバーでのログイン名か、このデバイスの名前が変わったとき、Pinohub がカタログのアプリへ、明示的なブロードキャスト `dev.pinohub.action.SERVER_CHANGED` を出す。

| extra | 中身 |
| --- | --- |
| `v` | 版 |
| `url` | 新しいアドレス（空: 未設定） |
| `login` | ログイン名（接続するまで空） |

## メッセージ（Android）

サーバーからのメッセージは、`dev.pinohub.action.PUSH`。extra は `v`・`app`・`seq`・`at`・`data`（JSON の文字列）。仕組みは [development/push.md](push.md)。

どちらのブロードキャストも、アプリのレシーバーを、署名レベルの権限 `dev.pinohub.permission.DELIVER`（Pinohub が定める）で守る。Pinohub と同じ鍵のアプリしかこの権限を持てないので、他のアプリは送れない。

Android 14 以降は、受け取る側が「送り主のパッケージ」（`sentFromPackage`）も確認する。この値は、送る側が `BroadcastOptions.setShareIdentityEnabled(true)` で許したときしか入らない。Pinohub は、すべてのブロードキャストを `Link.send` で、これを許して送る（許さないと、受け取る側は全部を無視する）。

## アドレスを預かる（Android）

「探す」（設定 → サーバー と、初期設定の「サーバー」）は、押したときのみ、tailnet のオンラインのデバイスに `/api/health` を問い合わせる（Pinohub のプロキシ経由。3 秒で切り、同時に 8 台まで）。ポートはサーバーの設定なので、次の順に試す（デバイスごとに、答えた時点でやめる）。保存済みのアドレスのポート、既定の 8100、最後にデバイスの名前を https（Tailscale Serve、443）。`apps` に `pinohub` があり `ok` なら「使う」で設定できる。`pinohub` が無いものは「サーバーの更新が必要です」と出して選べない（v0.2.0 より前）。友達（ノードの共有）は、ACL で通るポートが限られる。閉じたポートは時間切れを待つことになるので、試すポートをこの範囲に限る。見つからないとき（他のポート）は、アドレスを直接入力する（画面にポートの欄は置かない。`find_server` の `port` はまだ受け付ける）。

初期設定の「サーバー」は必須。アドレスの入力のみでは次へ進めず、接続（`connected`）になってから進める。初期設定を済ませた人のホームには、アドレスが無いとき「サーバーを設定してください」を出す。

アプリが、Pinohub に預ける前に自分で持っていたアドレスを、`pinohub://setup?server=<アドレス>` で渡せる。Pinohub は、画面で「このアドレスを使いますか」と尋ね、利用者が同意したときのみ設定する（リンクを開いても自動では設定しない）。

## 更新を頼む（Android）

アプリは、自分の更新を Pinohub に頼める（tauri-kit の `apk-updater` が、Pinohub があれば頼み、無ければ、これまでどおりシステムのインストーラーを開く）。Pinohub が Shizuku で入れるので、アプリは「不明なアプリのインストール」の許可が要らず、インストーラーの画面も出ない。

頼み方は 2 つ（`installer/AppUpdates.kt`・`UpdateJobs.kt`）。

- 分ける: `update_download` → アプリが保存（tauri-plugin-update-restart の `prepare`）→ `update_install`。取得の間に始めた作業が残る
- まとめて: `update`。取得してすぐ入れる（公開済みのアプリ）

`ContentResolver.call(content://dev.pinohub.app.link, <メソッド>, <引数>, null)` で頼む。答えは `Bundle`（`v`・`ok`・`reason`）。

| メソッド | 引数 | 答え |
| --- | --- | --- |
| `update_ready` | なし | `ok`: いま入れられる（Shizuku が使える）。だめなら `reason`（`shizuku_not_running` など） |
| `update` | タグ（`v0.3.13`） | `ok`: 始めた（すぐ答え、取得と入れるのは裏で続く）。だめなら `reason` |
| `update_download` | タグ | `ok`: 取得を始めた・取得中・取得済み。取得して確認した APK を持つ。だめなら `reason` |
| `update_install` | タグ | `ok`: 持っている APK を入れ始めた・入れている途中。だめなら `reason` |
| `update_status` | なし | `state`（`downloading`・`downloaded`・`installing`・`done`・`failed`。無ければ空）・`tag`・`downloaded`・`total`（不明なら -1）・`error`（失敗の理由） |

- 頼めるのは、カタログのアプリが**自分自身**の更新のみ（呼び出し元の署名を、[相手の確認](#相手の確認)と同じく確認する）。取るのはカタログのリポジトリのリリースに限り、署名の確認もふだんのインストールと同じ（[development/installer.md](installer.md)）
- APK は Pinohub の内部ストレージ（`no_backup/apks/`。他のアプリは書き換えられず、バックアップにも入らない）に置き、入れる直前にもパッケージ名・版・署名を確認する
- 断る理由（`reason`）: `bad_tag`（タグの形でない）・`not_newer`（入っている版より新しくない。版を下げない）・`self`（Pinohub 自身は、自分の画面で更新する）・`busy`・`not_downloaded`・`shizuku_<状態>`

取得中・保持中・インストール中の答え（アプリごと。`UpdateJobs.kt`）。`busy`・`not_downloaded` は `ok: false` の `reason`。

| そのときの状態 | `update_download` | `update_install` | `update` |
| --- | --- | --- | --- |
| 取得も保持もない（`done`・`failed` を含む） | `ok`（取得を始める） | `not_downloaded` | `ok`（取得して入れる） |
| 同じタグを取得中 | `ok` | `not_downloaded` | `ok`（取得の後に入れる） |
| 同じタグを保持 | `ok` | `ok`（入れ始める） | `ok`（入れ始める） |
| 同じタグを入れている途中（順番待ちを含む） | `ok` | `ok` | `ok` |
| 別のタグを取得中・入れている途中 | `busy` | `not_downloaded` | `busy` |
| 別のタグを保持 | `ok`（保持を捨てて取得） | `not_downloaded`（保持は残る） | `ok`（保持を捨てて取得） |

`update_install` で `ok` を答えた後の `state` は、ほかのアプリのインストールを待つ間は `downloading`、`pm install` を始めるときに `installing`（`downloaded` には残らない）。アプリは `installing` を読むともう一度保存するので、それまでは `installing` を返さない。Shizuku が使えないときは `shizuku_<状態>` を返し、保持は残る。

保持を捨てるのは、次の場合（その後の `state` は空）。

- 別のタグの `update_download`・`update` を受けた
- インストールが終わった（成功・失敗。`state` は `done`・`failed`）
- アプリがそのタグ以上の版になった、またはアンインストールされた
- 保持してから 24 時間たった
- Pinohub の起動（前のプロセスが残したファイルを消す）

入れた後の動き:

- Android がアプリを入れ替える（アプリのプロセスは終わる）。アプリは `installing` になったところで待つのをやめる
- Pinohub がアプリをもう一度開く（起動していて、ウィンドウを表示していた場合。仕組みの無い版は、起動していれば開く）
- 失敗したとき（`failed`）や Pinohub が答えなくなったときは、アプリはシステムのインストーラーで入れ直す（許可があれば）
- 古い Pinohub（そのメソッドが無い）は `null` を返す。アプリは、`update` か、これまでの方法で入れる

## サーバーに送る（Android）

アプリは、サーバーの自分の部分へのメッセージを、Pinohub の接続に乗せて送れる（`up`）。アプリが自分でサーバーにつなぐ代わり。サーバーの答えは、ふつうのメッセージ（`dev.pinohub.action.PUSH`、そのアプリ宛て、このデバイスのみ）で届く。

`ContentResolver.call(content://dev.pinohub.app.link, "up", <JSON のオブジェクト>, null)`。答えは `Bundle`（`v`・`ok`・`reason`）。

- `ok`: サーバーへ送った（サーバーが受け取ったかは分からない。答えを待つなら、届かなければ送り直す）
- 断る理由（`reason`）: `not_connected`（Pinohub がサーバーにつながっていない）・`server_old`（サーバーが `up` を受けない。v0.3.3 より前）・`bad_json`（オブジェクトでない）・`too_large`（256 KiB を超える）
- 宛先のアプリは、呼び出し元（カタログの `id`）。他のアプリの名前では送れない
- 古い Pinohub（このメソッドが無い）は `null` を返す。アプリは、これまでどおり自分でつなぐ

## テーマ（Android）

Android のアプリは共有ストレージを読まず、全アプリ共通のテーマ（[works の docs/themes.md](https://github.com/3pino/works/blob/main/docs/themes.md)）を Pinohub に尋ねる。Pinohub の画面も同じ（id は `pinohub`）。ファイルは `/storage/emulated/0/.3pino-works/shared/`（Pinohub Sync の「アプリの設定」で PC とそろう）。

- `call(content://dev.pinohub.app.link, "theme", null, null)`: 答えは `Bundle`（`v`・`state`）。`state` は JSON の `{available, themes, missing, all, own, applied, error}`。`themes` は一覧の順、`all`・`own`・`applied` はテーマの名前の配列。`own` の `null` は「全アプリと同じ」。「すべてのファイルへのアクセス」が無い場合（Android 11 未満を含む）は `{available: false}`
- `call(…, "theme_change", <変更>, null)`: 変更は `{"kind":"set","scope":"all"|"own","theme":名前,"on":真偽}`・`{"kind":"same","same":真偽}`・`{"kind":"order","order":[名前]}`。`shared/settings.jsonc` に書く（形は tauri-kit の `tauri-plugin-theme` と同じ。他の項目は残す。コメントは残らない）。答えは `state`、または画面に出す `error`
- `openInputStream(content://dev.pinohub.app.link/theme/<名前>)`: テーマの CSS

古い Pinohub（このメソッドが無い）は `null` を返す。アプリは「テーマ」の行を出さない。変更は知らせない（アプリは画面が戻ったときに読み直す）。

## PC

Pinohub のデスクトップ版が、`~/.3pino-works/pinohub/settings.jsonc` の `server_url` にサーバーのアドレスを置き（[data.md](data.md)）、旧版の `<設定のフォルダ>/pinohub/config.json` の `server_url` にも書く。アプリは `settings.jsonc`、無ければ `config.json` を読む（Pinohub が動いていなくてもよい）。書くときは、知らないキーを残す。

### 起動しているアプリとの受け渡し（PC）

起動しているアプリは、Pinohub につないで、サーバーからのメッセージを受け、自分のメッセージ（`up`）を送れる（`app/src-tauri/src/server/handoff.rs`）。アプリ側は、tauri-kit の `tauri-plugin-pinohub`。

- Linux: Unix ドメインソケット `<ランタイムのフォルダ>/pinohub/link.sock`（`$XDG_RUNTIME_DIR`。無ければ設定のフォルダ）。フォルダは本人のみアクセス可（0700）、ソケットは 0600。アプリの側に `$XDG_RUNTIME_DIR` が無い場合（cron・systemd のシステムサービス・`sudo -u`）があるので、アプリは `/run/user/<uid>` も試す
- Windows: 名前付きパイプ `\\.\pipe\pinohub-link-<利用者の SID>`。開けるのは、その利用者と SYSTEM のみ。他の PC からは開けない。名前は PC のどのアカウントにも分かり、先に作ったものが応答するので、アプリは、開いたパイプの所有者が自分（または Administrators。管理者として実行した Pinohub）であることを確かめ、サーバー側には識別のみを許す（`SECURITY_IDENTIFICATION`）
- 形式: 1 行に 1 つの JSON（UTF-8、256 KiB まで）。最初の行で、アプリの名前（サーバーでの名前。`a-z`・`0-9`・`-`）を言う

```text
アプリ  -> {"type":"hello","app":"offsave"}
pinohub -> {"type":"ready","v":1,"url":"http://…","state":"connected","login":"alice@github","proxy":"socks5h://127.0.0.1:41234",
            "tailnet":"running","server_peer":"online","problem":"","device_id":"pc-…","device_name":"main-ubu24"}
pinohub -> {"type":"push","v":1,"app":"offsave","seq":12,"at":1765400000000,"data":{…}}
pinohub -> {"type":"server",…ready と同じ項目}   （サーバー・接続の状態・tailnet の状態・このデバイスの名前が変わったとき）
アプリ  -> {"type":"up","id":1,"data":{…}}
pinohub -> {"type":"up_result","id":1,"ok":true,"reason":""}
```

- `tailnet`・`server_peer`・`problem`: [tailnet の状態](#tailnet-の状態)
- `proxy`: Pinohub のコアが tailnet を引き受けているときの SOCKS5 プロキシ（[development/tunnel.md](tunnel.md#pc)）。tailnet のアドレス（`url` など）には、これを通ってつなぐ（名前もプロキシに解かせる `socks5h`）。ポートは、Pinohub が起動するたびに変わる。`null`: この PC のネットワーク（OS の Tailscale）でつなぐ。`proxy` を知らない古い読み手は、直接つなぐ（OS の Tailscale があれば通る）
- メッセージは、そのアプリの、いま動いているすべてにわたす。動いていなければ、わたさない（サーバーには受け取ったと返す。PC で取りこぼさないのは、サーバーに残る履歴や、アプリ自身の取得の役目）
- `up_result` の `reason` は Android の `up` と同じ（`not_connected`・`server_old`・`bad_json`）
- Android と違い、相手の署名は確認できない。つないできたのは本人のプロセスとして、名乗った名前をそのまま使う
- Windows で、他の利用者が先に同じ名前のパイプを作ると、Pinohub はパイプを開けない（そのときはログに出す）
