# 拡張画面（display）

USB で接続した Android デバイスを、PC の拡張画面にする。映像は PC からデバイスへ、タッチはデバイスから PC へ、USB のケーブルだけを通る。サーバーと tailnet は通らない。

対応する PC は Windows。Linux（Wayland）は次。

## 流れ

1. PC の Pinohub が、仮想モニターを 1 つ作る。形は、デバイスがいま持っている向きの画面（`adb shell dumpsys display` の `mOverrideDisplayInfo`。読めなければ `wm size`）。縦向きなら縦長のモニターになる。大きさは、その画面の「解像度」の設定（100・75・50%）倍。長辺は 2560 まで、モニターは 60 Hz。縦横を入れ替えた形も、ドライバーの設定に足しておく。
2. ffmpeg の `ddagrab`（Desktop Duplication）が、そのモニターを GPU 上で取り込み、H.264 にして標準出力へ出す。エンコーダは NVENC・AMF・QSV・x264 の順に、使えるものを選ぶ。
3. PC は 127.0.0.1 の空いたポートで待ち、`adb reverse` でデバイスの同じポートを PC につなぐ。`adb shell am start` で、デバイスの `DisplayActivity` を開く。
4. `DisplayActivity` が PC へ接続し、自分が縦か横かを伝える。PC は、モニターがその向きでなければ、縦横を入れ替えた形にする。映像は MediaCodec で表示する。タッチは PC へ返り、マウスの操作になる。
5. デバイスを回すと、デバイスが新しい向きを伝える。PC は、モニターをもう一方の形にし、取り込みを始め直して、`CONFIG` を送り直す。

終了（スイッチを切る・ケーブルを抜く・デバイスで画面を閉じる・Pinohub を終了）で、仮想モニターと `adb reverse` は元に戻る。

## 通信

1 本の TCP。フレームは `種類: u8, 長さ: u32（ビッグエンディアン）, 中身`。

| 向き | 種類 | 中身 |
| --- | --- | --- |
| デバイス → PC | `HELLO`（16） | `[版, 横: u8]`（画面が横長なら 1） |
| デバイス → PC | `ORIENTATION`（18） | `[横: u8]`（デバイスが回って、縦横が変わったとき） |
| PC → デバイス | `CONFIG`（1） | `[版, 幅: u16, 高さ: u16, fps: u8]`（モニターの形が変わるたびに送り直す） |
| PC → デバイス | `VIDEO`（2） | H.264 の 1 枚分（Annex B。先頭にアクセスユニット区切り） |
| デバイス → PC | `TOUCH`（17） | `[動作: u8, 指: u8, x: u16, y: u16]`（x, y は映像の 0〜65535。動作は 0 押す・1 動く・2 離す・3 取り消し） |

PC 側は `app/src-tauri/src/display/protocol.rs`、デバイス側は `DisplayProtocol.kt`。どちらも版は `2`。

映像は、ffmpeg が各ピクチャーの先頭に区切り（NAL 9）を入れる（`h264_metadata=aud=insert`）ので、PC はそこで切って 1 枚ずつ送る。デバイスは、最初の IDR（キーフレーム）から再生する。

## タッチ

| 指 | PC のマウス |
| --- | --- |
| 1 本 | 左ボタン（タップはクリック、なぞるとドラッグ） |
| 2 本で上下 | ホイール（40 px で 1 ノッチ） |

管理者権限で動くウィンドウには、Windows が低い権限の入力を通さないので、操作できない。

## adb と ffmpeg

