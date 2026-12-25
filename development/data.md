# PC のファイル

最終更新: v0.3.16-beta.7

Windows と Linux の Pinohub が、設定とファイルを置く場所。実装は `app/src-tauri/src/data/`。

## 置き場所

`~/.3pino-works/pinohub/`（Windows は `%USERPROFILE%\.3pino-works\pinohub\`。`THREEPINO_WORKS_HOME` で親のフォルダを変える）。

| 場所 | 中身 |
| --- | --- |
| `settings.jsonc` | `server_url`・`beta`・`onboarded`・`tunnel`（`hostname`・`controlUrl`）・`display` |
| `secrets/` | `tunnel-auth.json`（認証キー）、`core.json`（コアの設定。認証キーを含む）、`tailscale-state/`（ノードの状態） |
| `local/` | `device.json`（`device_id`・`autostart`・`started_version`）、`state.json`、`window-state.json`、`core.pid`、`migration-state.json` |
| `cache/` | `downloads/`、`core/`（コアの作業フォルダ） |
| `tools/display/` | adb・ffmpeg |
| `logs/` | `app.log`・`crash.log`・`core.log`・`core.prev.log`・`core.stderr.log`・`display.log`・`display-last-error.txt`（[diagnostics.md](diagnostics.md)） |

`%ProgramData%\Pinohub\`、`C:\VirtualDisplayDriver\`、ソケットとパイプは、このフォルダの外のまま。

`PINOHUB_CONFIG_DIR`（絶対パス）を指定すると、新旧の設定のフォルダが両方ともそのフォルダになる。

## settings.jsonc

- 手で編集して保存すると、すぐに反映する。コメントは残る。
- 読めないファイルは上書きしない。最後に読めた値で動き、画面に「設定ファイルを読み込めません」を出す。
- 使えない値（真偽値でない `beta`、`http://` でも `https://` でも始まらない `server_url`・`controlUrl` など）のキーは、最後に読めた値にする。
- 認証キーは書かない。

## 旧版からの移行

起動して、二重起動でないと分かったあとに、1 回だけ行う。

1. 前の版が残したコアを止める。
2. `<設定のフォルダ>/pinohub/config.json` を分け、`tunnel/tailscale/`（ログを除く）とともに写す。すべて置けたときのみ、`local/migration-state.json` に記録する。
3. 失敗したら、その回は今までの場所で動く。次の起動でもう一度行う。

旧 `config.json` と `tunnel/` は消さない。壊れた `config.json` は移行せず、上書きもしない。ダウンロード、ツール、ログは写さず、新しい場所に作り直す。

## 旧版との併用

- `server_url` を変えると、旧 `config.json` にも書く（更新していないアプリが読む）。
- 旧版は、旧 `config.json` と `tunnel/` のみを読み書きする。旧版に戻して使ったあと、新版を起動すると、旧版で変わった項目とノードの状態を取り込む。変わっていない項目は、新しい側の値を使う。`tunnel` の `hostname`・認証キー・`controlUrl` は、1 つずつ比べる。
- コアの PID は `local/core.pid` に書く。旧 `tunnel/` があるときはそこにも書き、残ったコアを旧版も止められるようにする。
