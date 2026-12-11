# pinohub

[**3pino Works**](https://github.com/3pino/works) のスーパーアプリ。

機能（Android）:

- **tailnet に接続**: Tailscale の公式アプリなしで、tailnet のデバイスに接続します
- **AdGuard・AdGuard VPN と同時に使う**（どちらも任意）: AdGuard があれば AdGuard が VPN を持ち、pinohub はローカルのプロキシとして tailnet と AdGuard VPN へ振り分けます。AdGuard がなければ、pinohub が VPN になります
- **接続確認**: 通信のどこが切れているかと、直す場所を示します
- Shizuku を使った、3pino Works の各アプリのインストールと更新（AdGuard と AdGuard VPN も、公式サイトの APK からインストール）

機能（Linux・Windows）:

- 3pino Works の各アプリのインストールと更新（ベータ版も）。署名を確認してから入れます

これから:

- 3pino Works の通知の配達
- Shizuku 自身と AdGuard・AdGuard VPN の更新、3pino Works の各アプリから pinohub に更新を頼む仕組み
- デバイスどうしのクリップボードとファイルの送信（KDE Connect の代わり）

## インストールと初期設定

[最新のリリース](https://github.com/3pino/pinohub/releases/latest) からアプリをインストールして開くと、初期設定の画面が開きます。あとから「設定」→「初期設定」で、何度でも開けます。

1. **Android の設定**: 通知を許可し、電池の最適化から除外し、自動起動をオンにする
2. **Shizuku**: [Shizuku](https://github.com/RikkaApps/Shizuku/releases) か、その互換アプリ（画面に一覧があります）をインストールして起動し、pinohub を許可する
3. **AdGuard VPN**（任意）: pinohub からインストールし、AdGuard VPN の初期設定を済ませる。動作モードを SOCKS5 にし、そのポート・ユーザー名・パスワードを pinohub で指定して、AdGuard VPN のホームで「接続する」
4. **AdGuard**（任意）: pinohub からインストール。AdGuard で設定をエクスポートし、そのファイルを pinohub で選ぶ。直すところがあれば、pinohub が直したファイルを AdGuard でインポートする。最後に AdGuard を開始
5. **tailnet にログイン**: このデバイスの名前を決めて、ブラウザでログイン
6. **サーバー**: 3Pino Works Server のアドレス（disnans と同じサーバー。例 `http://100.x.y.z:8100`）を指定し、接続できると次へ進めます。「探す」で、tailnet のオンラインのデバイスから見つけられます。サーバーのポートを 8100 から変えているときは、「ポート」を指定して探します（Tailscale Serve の https も試します）
7. **起動**: 「動作中」の下に問題が出たら、上から直す。VPN を持つアプリ（AdGuard か pinohub）を、Android の「VPN の常時接続」にする。「設定」→「サーバー」の「テスト」で通知が出れば、接続できています

AdGuard と AdGuard VPN は、[AdGuard](https://adguard.com/ja/adguard-android/overview.html) と [AdGuard VPN](https://adguard-vpn.com/ja/android/overview.html) の公式サイトの APK をインストールします（署名も確認します）。インストールしたあとの更新は、それぞれのアプリが行います。

仕組みと、実機でつまずいたところは [docs/tunnel.md](docs/tunnel.md) にあります。開発は [CONTRIBUTING.md](CONTRIBUTING.md)。

## ライセンス

GPL-3.0

pinohub は非公式で、Tailscale Inc.・AdGuard・Shizuku とは関係ありません。
