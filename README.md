# pinohub

**3pino Works** のスーパーアプリ（作りはじめ）。

いまできること（Android）:

- **tailnet と AdGuard・AdGuard VPN を同時に使う**: AdGuard（広告ブロック）が VPN の枠を使い、pinohub はローカルのプロキシとして、tailnet と AdGuard VPN へ振り分けます。Tailscale の公式アプリは要りません（アカウントだけ使います）。[neptuel](https://github.com/3pino/neptuel) の後継です
- **つながりの確認**: 鎖のどこが切れているか（AdGuard のプロキシ・除外の範囲・AdGuard VPN の SOCKS5・電池の最適化など）と、直す場所を示します
- AdGuard・AdGuard VPN が入っているかと、開くボタン
- **Shizuku を使った、アプリのインストールと更新**（pinohub・disnans・fixplor・offsave）: adb と同じ入れ方なので、開発者の認証が要りません。決まった鍵で署名されたものだけを入れます（[docs/installer.md](docs/installer.md)）

これから:

- 3pino のアプリ（disnans・offsave など）の通知の配達（Google の通知サーバーの代わり）
- Shizuku 自身と AdGuard・AdGuard VPN の更新、3pino のアプリから pinohub に更新を頼む仕組み
- デバイスどうしのクリップボードとファイルの送信（KDE Connect の代わり）

## 使いはじめ

1. AdGuard と AdGuard VPN を入れる
2. pinohub を入れて（最初の 1 回だけ `adb install`。以降の更新は、Shizuku があれば「アプリ」から）、「設定」→「tailnet とプロキシ」に Tailscale の認証キーを入れる（空なら、ブラウザでログイン）
3. AdGuard VPN を SOCKS5 モードにし、そのユーザー名とパスワードを pinohub の「出口」に入れる
4. ホームで「始める」。「つながりの確認」に出る項目を、上から直す

仕組みと、実機でつまずいたところは [docs/tunnel.md](docs/tunnel.md) にあります。開発は [CONTRIBUTING.md](CONTRIBUTING.md)。

## ライセンス

GPL-3.0（中核の [sing-box-lx](https://github.com/Leadaxe/sing-box-lx) の `libbox` が GPL-3.0 のため）。

pinohub は非公式で、Tailscale Inc.・AdGuard・LxBox・Shizuku とは関係ありません。
