# 診断ログ

最終更新: v0.3.21

不具合を調べるためのログと、そのレポート。画面は「設定」→「アプリについて」→「診断ログ」（PC・Android）。全アプリ共通の部品（tauri-kit の `tauri-plugin-diag`、app-kit-web の `diag`）を使い、Pinohub の分のみを足す。

## 画面

- 開いただけではレポートを作らない。「作成」を押すと作り、伏せ字にした後の全文を出す
- 「サーバーに送信」（サーバーが設定済みで、受け付けるとき）: 3pino Works Server（`POST /pinohub/api/reports`）。送った本人のみが見られ、30 日で消える
- 「保存」（PC。ダウンロードのフォルダに `pinohub-log-<日時>.txt`）・「共有」（Android）・「コピー」: サーバーに接続できないときも使える
- 右上のゴミ箱: ログを削除する。開いた直後も、作成中も押せる（作成中のレポートは捨てる）
- Windows の PC の「拡張画面の診断」: 拡張画面の遅れを測る（[display.md](display.md#拡張画面の診断)）。「開始」を押したときのみ動き、「中止」で止まる。行には、準備の段階、「診断中」、「完了」、できなかった理由を出す。終わると、作ってあるレポートを再作成する
- Android の「通信テスト」「外部 IP アドレス」: レポートとは別のボタン。通信できないときは時間がかかるので、レポートを作るたびには実行しない。レポートには直近の結果と時刻が入る
  - 片方の確認中は、両方のボタンを押せない（レポートの再作成中に終わった方の結果は、入らないため）。確認が終わると、作ってあるレポートを再作成する
  - 「通信テスト」の行には、成功なら確認した対象（「直接接続: 成功」など）、失敗なら失敗した対象を出す（`NetProbe.summary`）。対象は次の 3 つ
    - 直接接続: Pinohub 自身の既定の経路の DNS・TCP・UDP・HTTPS。同じ項目の宛先がすべて失敗したときに、項目の名前を出す。Pinohub は自分の VPN と AdGuard の対象外なので、他のアプリの経路ではない。経路が VPN のときは「VPN 経由」と書く
    - AdGuard VPN（使う設定のとき）: SOCKS5 が応答して、認証が通るか（接続確認と同じ `Checks.probeExit`）
    - Pinohub 経由（コアの動作中）: Pinohub のプロキシを通して `api.ipify.org` を取得できるか。AdGuard が送るアプリの通信と同じ経路。外部 IP の確認と同じ宛先で、接続確認は他のアプリの通信に数えない
  - tailnet、AdGuard の設定、停止中のコアは、通信テストでは確認しない（ホームの「接続確認」と状態に出る）。IPv6 と、他の経路の結果は、本文のみ

## 秘密を入れない

認証キー・ノードの鍵・API の秘密・クリップの中身・送ったファイルの名前は、ログにもレポートにも入れない。

- ログに書くとき: クリップの中身とファイル名は渡さない。例外は型の名前とスタックのみ。メッセージには、入力が引用されることがある（`org.json` は読めなかった文章を丸ごと出す）。ファイル名が入ることもある。メッセージを書くのは、そのどちらもないと分かる場所のみ（`AppLog` の `withMessage`）
- 伏せ字は 2 段。tauri-kit がキー名（`auth_key`・`password`・`secret` など）と既知の形（`tskey-`・`privkey:`・Tailscale のログインの URL）で消す。Pinohub の `mask`（PC は `src/diag/mask.rs`、Android は `diag/DiagMask.kt`）が、使っている秘密の値そのもの、`nodekey:` などの鍵、別のコントロールサーバーの URL の下のパス（ログインの URL。形を問わない）と `/register/…` を消す
- 出口（AdGuard VPN）のユーザー名は、値では消さない。短い普通の語（`pino`・`user` など）だと、ログのほかの語が欠ける。設定を出す所では、キー名（`username`）で消える
- コアが書くログ（`core.log` など）はそのまま残り、レポートに入れるときに消す。切り詰める前に消す（途中で切れた秘密は見つからない）
- 秘密の値を持つのは、PC では Pinohub のプロセス（`diag::remember_secret`）、Android ではコアのプロセス。Android の画面のプロセスは、コアが伏せ字にしたものを受け取る

## 間引き

ログの書き手（Kotlin の `NativeLog`、Rust の `app.log`）は、直前に書いたのと同じ行を、しばらく書かずに回数のみ数える。状態の変化を書く行は、この対象にしない: 行の終わりにプロセスごとの連番（`#12`）を付けて、毎回違う行にする。

- Android: `AppLog.i`・`w`・`e` に `change = true`
- PC: `diag::info_change`・`warn_change`

対象は、接続と切断、回線の切り替え、コアの起動と停止、VPN の取り消し、コピーの送信と非送信、拡張画面の状態。何度も繰り返すほかの行には付けない。どちらも、10 秒に 60 行を超える分は書かない。

サーバーへの接続の切断は、つなげ直しのたびには書かない（[push.md](push.md#つなぎ方pushpushclientkt)）。

## 場所

| 場所 | 中身 |
| --- | --- |
| PC `~/.3pino-works/pinohub/app/logs/` | `app.log`（Pinohub と画面）、`crash.log`（Rust の panic）。コアと拡張画面のログも同じ所（[data.md](data.md)） |
| Android `files/3pino-works/pinohub/logs/` | `app.log`（画面のプロセスの Rust と WebView）、`native.log`（Kotlin。各プロセス。行に `[core]`・`[ui]`・`[sync]`）、`crash.log`（捕まえなかった例外）、`core.log`・`core.prev.log`・`core.lost.1〜3.log` |
| Android `files/3pino-works/pinohub/secrets/libbox/` | `crash_reports/`（[tunnel.md](tunnel.md#常駐が落ちるとき)） |
| Windows `%ProgramData%\Pinohub\core\` | 管理者権限のコアのログ（読むのみ） |
| Windows `C:\VirtualDisplayDriver\Logs\` | 仮想ドライバーのログ（読むのみ） |

PC で以前のフォルダのまま動いているとき（移行の失敗）は、`app.log` は `~/.3pino-works/pinohub/app/logs/`（作れなければ `<設定のフォルダ>/pinohub/logs/`）に書き、コアと拡張画面のログは今ある場所から読む。Android では、コアのログとクラッシュの記録が `files/tunnel/` になる。移行直後は、旧 `core.log` を前回のコアのログとしてレポートに入れる。移行前の他のログとクラッシュの記録は入らない。

## レポートの中身と大きさ

全体で 384 KiB まで。ログはどれも末尾（新しい方）を入れる。

| 部分 | PC | Android |
| --- | --- | --- |
| アプリと状態（`context`） | OS、データの場所、`settings.jsonc` を読めるか、tailnet とサーバーの状態（ログインの URL は除く） | コアと関連アプリの版、データの場所、設定（認証キーは長さのみ）、VPN、定期ジョブ、サーバーの状態 |
| `app.log` | 64 KiB | 64 KiB |
| コアのログ | 今回 48、前回 16、標準エラー 16。管理者権限: 今回 32、前回 12、標準エラー 12・8 | 今回 48、前回 16、予期せず終わった回 12×3 |
| ほかのログ | `display.log` 48、`display.prev.log` 16、`display-measure.log` 32（直近の診断の結果。[display.md](display.md#拡張画面の診断)）、仮想ドライバー 16（デバッグの行を除く） | `native.log` と、その前の 1 本（各 128） |
| 追加の部分 | 「sync」（同期フォルダの状態と件数。名前とパスは入れない）、「extra screen」（`display/diagnose.rs`） | 端末の状態と終了の理由（tauri-kit）、コアの「Pinohub Clip」「config」「connection test」「device and networks」「external IP」「processes and memory」「status」「threads」、`crash_reports/` の新しい 3 件 |

超えるときに削る順:

1. ログを大きいものから、古い方を削る（Android はまず `native.log` の 2 本）。`app.log` は削らない
2. それでも超えるときは、追加の部分の後ろを、続けて「アプリと状態」を削る
3. 最後に、クラッシュの記録と `app.log`

PC の「extra screen」に入るもの: 使用中の状態とオプション、ドライバー、モニター、adb のデバイス、Windows の記録（ディスプレイのアダプター、タスク `On`・`Off` の最後の実行、システムとアプリケーションのイベントログの 3 日分）、`LiveKernelReports` の 14 日分のダンプ（停止コード。管理者でないと読めない）。グラフィックスが固まって `Win` + `Ctrl` + `Shift` + `B` で戻すと、`WATCHDOG` のダンプ（`0x1A8`・`0x1B8`）が残るので、いつ固まったかが分かる。各部分に時間の制限があり、応答しない部分はそう書いて先へ進む。

Android の部分は、画面のプロセスが `CoreProvider` でコアに頼む（`diag/DiagReport.kt`・`diag/DiagBridge.kt`、Rust は `src/diag/android.rs`）。コアが応答しない部分は `(timeout)` や `(read failed: …)` になり、ほかは作れる。

## 削除

- PC: `app.log` などと、前回のコアと拡張画面のログ（`*.prev.log`）を消し、今回のログは空にする。管理者権限のコアと仮想ドライバーのログは、管理者のみが書けるので残る
- Android: `app.log`・`native.log`・`crash.log`、前回と予期せず終わった回のコアのログ、`crash_reports/`、通信テストと外部 IP の結果を消し、`core.log` は空にする。移行した後は、旧 `files/tunnel/` のコアのログとクラッシュの記録も消す。Android が覚えている終了の理由は残る
