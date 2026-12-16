# PC でも、Pinohub が tailnet に接続する計画

Android の Pinohub は、自前のコア（sing-box の fork の tailscale endpoint）で tailnet に接続する。PC でも同じことができるか。この文書は、その見立てと段階。優先度は低い。実装の前の設計で、決まっていないところは「未決」に書く。

## いまの PC

- tailnet への接続は、OS の Tailscale に任せている。Pinohub は、そのアドレス（`100.x.y.z`）に直接つなぐ
- 利点は、仕組みを持たなくて済むこと。欠点は、Tailscale を別に入れてログインしないと、何も動かないこと

## 案

Android と同じコアを、PC のプロセスとして動かす。Pinohub が子プロセスとして起動し、トレイに常駐する間だけ動かす。

1. **プロキシだけ**（SOCKS5 を `127.0.0.1` で待つ）。管理者の権限は要らない。Pinohub 自身のサーバー接続と、他の 3pino のアプリの tailnet 宛の通信が、これを通る。Android のログイン用のコア（`allowVpn=false`）と同じ形
2. ~~**tun**。OS 全体から tailnet に接続する。Linux は `CAP_NET_ADMIN` の付与、Windows は wintun と管理者の許可が要る~~ **作らない**（決定。プロキシだけでよい。管理者の権限・wintun を避ける）
3. **OS の Tailscale との切り替え**（作った: 「設定」→「tailnet」のオン/オフ）。両方が動くと、同じ tailnet に 2 台のデバイスとして出る

AdGuard との共存は Android 固有なので、PC では扱わない。

## 作ること

- コアのビルド: いまの `core/build.sh` は、Android の `libbox.aar` だけを作る。PC 向けに、同じ pin の sing-box 本体を、linux/amd64 と windows/amd64 で作る（`core/patches` はそのまま当たるか、確認する）
- 設定の生成: `ConfigBuilder.kt`（Kotlin）と同じ内容を、PC でも作る。Rust に移すか、共通の部分だけ JSON の雛形にして共有するか
- 起動と停止: 子プロセスの管理、ログ、異常終了のときの再起動、ウィンドウを閉じても動かし続けること（`tray.rs`）
- ログイン: Android と同じ。認証の URL を開き、終わったら切り替える
- 配布: deb・AppImage・NSIS にコアを同梱する。署名と、サイズの増え方

## 未決: 回答済み

- 子プロセス（sidecar）にする
- Windows の tun は、サービスとして常駐する管理者のプロセスが要るか: 任せる。
- 同じ PC に OS の Tailscale が入っているとき、自動で検出して案内するか: 不要

## 進め方

先にプロキシだけを作る。Pinohub のサーバー接続が OS の Tailscale なしで動けば、一番の利点（何も入れずに使える）は得られる。tun は作らない（決定）。

## 決めたこと（実装の前に）

- 内蔵のコアは **既定でオン**。OS の Tailscale の上位互換にして、併用しなくてよい形にする。オフにすると、いまどおり OS のネットワーク（OS の Tailscale）でつなぐ。コアが無いビルド（開発）も同じ
- 設定の生成は Rust（`app/src-tauri/src/tunnel/config.rs`）に別に書く。PC には AdGuard・exit・tun が無く、中身が小さいので、Kotlin と共有しない。形は `core/desktop-sample.json` が固定し、CI（`core.yml`）が `sing-box check` に通す
- コアのビルドは GitHub Actions。手元に Go をインストールしない
- Pinohub 自身のサーバー接続は、コアの SOCKS5 を通す（名前もコアに解かせる）。他の 3pino のアプリへは、受け渡しの `proxy`（[docs/link.md](../docs/link.md)）で知らせる

## 実装（段階 1: プロキシだけ）

作った: `core/build.sh desktop`（Linux・Windows の amd64）、`core.yml`（作る・動かして確認する・リリースに載せる）、`scripts/fetch-core.sh --desktop`、`tunnel/`（子プロセスの起動・再起動・状態の問い合わせ・設定）、`server/link.rs`（プロキシ経由の WebSocket と HTTP）、画面（ホームの tailnet・「設定」→「tailnet」）。仕組みは [docs/tunnel.md](../docs/tunnel.md#pc)。

確認した: Rust の試験（偽のコアで、起動→状態→ルートの切り替え→オフ。偽の SOCKS5 で、WebSocket が名前のまま通る）・画面の試験・clippy。

コアを CI で作って確認した（`core-3`）:

- ビルドが通ること、`sing-box check` が `desktop-sample.json` を受け付けること
- Linux のバイナリを手元で動かした。`api tailscale status` は `State:`・`Log in:` の行を出し（`Network:` は空のとき出さない）、`mixed` のプロキシ経由で外部につながる。メモリはログイン待ちで約 65 MB
- サイズは Linux 約 60 MB・Windows 約 60 MB（インストーラーにそのまま入る。圧縮で小さくなる）
- ブランチの CI（test・android・desktop の Linux と Windows）が通る

確認していない:

- 実際の tailnet へのログインと接続（`Running` のときの出力はソースでの確認だけ）
- Windows の実機（コンソールの窓が出ないこと・`taskkill`）

リリースの状況: タグ `core-3` を公開し、`core/core.release` を `core-3` に上げた。残りは、ブランチ `desktop-tailnet` を main に入れて、アプリのリリース（タグ `v*`）を作ること。

残り: 他のアプリがプロキシを使うこと（tauri-kit の `tauri-plugin-pinohub`）、OS の Tailscale が動いているときの名前の重なり（`pinohub-<PC の名前>` にしてある）。
