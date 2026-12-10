# pinohub

[**3pino Works**](https://github.com/3pino/works) のスーパーアプリ。

機能（Android）:

- **tailnet に接続**: Tailscale の公式アプリなしで、tailnet のデバイスに接続します
- **AdGuard・AdGuard VPN と同時に使う**（どちらも任意）: AdGuard があれば AdGuard が VPN を持ち、pinohub はローカルのプロキシとして tailnet と AdGuard VPN へ振り分けます。AdGuard がなければ、pinohub が VPN になります
- **接続確認**: 通信のどこが切れているかと、直す場所を示します
- Shizuku を使った、3pino Works の各アプリのインストールと更新

これから:

- 3pino Works の通知の配達
- Shizuku 自身と AdGuard・AdGuard VPN の更新、3pino Works の各アプリから pinohub に更新を頼む仕組み
- デバイスどうしのクリップボードとファイルの送信（KDE Connect の代わり）

## インストールと初期設定

1. [最新のリリース](https://github.com/3pino/pinohub/releases/latest) からアプリをインストール
2. 任意: [AdGuard](https://adguard.com/ja/adguard-android/overview.html) と [AdGuard VPN](https://adguard-vpn.com/ja/android/overview.html) をインストール。AdGuard VPN を使うときは、動作モードを SOCKS5 にし、そのユーザー名とパスワードを pinohub の「設定」→「tailnet とプロキシ」→「AdGuard VPN」で指定
3. ホームで「起動」し、tailnet に「ログイン」。「動作中」の下に出る項目を、上から直す（AdGuard 側で必要な設定は「設定」→「AdGuard と AdGuard VPN」に一覧があります。AdGuard でエクスポートした設定ファイルを選ぶと確認し、直したファイルを作ります）

仕組みと、実機でつまずいたところは [docs/tunnel.md](docs/tunnel.md) にあります。開発は [CONTRIBUTING.md](CONTRIBUTING.md)。

## ライセンス

GPL-3.0

pinohub は非公式で、Tailscale Inc.・AdGuard・Shizuku とは関係ありません。