どちらもインストーラーに入れず、初めて使うときに `%LOCALAPPDATA%\pinohub\display\` へ取る。

- adb: Google の platform-tools。Pinohub 専用のポート（5038）で動かし、Android Studio などの adb（5037）は止めない。
- デバイスを探すとき、adb が何も一覧に出さないまま 4 秒たったら、この adb のサーバーを一度止めて起動し直す。`offline` のまま 10 秒たったときも同じ。起動し直したあとは 15 秒（一覧にあるが準備ができていないときは 25 秒）まで待つ。USB デバッグの許可は 40 秒待つ。
- ffmpeg: BtbN の GPL ビルド（shared）。リリースの `checksums.sha256` と照合する。

## 仮想モニター（Windows）

[Virtual Display Driver](https://github.com/VirtualDrivers/Virtual-Display-Driver)（MIT・署名つき）を使う。ドライバーは版（26.12.3）と SHA-256 を固定する。

ドライバーの装置は、使わないときは無効にしておく。有効のあいだだけ、モニターが 1 つ増える。

- 初回の承認（UAC）: ドライバーのインストール、`C:\VirtualDisplayDriver`（設定の XML）をユーザーが書けるようにする、スケジュールされたタスクの登録。
- タスク `Pinohub Display On`・`Pinohub Display Off`: システムの権限で、装置を有効・無効にする。ユーザーは実行だけできる。スクリプト（`%ProgramData%\Pinohub\display\device.ps1`）は管理者だけが書ける。`Off` はログイン時にも走り、取り残されたモニターを消す。
- 使うたび: デバイスの大きさと、縦横を入れ替えた大きさを XML の `<resolutions>` に足し、`On` を実行する。モニターが 5 秒たってもデスクトップに載らなければ、`DisplaySwitch /extend` で拡張する。載ったら、`ChangeDisplaySettingsEx` で解像度を合わせる。

ドライバーは、装置が始まるときに XML を読む。始まったばかりの装置には、足した解像度が入っているので、`RELOAD_DRIVER` は送らない。送るのは、モニターがすでにあって（取り残し）、XML を変えたときだけ。`RELOAD_DRIVER` は、ドライバーのプロセスを異常終了させ（`mttvdd.dll` のアクセス違反）、モニターは数秒なくなる。実機では、送ったあとに取り込みが `DXGI_ERROR_ACCESS_LOST` で終わった。送らずに始めた 3 回は、2.2〜2.6 秒でモニターが載り、XML に足したばかりの解像度に変えられ、異常終了は 0 回だった。

取り込みが始まったあとに ffmpeg が `AcquireNextFrame failed: 887a0026`（`DXGI_ERROR_ACCESS_LOST`）で終わったときは、モニターを作り直し（あれば何もしない）、取り込みを始め直す。続けて 3 回まで。30 秒以上動いたあとは、数え直す。

デバイスが回ったときは、`ChangeDisplaySettingsEx` で解像度だけを変えて、新しい ffmpeg を起動する。ドライバーは起動し直さない。

取り込みの出力番号（`output_idx`）は、デスクトップに載っているモニターの並びの位置。GPU が 2 つあるときは、合わないことがある。

解像度を変えた直後は、Windows がモニターを作り直す（名前が `DISPLAY9` から `DISPLAY10` に変わる）。その最中に取り込みを始めると、ffmpeg は `Failed duplicating output` で、最初の映像を出さずに終わる。そのため、最初の映像が来るまで、1 秒おきに最大 8 回、モニターの位置を調べ直して起動し直す。15 秒たっても映像が来なければ、止まっているとみなして終える。

## 負荷

画面が変わったときだけ、取り込んで送る（`ddagrab` の `dup_frames=0` と、ffmpeg の `-fps_mode passthrough`）。「フレームレート」の設定（60・30 fps）は、1 秒に送る枚数の上限。

1 枚あたりの負荷は、GPU から CPU への複製と、色の変換（BGRA から NV12）。エンコーダごとに、次のようにする。

- NVENC: GPU の画面をそのまま渡す。
- AMF・x264: CPU の画面を、CPU で変換して渡す。
- QSV: CPU に写した画面をそのまま渡し、変換はエンコーダが GPU でする（`-vf setparams=range=tv,hwupload`）。デバイスは DXVA2 で作る。このやり方が動かない PC では、CPU で変換する QSV を使う。エンコーダを選ぶときに、同じ処理の短い試験（`probe_args`）で見分ける。
  - `setparams=range=tv` が無いと、色の範囲が合わず、色が薄くなる。
  - `vpp_qsv` は使わない。次の 1 枚が来るまで最後の 1 枚を出さないので、止まった画面の最後の変化が出ない。

PC は、映像を `AccessUnits`（`protocol.rs`）で 1 枚ずつに切る。1 枚は次の区切りが来るまで確定しないので、4 ミリ秒のあいだ ffmpeg から何も来なければ、保留している 1 枚を出す（`QUIET`）。

QSV の経路で、2560x1602 の仮想モニターを取り込んだときの ffmpeg の CPU（1 コア = 100%。Intel Iris Xe・8 論理 CPU の PC）: 画面が止まっているとき 3%、画面が変わっているとき（約 37 fps）28%。

## デバイス（Android）

- `display/DisplayActivity.kt`: 全画面・画面を点けたまま。向きは、開くときに設定（下の「向き」）から決める。回っても、アクティビティは作り直さない（`configChanges`）。PC へ向きを伝え、映像が届くまでは、いまの映像を縦横比を保って表示する。タッチを PC へ返す。ホームへ出る・PC が切れると、終了する。
- `display/VideoDecoder.kt`: MediaCodec（`video/avc`）。低遅延の設定で、出力は待たずに表示する。
- `AndroidManifest.xml` では `exported="true"` と `android:permission="android.permission.DUMP"`。PC が `adb shell am start` で開く。shell は非公開のアクティビティを開けず、DUMP を持つのは shell だけなので、他のアプリは開けない。

## 向き

デバイス側の設定。Pinohub（Android）の「設定」の「拡張画面」にある「向き」で選ぶ。次に拡張画面を開くときから効く。

| 選択肢 | 値 | `requestedOrientation` |
| --- | --- | --- |
| デバイスの設定に従う（既定） | `device` | `SCREEN_ORIENTATION_UNSPECIFIED` |
| 自動回転 | `auto` | `SCREEN_ORIENTATION_FULL_SENSOR` |
| 縦長 | `portrait` | `SCREEN_ORIENTATION_SENSOR_PORTRAIT` |
| 横長 | `landscape` | `SCREEN_ORIENTATION_SENSOR_LANDSCAPE` |

値は `TunnelSettings.displayOrientation`（`DisplayOrientation.kt`）に保存する。画面の設定（`HubSettings.displayOrientation`）と同じ経路で保存し、tailnet の接続は再起動しない。`DisplayActivity` は tailnet の接続と同じプロセスで動くので、開くときに直接読む。

## 試験

- PC: `protocol.rs`（フレーム・ピクチャーの切り出し）、`touch.rs`（指の動き）、`encoder.rs`・`adb.rs`・`tools.rs`・`vdd.rs`・`inject.rs` の純粋な部分は、`cargo test` で試験する。
- デバイス: `DisplayProtocolTest.kt`、`DisplayOrientationTest.kt`。
- 実機で確認した（Windows・Intel Iris Xe）: モニターの追加、縦向きと小さい解像度（540x1212 など）への変更、ddagrab の取り込み、QSV の経路の CPU と色、カーソルだけの動きが映像になること、最後の変化が出ること（ffmpeg の出力のデコード）。
- 実機で確認した（PC 側の測定）: 解像度 100・75・50%、30・60 fps での ffmpeg の動作。カーソルを動かしてから映像の最初のバイトが出るまでは、中央値で 100% が 19 ms、75% が 13 ms、50% が 9.5 ms。ffmpeg の負荷は 1 コアの 35%・21%・18%（カーソルを動かし続けたとき）。ビットレートを 23 Mbps から 6 Mbps に下げても、負荷は変わらなかった。
- 実機で確認した（adb）: 長く動いた adb のサーバーが、デバイスを一覧に出さなくなることがある。そのとき Windows にはデバイスの ADB インターフェースが見え、デバイス側の USB は切れていなかった。サーバーを起動し直すと、数秒で `device` になった。
- 実機で確認した（デバイスでの使用。向きを固定していた版）: 開始時のモニターの向きが反映されること、解像度 50% と 30 fps で問題なく使えること、機能を何度かオン・オフしても adb のエラーが出ないこと。
- 実機で確認した（PC 側の、向きの切り替え。12 回）: 取り込み中に解像度を変えると、ffmpeg は 0.3 秒で終わる。解像度の変更は 50 ms、新しい大きさが見えるまでは 0.2 秒以内で、モニターの名前と位置は変わらない。新しい ffmpeg の最初の映像は、解像度 75% で 2.4〜3.1 秒、50%・30 fps で 2.7〜2.9 秒、100% で 3.4〜4.0 秒。すべて 1 回目の起動で映像が出て、大きさは正しかった。
- 実機で確認していない: 「向き」の 4 つの選択肢、デバイスを回したときの動作（表示面が作り直されて拡張画面が終わらないか、モニターの切り替わり、タッチの位置）、取り込みが途中で失われたあとのやり直し、adb のサーバーの、アプリの中での再起動、解像度 75% のデバイスでの表示、まばらな映像のデバイスでの表示（止まった画面の最後の 1 枚が出るか）、デバイス側の遅延（デコードと表示）、NVENC・AMF。
