# 保存するファイル

最終更新: v0.3.27

Pinohub が設定とファイルを置く場所。PC の実装は `app/src-tauri/src/data/`、Android は `app/src-tauri/plugins/hub/android/src/main/java/dev/pinohub/hub/data/`（`DataFolder`）。

## PC

### 置き場所

`~/.3pino-works/pinohub/`（Windows は `%USERPROFILE%\.3pino-works\pinohub\`。`THREEPINO_WORKS_HOME` で親のフォルダを変える）。

| 場所 | 中身 |
| --- | --- |
| `settings.jsonc` | `server_url`・`beta`・`onboarded`・`tunnel`（`hostname`・`controlUrl`）・`display` |
| `app/secrets/` | `tunnel-auth.json`（認証キー）、`core.json`（コアの設定。認証キーを含む）、`tailscale-state/`（ノードの状態） |
| `app/local/` | `device.json`（`device_id`・`autostart`・`started_version`）、`state.json`、`window-state.json`、`core.pid`、`migration-state.json`、`sync/`（Pinohub Sync の `folders.json`、「アプリの設定」の `app-settings.json`、フォルダごとの状態の DB `state/`） |
| `app/cache/` | `downloads/`、`core/`（コアの作業フォルダ） |
| `app/tools/display/` | adb・ffmpeg |
| `app/logs/` | `app.log`・`crash.log`・`core.log`・`core.prev.log`・`core.stderr.log`・`display.log`・`display-measure.log`・`display-last-error.txt`（[diagnostics.md](diagnostics.md)） |

起動のときに、一番上にある `secrets/`・`local/`・`cache/`・`tools/`・`logs/` を `app/` に移す（`data::move_into_app`）。他のプロセスが使っている間は移さない。移せないものは今の場所で使い、次の起動で移す。

`%ProgramData%\Pinohub\`、`C:\VirtualDisplayDriver\`、ソケットとパイプは、このフォルダの外のまま。

`PINOHUB_CONFIG_DIR`（絶対パス）を指定すると、新旧の設定のフォルダが両方ともそのフォルダになる。

### settings.jsonc

- 手で編集して保存すると、すぐに反映する。コメントは残る。
- 読めないファイルは上書きしない。最後に読めた値で動き、画面に「設定ファイルを読み込めません」を出す。
- 使えない値（真偽値でない `beta`、`http://` でも `https://` でも始まらない `server_url`・`controlUrl` など）のキーは、最後に読めた値にする。
- 認証キーは書かない。

### 旧版からの移行

起動して、二重起動でないと分かったあとに、1 回だけ行う。

1. 前の版が残したコアを止める。
2. `<設定のフォルダ>/pinohub/config.json` を分け、`tunnel/tailscale/`（ログを除く）とともに写す。すべて置けたときのみ、`app/local/migration-state.json` に記録する。
3. 失敗したら、その回は今までの場所で動く。次の起動でもう一度行う。

移行した起動では、旧 `config.json` と `tunnel/` を変えない。壊れた `config.json` は移行せず、上書きもしない。ダウンロード、ツール、ログは写さず、新しい場所に作り直す。

### 古い場所の削除

移行の次の起動から、古い場所のファイルを削除する。ゴミ箱は使わず、画面には何も出さない。条件は tauri-kit の `app_paths::old`、対象は `data/cleanup.rs`。

| 場所 | 削除するもの |
| --- | --- |
| `<設定のフォルダ>/pinohub/` | `config.json`、`config.json.tmp`、`logs/` |
| `<設定のフォルダ>/pinohub/tunnel/` | `config.json`、`tailscale/`、`core.pid`、コアのログ |
| `<キャッシュ>/pinohub/` | `downloads/` |
| `<ローカルデータ>/pinohub/display/` | `adb/`、`ffmpeg/`、その zip と展開の途中のフォルダ、ログ |
| `<設定のフォルダ>/dev.pinohub.app/` | `.window-state.json` |

