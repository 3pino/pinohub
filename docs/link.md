# アプリとの連携（link）

3pino Works のアプリ（disnans・Fixplor・offsave）は、サーバーのアドレスを自分では持たず、pinohub に尋ねる。pinohub は、サーバーとの接続（[docs/push.md](push.md)）と、アプリへの通知の受け渡しを引き受ける。計画は [development/plan_server-link.md](../development/plan_server-link.md)。

アプリ側は、tauri-kit の `tauri-plugin-pinohub` を使えば、この文書の中身を直接は扱わない。ここは、pinohub 側の決まり。

## 版

答えとブロードキャストの `v`（整数）が、このインターフェースの版。いまは `1`。古い読み手が読み違えるような変更のときだけ上げる（項目を足すだけなら上げない）。pinohub は、古い版も受け付ける。

## 相手の確認

pinohub が答える相手と、渡す相手は、カタログ（`installer/Catalog.kt`）のアプリだけ。インストールされていて、署名の証明書がカタログの `certSha256` と一致するものに限る。

逆に、アプリが pinohub を確かめるときは、`dev.pinohub.app.link` を動かしているパッケージが `dev.pinohub.app` で、署名の証明書が pinohub のものであることを見る。

## サーバーを尋ねる（Android）

`content://dev.pinohub.app.link/server` を `query` する。1 行返る。

| 列 | 中身 |
| --- | --- |
| `v` | 版 |
| `url` | サーバーのアドレス（`http://host:8100`）。未設定なら空 |
| `login` | サーバーでの自分のログイン名。接続するまで空 |
| `state` | `connected`・`connecting`・`off`（サービスの停止中・サーバー未設定） |
| `error` | 最後に接続できなかった理由 |

アプリは、`url` に自分のパス（`/disnans`・`/offsave`）を足して使う。カタログのアプリでなければ、`SecurityException`。

## 変更の知らせ（Android）

サーバーのアドレスか、サーバーでのログイン名が変わったとき、pinohub がカタログのアプリへ、明示的なブロードキャスト `dev.pinohub.action.SERVER_CHANGED` を出す。

| extra | 中身 |
| --- | --- |
| `v` | 版 |
| `url` | 新しいアドレス（空: 未設定） |
| `login` | ログイン名（接続するまで空） |

## メッセージ（Android）

サーバーからのメッセージは、`dev.pinohub.action.PUSH`。extra は `v`・`app`・`seq`・`at`・`data`（JSON の文字列）。仕組みは [docs/push.md](push.md)。

どちらのブロードキャストも、アプリのレシーバーを、署名レベルの権限 `dev.pinohub.permission.DELIVER`（pinohub が定める）で守る。pinohub と同じ鍵のアプリしかこの権限を持てないので、ほかのアプリは送れない。

Android 14 以降は、受け取る側が「送り主のパッケージ」（`sentFromPackage`）も確かめる。この値は、送る側が `BroadcastOptions.setShareIdentityEnabled(true)` で許したときしか入らない。pinohub は、すべてのブロードキャストを `Link.send` で、これを許して送る（許さないと、受け取る側は全部を無視する）。

## アドレスを預かる（Android）

「探す」（設定 → サーバー と、初期設定の「サーバー」）は、押したときだけ、tailnet のオンラインのデバイスに `/api/health` を問い合わせる（pinohub のプロキシ経由。3 秒で切り、同時に 8 台まで）。ポートはサーバーの設定なので、次の順に試す（デバイスごとに、答えた時点でやめる）。画面に入れたポート、保存済みのアドレスのポート、既定の 8100、最後にデバイスの名前を https（Tailscale Serve、443）。`apps` に `pinohub` があり `ok` なら「使う」で設定できる。`pinohub` が無いものは「サーバーの更新が必要です」と出して選べない（v0.2.0 より前）。友達（ノードの共有）は、ACL で通るポートが限られる。閉じたポートは時間切れを待つことになるので、ポートはこれだけに絞る。見つからないときは、画面の「ポート」に入れて探す。

初期設定の「サーバー」は必須。アドレスを入れただけでは次へ進めず、接続（`connected`）になってから進める。初期設定を済ませた人のホームには、アドレスが無いとき「サーバーを設定してください」を出す。

アプリが、pinohub に預ける前に自分で持っていたアドレスを、`pinohub://setup?server=<アドレス>` で渡せる。pinohub は、画面で「このアドレスを使いますか」と尋ね、使うと答えたときだけ設定する（リンクだけでは何も変えない）。

## PC

pinohub のデスクトップ版が、設定のフォルダの `pinohub/config.json` に、`{"schema_version":1,"server_url":"http://…"}` を置く（まだ無い）。アプリはこのファイルを読む（pinohub が動いていなくてもよい）。
