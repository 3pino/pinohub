# Pinohub

最終更新: v0.3.28-beta.2

[**3pino Works**](https://github.com/3pino/works) のスーパーアプリ。

機能:

- 3pino Works の各アプリのインストールと更新。ベータ版を含む。
  - Android では Shizuku を使い、簡便にインストールする。
  - 「Apps」では複数の更新を並行で開始できます。「すべて更新」で一括更新できます。Pinohub 自身は「設定」の「バージョン」からも更新できます。
  - 更新があれば、「Apps」にその数を表示します。PC ではトレイと Windows のタスクバーに印を付け、Linux では KDE Plasma のタスクバーや Ubuntu の Dock のアイコンにも数を表示します。ウィンドウを閉じている間は更新を確認せず、開いたときに確認します。
- Tailscale の公式アプリなしで、tailnet のデバイスに接続する
- AdGuard・AdGuard VPN と同時に使う（任意）
- **接続確認**: 通信のどこが切れているかと、修正する場所を示します
- **Pinohub Clip**: 3pino Works Server を経由して、自分のデバイスのクリップボードをそろえます。PC でコピーしたテキストと画像（スクリーンショットなど）は、自動で履歴に入ります。テキストと画像は、自分の他のデバイスのクリップボードにも入ります（PC は HEIC と AVIF の画像を除きます）。パスワード管理アプリなどが履歴に残さないように指定したものは送りません。Android でも、コピーした内容を自動で送ります（「設定」→「Android の設定」→「Pinohub Clip 送信」。Shizuku が動作し、Pinohub にその使用が許可されている間に送信します）。テキストとファイルを友達に送ることもできます（Android・PC）
- **拡張画面**（Windows・Linux の KDE Plasma）: USB で接続した Android デバイスを、PC の拡張画面にします。タッチとペンで操作できます
- [**Pinohub Sync**](#pinohub-syncベータ)（ベータ）: フォルダと各アプリの設定を、自分のデバイスの間でそろえます
- **テーマ**: 「設定」の「テーマ」で、全アプリ共通の見た目を CSS ファイルで変えます。複数を重ねられます。ファイルの作成と編集は Windows・Linux です（[テーマの作り方](https://github.com/3pino/works/blob/main/docs/themes.md)）
- PC（Linux・Windows）: トレイに常駐し、ウィンドウを閉じてもサーバーとの接続を続けて、送られたクリップを通知します
- **サーバー連携**: 対応アプリにサーバーのアドレスとメッセージを渡します。PC では起動中のアプリにのみメッセージを渡します。Disnans と Offsave を使うには、Pinohub が必要です
- **版の送信**: デバイスの OS と 3pino Works の各アプリの版をサーバーに送り、サーバーの管理者が確認できます

## インストールと初期設定

[最新のリリース](https://github.com/3pino/pinohub/releases/latest) からアプリをインストールして開くと、初期設定の画面が開きます。あとから「設定」→「初期設定」でも開けます。

tailnet で決めるデバイスの名前は、各アプリでも使います。

### Android

1. **Shizuku**: [Shizuku](https://github.com/RikkaApps/Shizuku/releases) か [Shizuku-Next](https://github.com/rushiranpise/Shizuku-Next/releases) をインストールして起動し、Pinohub を許可する
2. **Android の設定**: 通知の許可・電池の最適化からの除外・自動起動。Shizuku が使えれば、Pinohub がまとめて設定します（できなかったものは「修正」ボタンで、もう一度 Shizuku を通して付ける）
3. **AdGuard VPN**（任意。使わない人はスキップ）: Pinohub からインストールし、AdGuard VPN の初期設定を済ませる。動作モードを SOCKS5 にし、そのポート・ユーザー名・パスワードを Pinohub で指定して、AdGuard VPN のホームで「接続する」
4. **AdGuard**（任意）: Pinohub からインストール。AdGuard で設定をエクスポートし、そのファイルを Pinohub で選択。修正するところがあれば、Pinohub が修正したファイルを AdGuard でインポートする。最後に AdGuard を開始
5. **tailnet にログイン**: このデバイスの名前を決めて、ブラウザでログイン
6. **サーバー**: 3pino Works Server のアドレス（Disnans と同じサーバー。例 `http://100.x.y.z:8100`）を指定し、接続できると次へ進めます。「探す」で、tailnet のオンラインのデバイスから見つけられます（8100・保存してあるアドレスのポート・Tailscale Serve の https を試します。他のポートのときは、アドレスを直接入力します）
7. **起動**: 「動作中」の下に問題が出たら、上から直す。VPN を持つアプリ（AdGuard か Pinohub）を、Android の「VPN の常時接続」にする。「設定」→「サーバー」の「テスト」で通知が出れば、接続できています

AdGuard と AdGuard VPN は、[AdGuard](https://adguard.com/ja/adguard-android/overview.html) と [AdGuard VPN](https://adguard-vpn.com/ja/android/overview.html) の公式サイトの APK をインストールします。更新は、それぞれのアプリが行います。

#### 設定ファイル

「設定」→「Android の設定」→「Android の権限」ですべてのファイルへのアクセスを許可すると、内部ストレージの `.3pino-works/pinohub/settings.jsonc` にも設定を保存します（Android 11 以降）。ファイルアプリで見る・編集する・コピーすることができます。編集した内容は、Pinohub を開いたときに反映されます。認証キーとパスワードは保存しません。

### PC（Linux・Windows）

Linux は `.deb`、Windows は `x64-setup.exe` をインストールします。

1. **tailnet にログイン**: デバイスの名前を決めて、ブラウザでログイン。Pinohub が自分で tailnet に接続するので、Tailscale アプリは不要です
2. **他のアプリケーション**（Windows）: 「許可」を押して、管理者権限を付けます
3. **サーバー**: 3pino Works Server のアドレスを指定します
4. **ログイン時に起動**: オンにすると、ログイン時にウィンドウを表示せず、トレイに常駐します

これらは、あとから「設定」の「tailnet」「サーバー」「ログイン時に起動」でも変えられます。

Pinohub 以外のアプリケーション（SSH・ファイル共有など）も tailnet に接続できます。tailnet からこの PC のアプリにも接続できます。接続できる相手は tailnet のアクセスルールで制限してください。

管理者でないユーザーや、管理者権限を付けられない Linux では、tailnet に接続するのは Pinohub のみです。Windows では、更新で管理者権限がもう一度必要になることがあります。ホームの「許可」を押すまでは、更新前の接続を使います。

Tailscale アプリとは同時に使えません。Tailscale アプリが動作している間は、Pinohub の内蔵コアを起動せず、OS のネットワークを使います。「設定」→「tailnet」の「Tailscale を終了」で終了できます。

#### AdGuard・AdGuard VPN との併用

Windows:

- AdGuard: 「設定」→「本アプリの設定」→「詳細設定」→「localhostをフィルタリングする」をオフにします。オンの場合、Pinohub が「接続済み」になりません
- AdGuard VPN: 「設定」→「本アプリの設定」→「キルスイッチ」をオフにします。オンの場合、tailnet に接続できないことがあります
- AdGuard VPN: 「設定」→「本アプリの設定」→「詳細設定」→「Wintunを使用する」をオフにします。オンの場合、他の VPN と競合することがあります

Linux:

- AdGuard: 手動プロキシモードで使います。`proxy_mode` は初期値の `manual` です。自動プロキシモードでは、tailnet に接続できないことがあります
- AdGuard VPN: SOCKS5モードで使う場合のみ、`100.64.0.0/10` を対象外にします。対象外にしない場合、SOCKS5 を指定したアプリが tailnet に接続できないことがあります

仕組みと、実機でつまずいたところは [development/tunnel.md](development/tunnel.md) にあります。開発は [CONTRIBUTING.md](CONTRIBUTING.md)。

### Pinohub Sync（ベータ）

Windows・Linux・Android 11 以降の「Sync」から使います。Windows・Linux では、[ターミナルからも操作できます](docs/sync-cli.md)。**無くなると困るデータには、まだ使わないでください。**サーバーで [Pinohub Sync を有効](https://github.com/3pino/pino-works-server#pinohub-sync)にします。Android では、すべてのファイルへのアクセスの許可が必要です。

- **フォルダ**: デバイスのフォルダを、サーバーの共有フォルダと同じ内容に保ちます。変化は履歴から戻せます
- **対象外**: 同期しないファイルを指定します。OS やデバイスの条件も付けられます（例: `android: videos/`）
- **アプリの設定**: 一覧の「アプリの設定」をデバイスごとに「開始」すると、Fixplor・Offsave・Disnans（書きかけの下書きも）・Widfull・Kakiume（表・辞書・登録語・学習も）の設定と、テーマがそろいます。Android は Fixplor と Widfull の設定とテーマのみです。パスワードと鍵は送りません。各アプリは最新版にしてください

### 拡張画面（Windows・Linux の KDE Plasma）

Linux は KDE Plasma 6（Wayland）のみに対応します。デバイスで USB デバッグを有効にして PC に接続すると、PC とデバイスの両方に「拡張画面モードにしますか？」と通知が出ます。通知を押すとダイアログが開くので、解像度とリフレッシュレートを選択して「接続」を押します。ホームのデバイス一覧の、USB でつないだデバイスの行にあるボタン（コピーの左隣）からも開けます。Windows では、初回に、仮想モニターのドライバーのインストールに管理者権限が必要です。Linux では、ペンの筆圧と傾きを使うときに、ダイアログの「許可」で管理者権限を付けます。画面の向きは、デバイスの Pinohub の「設定」の「拡張画面」で選択できます。Lenovo のタブレットで「高リフレッシュレート設定中はペン使用不可」と出た場合は、「設定を開く」で、高リフレッシュレートを使用するアプリから Pinohub を外します。実装の詳細は [development/display.md](development/display.md)。

### 開発者 CLI（Windows・Linux）

起動中のデスクトップ版 Pinohub・Disnans・Fixplor・Offsave・Hastrok と Kakiume ツールを操作できます。詳細は [docs/dev-cli.md](docs/dev-cli.md)。Windows では、インストールの後に開いたターミナルで `3pino-works` が使えます。

```sh
3pino-works dev pinohub screenshot
3pino-works dev pinohub mobile on
3pino-works dev disnans dom html --css --accent
3pino-works dev pinohub eval 'document.title'
```

### テーマ（Windows・Linux）

`3pino-works theme` で、テーマの一覧・オン・オフと、誤りの確認ができます。AI にテーマを作らせるときは、「`3pino-works guide` を読んで」と伝えます。

### Kakiume と Disnans のコマンド（Windows・Linux）

`3pino-works kakiume …` と `3pino-works disnans …` で、インストールしたアプリのコマンドを呼べます。引数はそのまま渡ります。

```sh
3pino-works kakiume check              # Kakiume の設定の確認
3pino-works kakiume preview -o a.png   # 候補ウィンドウの画像
3pino-works disnans plugin new hello   # Disnans のプラグインのひな型
```

## ライセンス

GPL-3.0

Pinohub は非公式で、Tailscale Inc.・AdGuard・Shizuku とは関係ありません。