- 表のもののみを削除する。空になったフォルダも削除する。`Taildrop/` は空の場合のみ。
- Windows の `%LOCALAPPDATA%\pinohub\` はインストール先なので残る。
- 次の場合は何も削除しない。
  - 移行の記録がない、またはこの起動で移した。
  - 古いノードの状態を取り込めない。
  - `THREEPINO_WORKS_HOME` か `PINOHUB_CONFIG_DIR` がある。
- ホームフォルダの外のファイルと、リンクやジャンクションの先は削除しない。新しいフォルダの中のリンクやジャンクションが指すものも削除しない。
- `config.json` と `tunnel/config.json` は、`settings.jsonc` が読めない場合と、`config.json` の `device_id` が新しい方にない場合は残す。
- `config.json` の認証キーが新しい方にない場合は、新しい方の tailnet がログイン済みのときのみ削除する。`tunnel-auth.json` が読めない場合は残す。
- `tunnel/tailscale/` は、古い方にログインがあるのに新しい方にない場合は残す。
- 削除を始めるときに `app/local/old-places.json` を書き、その後は古い場所の内容を取り込まない。
- 削除できなかったものは次の起動で削除する。件数は診断ログに残る。

### 旧版との併用

- 旧版は、旧 `config.json` と `tunnel/` のみを読み書きする。新版は、移行のあと旧 `config.json` に書かない。
- 旧版に戻してログインし直したあと、新版を起動すると、ノードの状態のみを取り込む。旧版で変えた設定は取り込まない。古い場所の削除を始めた後は、状態も取り込まない。
- 削除の後に、PC は 0.3.19 以前、Android は 0.3.15 以前に戻すと、tailnet のログインと認証キーの入力がやり直しになる。PC の 0.3.15 以前は、設定もやり直しになる。
- コアの PID は `app/local/core.pid` に書く。

## Android

### 置き場所

`files/3pino-works/pinohub/`。

| 場所 | 中身 |
| --- | --- |
| `settings.jsonc` | `server_url`・`beta`・`onboarded`・`tunnel`（秘密でない項目）・`display`・`copy_auto_send` |
| `secrets/` | `tunnel-auth.json`（認証キー、AdGuard VPN のユーザー名とパスワード、自動化のパスワード）、`tailscale-state/`（ノードの状態）、`libbox/`（コアの作業フォルダ。コアに渡した設定とクラッシュの記録） |
| `local/` | `sync/`（同期フォルダの一覧と状態。[sync.md](sync.md)）、`device.json`（`device_id`・`autostart`・`sync_mobile`）、`state.json`（前回そろえた値と、旧フォルダのログインのダイジェスト）、`core.running`、`migration-state.json` |
| `logs/` | `app.log`・`native.log`・`crash.log`・`core.log`・`core.prev.log`・`core.lost.N.log` |

どちらの場所で動いているかは、診断ログのレポートの `data:` の行で分かる。

### SharedPreferences と正本

- 正本はファイル。`pinohub-tunnel` と `pinohub-copy` には設定の写しを持ち、アプリは写しを読む。サービス、レシーバー、`LinkProvider`、ログの秘密を消す処理が、プロセスの開始直後に読むため。
- 認証キー、AdGuard VPN のユーザー名とパスワード、自動化のパスワードの写しは、`pinohub-secrets` に持つ。
- コアのプロセスの開始時、画面が設定を読むときと保存したときに、1 項目ずつそろえる。前回そろえた後に写しが変わった項目は写しの値（画面で保存した値、旧版で変えた値）、他はファイルの値にする。前回の値が分からない項目も写しの値にする。
- ファイルの使えない値は、そのまま残して写しの値を使う。JSON として読めないファイルは、写しから作り直す（`settings.jsonc` と `device.json` は `.broken-<時刻>` に残す）。
- 写しのみに持つ値: `wantRunning`、受信した番号（`push_last_seq`）、回復の状態、終了の理由、通信テストの結果、受け渡し中の共有とサーバーのアドレス。

### 共有ストレージのコピー

全ファイルへのアクセスの許可があるときは、`/storage/emulated/0/.3pino-works/pinohub/settings.jsonc` に `settings.jsonc` のコピーを置く（Android 11 以降。`data/SharedCopy.kt` と tauri-kit の `tauri-plugin-shared-settings`）。2 つを比べてそろえる方法は tauri-kit の README。

- コピーするのは、`onboarded` を除く `settings.jsonc` の項目。`secrets/`・`local/`・`logs/` はコピーしない。
- 取り込む値は、画面で保存できる値のみ（`DataFolder.sharedSpec`）。項目を足すときは `ITEMS` に足す。
- そろえるのは、コアのプロセスの開始時、画面を開いたときと戻ったとき（`sync_settings`）、画面で保存した後。
- 取り込んだ値は、画面で保存したときと同じように反映する（接続先が変われば接続し直し、tailnet の設定が変わればサービスを再起動する）。VPN の同意が必要な変更でまだ同意が無い場合は再起動せず、画面からの次の起動で反映する。

### 旧版からの移行

コアのプロセス（`dev.pinohub.app`）の開始時に、`Hub.init` で 1 回だけ行う。`CoreProvider` の作成時に走るので、サービス、レシーバー、画面の呼び出しより先に終わる。画面のプロセス（`:ui`）は `CoreProvider` を通して読むのみで、ファイルを触らない。

1. ノードの状態（`files/tunnel/tailscale/`。`tailscaled.log*.txt` を除く）を一時フォルダに写し、`secrets/tailscale-state/` に改名する。
2. 写しから、`secrets/tunnel-auth.json`・`local/device.json`・`settings.jsonc` の順に書く。
3. `local/state.json` と `local/migration-state.json` を書く。

途中で失敗した回は、`files/tunnel/` のまま動き、次にコアのプロセスが始まるときにもう一度行う。`SharedPreferences` の秘密でない値は消さない。ログとクラッシュの記録は写さない。

`pinohub-tunnel` にある秘密の値は、コアのプロセスの開始時に `pinohub-secrets` へ移し、`pinohub-tunnel` からは消す。旧版に戻して書かれた値も同じ。空の値は、移してある値を消さない（移行の後はファイルの値を使う）。

旧版に戻してログインし直したときは、次の開始時にノードの状態を取り込む。旧フォルダのログイン（`tailscaled.state` の `profile-` の項目）が前回と違い、使用中の状態より新しい場合のみです。古いフォルダの削除を始めた後は取り込まない。

### 古いフォルダの削除

移行の次にコアのプロセスが始まるときから、`files/tunnel/` のファイルを削除する（`data/OldFiles.kt`）。

- 削除するもの: ノードの状態、コアに渡した設定、ログ、クラッシュの記録、libbox の作業ファイル（`cache.db` など）。`Taildrop/` は空の場合のみ。空になった `files/tunnel/` も削除する。
- 移行の記録が読めない、この開始で移した、古いノードの状態を取り込めない場合は何も削除しない。リンクの先は削除しない。
- コアに渡した設定は `settings.jsonc` と `secrets/tunnel-auth.json` が読める場合のみ、ノードの状態は古い方のログインが新しい方にもある場合のみ削除する。
- 削除を始めるときに `local/old-places.json` を書く。

### バックアップとデバイス間の移行

次は、Auto Backup とデバイス間の移行の対象にしない（`res/xml/pinohub_data_extraction_rules.xml`・`pinohub_backup_rules.xml`）。

- `files/tunnel/`・`secrets/`・`local/`・`logs/`: ノードの鍵が別のデバイスに写ると 2 台が同じノードになり、コアのログには接続先が残る。
- `pinohub-secrets`: 認証キーとパスワード。
- `adguard_settings_pinohub.zip`: 自動化のパスワードを含む。アプリのフォルダに保存するのは Android 9 以下のみ。

復元と移行の後は、Tailscale へのログインと、AdGuard VPN のユーザー名とパスワード、自動化のパスワードの入力が必要。
