# 拡張画面（display）

USB で接続した Android デバイスを、PC の拡張画面にする。映像は PC からデバイスへ、タッチはデバイスから PC へ、USB のケーブルだけを通る。サーバーと tailnet は通らない。

対応する PC は Windows。Linux（Wayland）は次。

## 流れ

1. PC の Pinohub が、仮想モニターを 1 つ作る。大きさは、デバイスの画面（`adb shell wm size`）に合わせる（横向き・長辺 2560 まで・60 Hz）。
2. ffmpeg の `ddagrab`（Desktop Duplication）が、そのモニターを GPU 上で取り込み、H.264 にして標準出力へ出す。エンコーダは NVENC・AMF・QSV・x264 の順に、使えるものを選ぶ。
3. PC は 127.0.0.1 の空いたポートで待ち、`adb reverse` でデバイスの同じポートを PC につなぐ。`adb shell am start` で、デバイスの `DisplayActivity` を開く。
4. `DisplayActivity` が PC へ接続し、映像を MediaCodec で表示する。タッチは PC へ返り、マウスの操作になる。

終了（スイッチを切る・ケーブルを抜く・デバイスで画面を閉じる・Pinohub を終了）で、仮想モニターと `adb reverse` は元に戻る。

## 通信

1 本の TCP。フレームは `種類: u8, 長さ: u32（ビッグエンディアン）, 中身`。

| 向き | 種類 | 中身 |
| --- | --- | --- |
| デバイス → PC | `HELLO`（16） | `[版]` |
| PC → デバイス | `CONFIG`（1） | `[版, 幅: u16, 高さ: u16, fps: u8]` |
| PC → デバイス | `VIDEO`（2） | H.264 の 1 枚分（Annex B。先頭にアクセスユニット区切り） |
| デバイス → PC | `TOUCH`（17） | `[動作: u8, 指: u8, x: u16, y: u16]`（x, y は映像の 0〜65535。動作は 0 押す・1 動く・2 離す・3 取り消し） |

PC 側は `app/src-tauri/src/display/protocol.rs`、デバイス側は `DisplayProtocol.kt`。どちらも版は `1`。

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
- ffmpeg: BtbN の GPL ビルド（shared）。リリースの `checksums.sha256` と照合する。

## 仮想モニター（Windows）

[Virtual Display Driver](https://github.com/VirtualDrivers/Virtual-Display-Driver)（MIT・署名つき）を使う。ドライバーは版（26.12.3）と SHA-256 を固定する。

ドライバーの装置は、使わないときは無効にしておく。有効のあいだだけ、モニターが 1 つ増える。

- 初回の承認（UAC）: ドライバーのインストール、`C:\VirtualDisplayDriver`（設定の XML）をユーザーが書けるようにする、スケジュールされたタスクの登録。
- タスク `Pinohub Display On`・`Pinohub Display Off`: システムの権限で、装置を有効・無効にする。ユーザーは実行だけできる。スクリプト（`%ProgramData%\Pinohub\display\device.ps1`）は管理者だけが書ける。`Off` はログイン時にも走り、取り残されたモニターを消す。
- 使うたび: デバイスの大きさを XML の `<resolutions>` に足し、`On` を実行し、ドライバーのパイプ（`\\.\pipe\MTTVirtualDisplayPipe`）へ `RELOAD_DRIVER` を送る。モニターが 5 秒たってもデスクトップに載らなければ、`DisplaySwitch /extend` で拡張する。載ったら、`ChangeDisplaySettingsEx` で解像度を合わせる。

取り込みの出力番号（`output_idx`）は、デスクトップに載っているモニターの並びの位置。GPU が 2 つあるときは、合わないことがある。

解像度を変えた直後は、Windows がモニターを作り直す（名前が `DISPLAY9` から `DISPLAY10` に変わる）。その最中に取り込みを始めると、ffmpeg は `Failed duplicating output` で、最初の映像を出さずに終わる。そのため、最初の映像が来るまで、1 秒おきに最大 8 回、モニターの位置を調べ直して起動し直す。15 秒たっても映像が来なければ、止まっているとみなして終える。

## デバイス（Android）

- `display/DisplayActivity.kt`: 全画面・横向き・画面を点けたまま。映像の縦横比を保って表示し、タッチを PC へ返す。ホームへ出る・PC が切れると、終了する。
- `display/VideoDecoder.kt`: MediaCodec（`video/avc`）。低遅延の設定で、出力は待たずに表示する。
- `AndroidManifest.xml` では `exported="true"` と `android:permission="android.permission.DUMP"`。PC が `adb shell am start` で開く。shell は非公開のアクティビティを開けず、DUMP を持つのは shell だけなので、他のアプリは開けない。

## 試験

- PC: `protocol.rs`（フレーム・ピクチャーの切り出し）、`touch.rs`（指の動き）、`encoder.rs`・`adb.rs`・`tools.rs`・`vdd.rs`・`inject.rs` の純粋な部分は、`cargo test` で試験する。
- デバイス: `DisplayProtocolTest.kt`。
- 実機でしか確認できないこと: ドライバーのインストール、モニターの追加と解像度、ddagrab の出力番号、エンコーダの選択、遅延、タッチの操作。
