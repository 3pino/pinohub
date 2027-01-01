# 開発者 CLI（`3pino-works dev`）

最終更新: v0.3.27

起動中の Windows・Linux のデスクトップ版 3pino Works アプリを、ターミナルから操作します。

Windows では、インストーラーが PATH に追加する `3pino-works.exe` が `3pino-works` として動きます。アプリ本体とは別のファイルです。

> アプリの起動中は、同じデバイスであなたが動かす他のプログラムも、アプリを操作して内容を取得できます。

## 対象アプリ

`pinohub`・`disnans`・`fixplor`・`offsave`・`kakiume`（Kakiume ツール）・`hastrok`

## コマンド

```sh
3pino-works dev <アプリ> screenshot [PATH]
3pino-works dev <アプリ> mobile [on|off]
3pino-works dev <アプリ> dom <SELECTOR> [--all] [--text | --inner | --attr <NAME> | --css <PROP> | --count]
3pino-works dev <アプリ> eval <CODE>
3pino-works dev <アプリ> logs
```

各コマンドで `--json` を指定できます。Pinohub のウィンドウを閉じてトレイに常駐している間は、ウィンドウを開かずエラーを返します。

### screenshot

```sh
3pino-works dev pinohub screenshot              # pinohub-20260101-120000.png
3pino-works dev disnans screenshot theme.png    # 既存のファイルは上書き
```

アプリの画面を PNG で保存し、パスを表示します。

### mobile

```sh
3pino-works dev pinohub mobile on     # 幅に関係なくモバイルの表示
3pino-works dev pinohub mobile off    # 幅で決まる表示に戻す
3pino-works dev pinohub mobile        # on / off
```

ウィンドウの大きさは変わりません。`--json` は `forced` と `is_mobile` を返します。モバイル表示に対応していないアプリはエラーを返します。

### dom

```sh
3pino-works dev pinohub dom main
3pino-works dev disnans dom '.message .author' --all --text
3pino-works dev pinohub dom 'a' --attr href
3pino-works dev disnans dom html --css --accent
3pino-works dev pinohub dom button --count
```

| オプション | 内容 | 既定 |
| --- | --- | --- |
| `--max-depth N` | 子孫をたどる深さ（0〜128。outerHTML と `--inner`） | 上限なし |
| `--max-bytes N` | 出力の上限（1〜2097152 バイト） | 131072 |
| `--limit N` | `--all` の要素数の上限（1〜200） | 20 |

パスワードやトークンらしい値は `[REDACTED]` になります。

### eval

```sh
3pino-works dev pinohub eval '1 + 2'
3pino-works dev pinohub eval 'const n = 2; return n * 3;'
echo 'document.title' | 3pino-works dev pinohub eval -
```

式はその値が結果になります。複数の文は `return` で値を返します。Promise は完了を待ちます。待つ時間は `--timeout-ms`（100〜30000、既定 5000）で、時間切れのあともコードは動き続けることがあります。結果と例外は伏せ字にしません。

### logs

```sh
3pino-works dev offsave logs
```

起動してからの警告とエラーを、新しいものから最大 200 件保持して表示します。Disnans はプラグインの `console.log` も表示します。URL の認証情報と秘密らしいパラメータ、`Bearer` のトークン、JWT は `[REDACTED]` になり、それ以外はそのまま表示します。ログを保持しない版のアプリはエラーを返します。

## 終了コード

| コード | 意味 |
| --- | --- |
| `0` | 成功 |
| `1` | 失敗（一致なし、撮影の失敗、ウィンドウ未表示、モバイル非対応、コードの例外など） |
| `2` | 引数や CSS セレクターの誤り |
| `3` | アプリが起動していない、未対応の版、応答がない、処理中 |

Linux では、アプリと CLI の `XDG_RUNTIME_DIR` が同じである必要があります。Windows でアプリを管理者として実行している場合（UAC が無効な環境を含む）は、接続できません。
