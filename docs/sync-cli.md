# Pinohub Sync の CLI（`3pino-works sync`）

最終更新: v0.3.23-beta.2

Pinohub Sync の画面の操作を、ターミナルから行います。起動中の Windows・Linux の Pinohub が必要です。ウィンドウを閉じていても使えます。CLI の表示は英語です。

## 一覧

```console
$ 3pino-works sync list
app-settings: up to date, last sync 2026-12-30 14:00
  ~/.3pino-works
notes: up to date, last sync 2026-12-30 14:00
  ~/notes → public/notes
photos: not on this device
  public/photos
```

`3pino-works sync` も同じ一覧を表示します。

## コマンド

`<フォルダ>` は一覧の名前か、`public/…` の場所です。アプリの設定は `app-settings` です。どのコマンドも `--json` を指定できます。

| `3pino-works sync` に続けて指定 | 内容 |
| --- | --- |
| `list` または（なし） | 一覧 |
| `show [<フォルダ>]` | 状態、設定、デバイス（省略時はすべてのフォルダ） |
| `add <パス> [--share <場所>]` | 追加 |
| `download <フォルダ> [<パス>]` | ダウンロード |
| `app-settings` | アプリの設定の開始 |
| `now [<フォルダ>]` | 今すぐ同期して、終わるまで待つ。同期できないファイルのみが残った場合は、そこで終了する（終了コード `1`） |
| `pause <フォルダ>`・`resume <フォルダ>` | 一時停止と再開 |
| `remove <フォルダ> [--all]` | このデバイスで解除（`--all` は全デバイス） |
| `policy <フォルダ> [manual\|latest]` | 競合したとき |
| `confirm <フォルダ> [apply\|undo]` | 確認が必要な変更の表示、反映、元に戻す |
| `conflicts <フォルダ> [<ファイル>]` | 競合の一覧と内容 |
| `resolve <フォルダ> <ファイル> current\|other\|both` | 競合で残す内容の選択 |
| `problems <フォルダ>` | 同期できないファイル |
| `history <フォルダ> [<履歴ID> [<ファイル>]]` | 履歴、変更のファイル、差分 |
| `undo <フォルダ> <履歴ID> [<ファイル>]` | 変更の取り消し |
| `rollback <フォルダ> <履歴ID>` | この時点を復元 |
| `versions <フォルダ> [<ファイル>]` | ファイルの版 |
| `restore <フォルダ> <ファイル> <版ID>` | 以前の版に戻す |
| `exclude <フォルダ>` | 対象外の指定 |
| `exclude <フォルダ> add\|remove <指定>…` | 指定の追加と削除 |
| `exclude <フォルダ> set <ファイル>\|-` | 指定全体の置き換え（`-` は標準入力） |
| `exclude <フォルダ> reset` | 指定を初期値に戻す |

指定の書き方は画面と同じです（例: `photos/`、`android: videos/`、`this: cache/`）。

## 値を省略した場合

値を省略すると、指定できる値と、次に実行するコマンドの例を表示します。名前が違う場合も同じです。

```console
$ 3pino-works sync pause
error: give a folder
Folders on this device:
  app-settings  up to date
  notes  up to date
Example: 3pino-works sync pause app-settings
```

| 値 | 表示するコマンド |
| --- | --- |
| `<フォルダ>` | `list`（`download` は、このデバイスに未追加のフォルダ） |
| `<履歴ID>` | `history <フォルダ>` の 1 列目 |
| `<版ID>` | `versions <フォルダ> <ファイル>` の 1 列目 |
| `<ファイル>` | `versions <フォルダ>`、`conflicts <フォルダ>`、`history <フォルダ> <履歴ID>` |

## 追加とダウンロード

`add`・`download` は `--exclude <指定>` で対象外を足せます。内容が違うファイルがある場合は、`--differ download`（共有の内容）か `--differ upload`（このデバイスの内容）を指定します。`app-settings` の `--differ` も同じです。

```sh
3pino-works sync add ~/notes
3pino-works sync add ~/work --share documents/work --exclude node_modules/
3pino-works sync download photos ~/Pictures/photos
```

## 確認

`add`・`download`・`app-settings`・`remove`・`confirm` の `apply` と `undo`・`undo`・`rollback` は、内容を表示して `[y/N]` で確認します。`--yes` を付けると、確認せずに実行します。削除したファイルを戻すのみの `confirm` の `undo` は、確認しません。

入力できない場合（スクリプト、AI、`--json`）は、内容を表示して、何もせずに終了します。実行するには `--yes` を付けます。

## 終了コード

| コード | 意味 |
| --- | --- |
| `0` | 成功 |
| `1` | 失敗（確認が無く実行しなかった場合を含む） |
| `2` | 引数の誤り（値の省略を含む） |
| `3` | Pinohub が起動していない |

Linux では、Pinohub と CLI の `XDG_RUNTIME_DIR` が同じである必要があります。
