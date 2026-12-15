# PC でも、Pinohub が tailnet に接続する計画

Android の pinohub は、自前のコア（sing-box の fork の tailscale endpoint）で tailnet に接続する。PC でも同じことができるか。この文書は、その見立てと段階。優先度は低い。実装の前の設計で、決まっていないところは「未決」に書く。

## いまの PC

- tailnet への接続は、OS の Tailscale に任せている。pinohub は、そのアドレス（`100.x.y.z`）に直接つなぐ
- 利点は、仕組みを持たなくて済むこと。欠点は、Tailscale を別に入れてログインしないと、何も動かないこと

## 案

Android と同じコアを、PC のプロセスとして動かす。pinohub が子プロセスとして起動し、トレイに常駐する間だけ動かす。

1. **プロキシだけ**（SOCKS5 を `127.0.0.1` で待つ）。管理者の権限は要らない。pinohub 自身のサーバー接続と、他の 3pino のアプリの tailnet 宛の通信が、これを通る。Android のログイン用のコア（`allowVpn=false`）と同じ形
2. **tun**。OS 全体から tailnet に接続する。Linux は `CAP_NET_ADMIN` の付与、Windows は wintun と管理者の許可が要る。OS の Tailscale の代わりになるのは、ここから
3. **OS の Tailscale との切り替え**。両方が動くと、同じ tailnet に 2 台のデバイスとして出る。設定で、どちらを使うかを選ぶ

AdGuard との共存は Android 固有なので、PC では扱わない。

## 作ること

- コアのビルド: いまの `core/build.sh` は、Android の `libbox.aar` だけを作る。PC 向けに、同じ pin の sing-box 本体を、linux/amd64 と windows/amd64 で作る（`core/patches` はそのまま当たるか、確認する）
- 設定の生成: `ConfigBuilder.kt`（Kotlin）と同じ内容を、PC でも作る。Rust に移すか、共通の部分だけ JSON の雛形にして共有するか
- 起動と停止: 子プロセスの管理、ログ、異常終了のときの再起動、ウィンドウを閉じても動かし続けること（`tray.rs`）
- ログイン: Android と同じ。認証の URL を開き、終わったら切り替える
- 配布: deb・AppImage・NSIS にコアを同梱する。署名と、サイズの増え方

## 未決

- 子プロセス（sidecar）にするか、Go を C のライブラリとしてリンクするか。子プロセスのほうが、落ちても pinohub に響かず、作りも単純
- Windows の tun は、サービスとして常駐する管理者のプロセスが要るか
- 同じ PC に OS の Tailscale が入っているとき、自動で検出して案内するか
- 測ること: コアのバイナリのサイズ、常駐したときのメモリ、プロキシだけの形で足りる範囲（pinohub 自身と 3pino のアプリは、これで足りるはず）

## 進め方

先にプロキシだけを作る。pinohub のサーバー接続が OS の Tailscale なしで動けば、一番の利点（何も入れずに使える）は得られる。tun は、そのあとで要るかを決める。
