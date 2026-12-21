# Pinohub

[**3pino Works**](https://github.com/3pino/works) のスーパーアプリ。

機能:

- 3pino Works の各アプリのインストールと更新。ベータ版を含む。
  - Android では Shizuku を使い、簡便にインストールする。
  - 3pino Works の各アプリの「更新」も、Pinohub が引き受ける。
  - 更新があれば、「Apps」にその数を表示する。PC では、トレイのアイコンとタスクバー（Windows）にも印を付ける。
- Tailscale の公式アプリなしで、tailnet のデバイスに接続する
- AdGuard・AdGuard VPN と同時に使う（任意）
- **接続確認**: 通信のどこが切れているかと、直す場所を示します
- **Pinohub Clip**: 3pino Works Server を経由して、自分のデバイスのクリップボードをそろえます。PC でコピーしたテキストは、自分の他のデバイスのクリップボードにも入ります。Android では、コピーしたときに出る Pinohub のボタンを押すと送ります（「設定」→「コピー時に送信ボタンを表示」。Accessibility を使います。Offsave の「一時停止するアプリ」を開いている間は、停止します）。テキストとファイルを友達に送ることもできます（Android・PC）
- **拡張画面**（Windows）: USB で接続した Android デバイスを、PC の拡張画面にします。タッチで操作できます
- PC（Linux・Windows）: トレイに常駐し、ウィンドウを閉じてもサーバーとの接続を続けて、送られたクリップを通知します

これから:

- 3pino Works の通知の配達
- Shizuku 自身と AdGuard・AdGuard VPN の更新
- PC で、他のアプリにサーバーからのメッセージを渡す

## インストールと初期設定

[最新のリリース](https://github.com/3pino/pinohub/releases/latest) からアプリをインストールして開くと、初期設定の画面が開きます。あとから「設定」→「初期設定」でも開けます。

### Android

1. **Shizuku**: [Shizuku](https://github.com/RikkaApps/Shizuku/releases) か [Shizuku-Next](https://github.com/rushiranpise/Shizuku-Next/releases) をインストールして起動し、Pinohub を許可する
2. **Android の設定**: 通知の許可・電池の最適化からの除外・自動起動。Shizuku が使えれば、Pinohub がまとめて設定します（できなかったものは「直す」のボタンで、もう一度 Shizuku を通して付ける）
3. **AdGuard VPN**（任意。使わない人はスキップ）: Pinohub からインストールし、AdGuard VPN の初期設定を済ませる。動作モードを SOCKS5 にし、そのポート・ユーザー名・パスワードを Pinohub で指定して、AdGuard VPN のホームで「接続する」
4. **AdGuard**（任意）: Pinohub からインストール。AdGuard で設定をエクスポートし、そのファイルを Pinohub で選ぶ。直すところがあれば、Pinohub が直したファイルを AdGuard でインポートする。最後に AdGuard を開始
5. **tailnet にログイン**: このデバイスの名前を決めて、ブラウザでログイン
6. **サーバー**: 3pino Works Server のアドレス（Disnans と同じサーバー。例 `http://100.x.y.z:8100`）を指定し、接続できると次へ進めます。「探す」で、tailnet のオンラインのデバイスから見つけられます（8100・保存してあるアドレスのポート・Tailscale Serve の https を試します。他のポートのときは、アドレスを直接入力します）
7. **起動**: 「動作中」の下に問題が出たら、上から直す。VPN を持つアプリ（AdGuard か Pinohub）を、Android の「VPN の常時接続」にする。「設定」→「サーバー」の「テスト」で通知が出れば、接続できています

AdGuard と AdGuard VPN は、[AdGuard](https://adguard.com/ja/adguard-android/overview.html) と [AdGuard VPN](https://adguard-vpn.com/ja/android/overview.html) の公式サイトの APK をインストールします。更新は、それぞれのアプリが行います。

### PC（Linux・Windows）

Linux は `.deb`、Windows は `x64-setup.exe` をインストールします。

1. **tailnet にログイン**: デバイスの名前を決めて、ブラウザでログイン。Pinohub が自分で tailnet に接続するので、Tailscale アプリは不要です
2. **サーバー**: 3pino Works Server のアドレスを指定します
3. **他のアプリケーションでも使えるようにする**: オンにすると、Pinohub 以外のアプリケーションも tailnet に接続できます。tailnet からこの PC のアプリにも接続できます。接続できる相手は tailnet のアクセスルールで制限してください。管理者権限が必要です
4. **ログイン時に起動**: オンにすると、ログインしたときにトレイだけで起動します

これらは、あとから「設定」の「tailnet」「サーバー」「ログイン時に起動」でも変えられます。

Tailscale アプリとは同時に使えません。Tailscale アプリが動作している間、Pinohub は接続しません。「設定」→「tailnet」の「Tailscale を終了」で終了できます。

仕組みと、実機でつまずいたところは [development/tunnel.md](development/tunnel.md) にあります。開発は [CONTRIBUTING.md](CONTRIBUTING.md)。

### 拡張画面（Windows）

デバイスで USB デバッグを有効にして PC に接続すると、PC とデバイスの両方に「拡張画面モードにしますか？」と通知が出ます。通知を押すとダイアログが開くので、解像度とフレームレートを選んで「接続」を押します。ホームのデバイス一覧の、USB でつないだデバイスの行にあるボタン（コピーの左隣）からも開けます。初回は、仮想モニターのドライバーのインストールに管理者権限が必要です。画面の向きは、デバイスの Pinohub の「設定」の「拡張画面」で選べます。使い方の仕組みは [development/display.md](development/display.md)。

## ライセンス

GPL-3.0

Pinohub は非公式で、Tailscale Inc.・AdGuard・Shizuku とは関係ありません。
