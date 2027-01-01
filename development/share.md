# マウスとキーボードの共有

PC のマウスとキーボードで、画面の端から、同じ利用者の他のデバイスを操作する。

## 相手の確認

操作できるのは、自分のデバイスのみ。**サーバーは信じない**: 乗っ取られていても、入力を読んだり送ったりできないようにする。

**自分のデバイス**（`share/devices.rs`）は、tailnet のノードの一覧で、利用者が自分、MagicDNS のドメインが同じ、共有で入ってきたノードでない、tag が無い、もの。自分が `tagged-devices` なら使えない。

- OS の Tailscale: `tailscale status --json`。
- 内蔵のコア: API（`peer show`）。コアの API は自分の利用者を出さないので、**状態ファイル `tailscaled.state`** の、`NodeID` が今の自分と同じプロファイルのログイン名を使う。サーバーの `ready` のログイン名は使わない。

つなぐ先は、利用者が一覧で選んだノード（Stable ID）の、そのときの IP のみ。サーバーから届いた値では変えない。

## 承認と合図（サーバーの `peer`）

各デバイスは、秘密鍵と自己署名の証明書を持つ（PC は `secrets/share.json`）。承認のやり取りで証明書を交換し、相手のものを固定する。`data` の形は `share/signal.rs`。`node` は送る側の Stable ID。

| `share` | 向き | |
| --- | --- | --- |
| `request`（`to`、`cert`） | 操作元 → 操作先 | 相手のサーバー上の ID が分かるまで、接続中のデバイスすべてに送る。`to` が自分のデバイスのみが答える |
| `pending` | 操作先 → 操作元 | 利用者に尋ねている |
| `approved`（`cert`）・`denied` | 操作先 → 操作元 | `approved` は、依頼中の相手のもののみ受け、固定した証明書は差し替えない |
| `removed` | どちらでも | 取り消し |

サーバーは保存も到達の確認もしないので、依頼は返事があるまで送り直す。何度届いても同じ結果にする。

## 接続

操作元から操作先の tailnet の `47824` につなぎ、**互いの証明書を固定した TLS** にする（`share/tls.rs`。認証局も名前の確認も使わず、証明書そのものを比べる。握手の署名の確認は省かない）。中は 1 行ずつ（`share/wire.rs`）。

- 操作元 → 操作先: 下の「子とのやり取り」の行（`enter` の端は、操作先の画面の入る端に直す）と `ping`。
- 操作先 → 操作元: `state ok|shizuku|screen`、`back`、`pong`、`unapproved`。
- 操作が移っている間は 1 秒ごとに `ping` を送り、3 秒何も届かなければ切って手元に戻す。それ以外は 20 秒ごと（50 秒で切る）。

管理は `share/mod.rs` の 1 つのタスク: 端に置いたデバイス、承認の依頼、接続（切れたら間隔を 30 秒まで広げてつなぎ直す。経路が変わればすぐ）、取り込み（今操作できるデバイスの端のみを見る）。

## 端の取り込み（PC）

`app/src-tauri/src/share/capture`。取り込みの部品は [lan-mouse](https://github.com/feschber/lan-mouse) の `input-capture`（Linux は layer-shell、Windows は低レベルフック）。公開された 0.5.0 には、取り込みが終わらない不具合の修正が無いので、git の版を固定して使う。

- **別のプロセス**: Pinohub のバイナリを `--share-capture` で起動する。固まった取り込みは、プロセスが終わるまで入力を持ち続けるため。子は、主のループが 3 秒止まると自分で終わる。親は、3 秒何も言わない子を終わらせる。
- **戻るキー**: Meta+Shift+Esc は子の中で処理する。相手や親が固まっていても戻れる。利用者は変えられない。
- **ボタンを押したまま端に来た場合**（Windows）: すぐ返す。相手はボタンを押したことを受け取っていないため。Linux は、ドラッグの間はコンポジターが端にポインターを渡さない。
- **配列**: 越えるたびに調べる。Linux は KDE の D-Bus `org.kde.keyboard`（動いているプログラムには、取り込みからは切り替えが伝わらない）。Windows は、P の右のキーが `@` なら JIS。
- **Windows の半角/全角・カタカナひらがな・英数**（JIS）: 離したイベントが来ないので、押したときに、押すと離すを送る。
- **入る高さ**: Windows はポインターの位置を送る。Wayland は、ポインターがどこから出たかを教えないので、送らない。

### 子とのやり取り（1 行ずつ）

| 向き | 行 |
| --- | --- |
| 親 → 子（stdin） | `sides <端,...>`（見る端。空なら無し）、`release`。stdin が閉じると終わる |
| 子 → 親（stdout） | `ready`、`alive`（1 秒に 2 回）、`error <理由>`、`enter <端> [<端に沿った位置 0〜1>]`、`leave` |
| 〃（`enter` と `leave` の間。相手にそのまま渡す） | `layout jis\|us`、`key <Linux のキー番号> <0\|1>`、`btn <番号> <0\|1>`、`move <dx> <dy>`、`wheel <軸> <1/120 ノッチ>` |

## Android の受け側

`app/src-tauri/plugins/hub/android/src/main/java/dev/pinohub/hub/share`。

- **仮想のマウスとキーボード**（`VirtualInput`）: Shizuku で shell の権限のプロセスを起動し（`app_process`）、`/dev/uhid` に書く。キーボードは JIS と US の 2 つを作り、操作元の配列の方に送る（配列は HID の国の番号から選ばれる）。作り直さずに切り替わる。キーボードを作ると前面のアプリが作り直されるので、最初に移ったときに作り、操作元との接続が切れるまで残す。
- **入る場所**: 仮想のマウスは相対の移動のみなので、入る端に向けて大きく動かしてから、少し内側に戻す。
- **戻る端**（`EdgeService`）: ユーザー補助の重ね表示で、入った端に 1 px の帯を置く。ステータスバーより上に出て、他のアプリが隠せない。画面の内容を読む権限は取らない。サービスは、接続がある間のみ Shizuku で有効にする（`AccessibilitySetting`。他のサービスは変えない）。用の無いときに有効になっていたら、自分で無効にする。ボタンを押している間（ドラッグ）は戻らない。
- **キーボードの配列**: Gboard の無いデバイスのために、JIS と US の配列を配る（`res/xml/pinohub_keyboard_layouts.xml`。JIS は [JapaneseKeyboard](https://github.com/3pino/JapaneseKeyboard) のもの）。
- **1 つの操作元**（`ShareSession`）: 上をまとめる。操作されている間は通知「「○○」が操作中」を出す。Shizuku が止まったら、操作元に返す。

## 試験

- `ShareInputTest`・`AccessibilitySettingTest`（Android の単体試験）: HID の報告と、ユーザー補助の一覧の編集。
- `app/src-tauri/tests/share_capture.rs`: 画面の無い KWin の中で、子を起動し、`org_kde_kwin_fake_input` で端を越えて、出る行を確かめる。`scripts/share-capture/run.sh` で動かす（CI でも動く）。起動中のデスクトップには使わない。
