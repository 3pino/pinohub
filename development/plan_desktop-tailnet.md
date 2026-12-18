# PC でも、Pinohub が tailnet に接続する計画

Android の Pinohub は、自前のコア（sing-box の fork の tailscale endpoint）で tailnet に接続する。PC でも同じことができるか。この文書は、その見立てと段階。優先度は低い。実装の前の設計で、決まっていないところは「未決」に書く。

## いまの PC

- tailnet への接続は、OS の Tailscale に任せている。Pinohub は、そのアドレス（`100.x.y.z`）に直接つなぐ
- 利点は、仕組みを持たなくて済むこと。欠点は、Tailscale を別に入れてログインしないと、何も動かないこと

## 案

Android と同じコアを、PC のプロセスとして動かす。Pinohub が子プロセスとして起動し、トレイに常駐する間だけ動かす。

1. **プロキシだけ**（SOCKS5 を `127.0.0.1` で待つ）。管理者の権限は要らない。Pinohub 自身のサーバー接続が、これを通る（他のアプリは tun を前提にする。下の残り 3）。Android のログイン用のコア（`allowVpn=false`）と同じ形
2. **tun**。OS 全体から tailnet に接続する（段階 2）。いったん「作らない」と決めたが、実機で、SSH や SMB を使えないと困ると分かって**作る**。tailnet のアドレスだけを tun に入れ、インターネットは OS のまま。Linux は `.deb` の postinst でコアに `CAP_NET_ADMIN`（AppImage は出さない）、Windows は管理者の許可を 1 回だけ求めて、最上位の特権で動くタスクを登録する（以降は確認なしで起動）。wintun.dll はコアに内蔵されている
3. **OS の Tailscale との切り替え**（いったん「設定」→「tailnet」のオン/オフを作ったが、beta.8 でなくした：内蔵コアは常にオン。OS の Tailscale は終了しないと使えない）。両方が動くと、同じ tailnet に 2 台のデバイスとして出る

AdGuard との共存は Android 固有なので、PC では扱わない。

## 作ること

- コアのビルド: いまの `core/build.sh` は、Android の `libbox.aar` だけを作る。PC 向けに、同じ pin の sing-box 本体を、linux/amd64 と windows/amd64 で作る（`core/patches` はそのまま当たるか、確認する）
- 設定の生成: `ConfigBuilder.kt`（Kotlin）と同じ内容を、PC でも作る。Rust に移すか、共通の部分だけ JSON の雛形にして共有するか
- 起動と停止: 子プロセスの管理、ログ、異常終了のときの再起動、ウィンドウを閉じても動かし続けること（`tray.rs`）
- ログイン: Android と同じ。認証の URL を開き、終わったら切り替える
- 配布: deb・NSIS にコアを同梱する（AppImage はやめた）。署名と、サイズの増え方

## 未決: 回答済み

- 子プロセス（sidecar）にする
- Windows の tun は、サービスとして常駐する管理者のプロセスが要るか: 任せる。
- 同じ PC に OS の Tailscale が入っているとき、自動で検出して案内するか: 不要

## 進め方

先にプロキシだけを作る。Pinohub のサーバー接続が OS の Tailscale なしで動けば、一番の利点（何も入れずに使える）は得られる。tun は、そのあとの段階 2（下の「進捗と残り」）。

## 決めたこと（実装の前に）

- 内蔵のコアは **既定でオン**。OS の Tailscale の上位互換にして、併用しなくてよい形にする。オフにする設定は無い（beta.8）。コアが無いビルド（開発）は、OS のネットワークでつなぐ
- 設定の生成は Rust（`app/src-tauri/src/tunnel/config.rs`）に別に書く。PC には AdGuard・exit・tun が無く、中身が小さいので、Kotlin と共有しない。形は `core/desktop-sample.json` が固定し、CI（`core.yml`）が `sing-box check` に通す
- コアのビルドは GitHub Actions。手元に Go をインストールしない
- Pinohub 自身のサーバー接続は、コアの SOCKS5 を通す（名前もコアに解かせる）。受け渡しの `proxy`（[docs/link.md](../docs/link.md)）でも知らせるが、使うアプリはまだ無い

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

## 段階 2: tun（OS 全体から tailnet）

決めたこと（実機で SSH・SMB が必要と分かった。v0.3.11-beta.1 のあと）:

- tun に入れるのは tailnet のアドレス（`100.64.0.0/10`・`fd7a:115c:a1e0::/48`）だけ。インターネットの通信は OS のまま（DNS は、コアの `auto_route` が OS の DNS を tun に向けるので、そうはならなかった。後述）。デバイス自身のアドレスは `198.19.0.1/30`（Android の `172.19` は Docker と重なるので避ける）
- Linux: **.deb だけ**。postinst が `setcap cap_net_admin+ep /usr/bin/pinohub-core` を付ける。AppImage は出さない。権限が無いときは、コアが tun で即終了するので、プロキシだけに戻して理由を画面に出す
- Windows（B 案）: 管理者の許可を 1 回だけ求め、`%ProgramData%\Pinohub\core\` にコアのコピー・設定・ノードの状態を置いて、タスク `Pinohub Core`（最上位の特権・S4U）と `Pinohub Core Stop` を登録する。利用者はタスクを「始める」だけでき、変えられない（変えられると、確認なしの管理者権限になる）。名前・認証キー・コントロールサーバー・コアを変えると、許可をもう一度求める（指紋。それまではプロキシだけ）。詳しくは `tunnel/elevated.rs`
- Windows のノードの状態は、初回の設定で利用者側の状態をコピーする（同じデバイスのまま）

作った（v0.3.11-beta.2）: 上のとおり。設定の生成に tun、`tunnel/elevated.rs`（Windows）、Linux の即終了でのフォールバック、「設定」→「tailnet」のスイッチと「管理者の許可で設定する」ボタン、.deb の postinst、`core/desktop-sample-tun.json`（CI が `sing-box check`）。

確認した: Rust の試験（設定の形、PowerShell のスクリプトの中身、偋のコアでのフォールバック）・実際のコアで tun の設定を `check` で受け付けること・権限が無いときに `operation not permitted` で即終了すること・Windows 向けのコードがクロスチェックを通ること。

確認していない（実機で確認してもらう）:

- Windows: UAC → タスクの登録 → 確認なしでの起動・停止（利用者に「始める」だけ許す ACL で動くか。`Pinohub Core Stop` のとおりに終わるか）、コンソールの窓が出ないこと、tun デバイスができて `100.x.y.z` へ SSH・SMB が通ること
- Linux の .deb: postinst で権限が付くこと、tun で `100.x.y.z` へ通ること
- コアが動いているときの、OS のネットワーク（インターネット・LAN・他の VPN）への影響が無いこと

## 進捗と残り（引き継ぎメモ）

やった:

- 段階 1（プロキシ）: v0.3.11-beta.1 で公開・実機で確認済み（Windows。ログイン・tailnet のデバイスとの通信・サーバー接続）
- 段階 2（tun）: 実装して v0.3.11-beta.2 で公開（実機の確認待ち）

残り:

1. **tun の実機確認**（Windows・Linux .deb）。上の「確認していない」。うまくいかないときは、`%ProgramData%\Pinohub\core\core.log`、`%TEMP%\pinohub-setup.log`（設定の失敗）
2. **名前の解決（MagicDNS）**。完全な名前（`host.tailnet.ts.net`）は、コアの `auto_route` が OS の DNS を tun の DNS に向け、`hijack-dns` で受けて解決できる（Linux・Windows の実機で確認、beta.5）。短い名前（`host`）は、Linux は `resolvectl domain pinohub ~. <tailnet>` を Pinohub が実行して対応した（beta.7）。Windows は、検索サフィックスに管理者が要るので、完全な名前だけだった。beta.13 で、管理者権限のタスク `Pinohub Core Dns`（`dns.ps1`。起動だけ利用者ができる）が、tun の接続別 DNS サフィックスを設定するようにした（実機で `Set-DnsClient -ConnectionSpecificSuffix` を手で設定し、`ping 短い名前` が通ることは確認済み。タスク経由は未確認。設定の再作成が 1 回必要）。同じとき、Linux の検索ドメインが `Network:`（`3pino.github`）になっていたのを、ピアの名前の末尾（`tail695e9a.ts.net`）に直した。当初の案: tailnet の DNS（`100.100.100.100`）を tun に入れてコアに答えさせ（`hijack-dns` は入れてある）、OS 側を「このドメインをこの DNS に」と設定する。Windows は NRPT（`Add-DnsClientNrptRule -Namespace .<tailnet>.ts.net -NameServers 100.100.100.100`）と検索ドメイン（短い名前用）、Linux は systemd-resolved（`resolvectl dns/domain pinohub`）。どちらも管理者の権限が要る（Windows は設定のスクリプトに足す。Linux はコアにやらせるか、`resolvectl` の polkit）。tailnet の名前（`Network:`）はログイン後に分かる
3. ~~他のアプリがプロキシを使うこと（tauri-kit の `tauri-plugin-pinohub`）~~ やらない。**PC の他のアプリは tun を前提にする**（決めた）。アプリの通信は webview の `fetch` で、リクエストごとに SOCKS を指定できず、Rust 側で中継する作りにするのは大きい変更になる。tun があればプロキシなしで tailnet に届く。受け渡しの `proxy` は、Pinohub 自身のサーバー接続だけが使う（プラグインに `Server.proxy` を足す案も、使うアプリがないのでやめた）
4. ~~Linux の自動更新~~ **いまのままでよい**（実機で確認）。tauri-plugin-updater 2.13 は `.deb` のアプリを、`latest.json` の `linux-x86_64-deb` で見つけ、`pkexec dpkg -i` で入れ直す。`latest.json` にはすでにある。この PC では、beta.2 → beta.4 をアプリから更新でき、アプリも自動で再起動し、postinst の `setcap` も残った（tun が動いた）。AppImage は beta.9 から出さない（`release.yml` の `bundles: deb nsis`、`tauri.conf.json` の targets）。AppImage の利用者は、`latest.json` に自分の形式が無くなるので、.deb に入れ直す
5. ~~管理者の設定の掃除~~ 作った（beta.6）。NSIS のフック（`app/src-tauri/windows/hooks.nsh`）が、アンインストールのとき（更新の `/UPDATE` ではない）、UAC の承認を得てタスクと `%ProgramData%\Pinohub` を消す。makensis がローカルに無いので、CI のビルドと実機で確認する
6. Pinohub が強制終了されたとき、Windows の管理者のコアが残る（次の起動で引き継ぐ）。**残してよいとする**：残ったコアは tailnet を保っているだけで害が無く、終わらせる手段はある（アプリの「管理者の設定を削除する」、アンインストール、タスクスケジューラーの `Pinohub Core Stop`）
7. ~~OS の Tailscale と同時に動かすと、tailnet のアドレス範囲のルートと DNS が重なる~~ 作った（v0.3.11-beta.4）。当初は「tun だけ作らない」としたが、「OS の Tailscale は終了しないと使えない」に決め直した：OS の Tailscale を検出したら、内蔵コアを起動せず（状態 `conflict`）、Tailscale が止まると自動で起動する。Windows は終了・無効化のボタン、Linux はコマンドを表示。Android は、すでにアプリを検出して警告している
7b. 実機で、管理者の設定のやり直しが「コアのファイルが使用中」で失敗した（`%TEMP%\pinohub-setup.log`）。コアを止めてからファイルが解放されるまで待ち、コピーをやり直すようにした（beta.3）。失敗の理由は、設定の画面に残す
7c. 実機（Linux）で、Linux 側の Tailscale がログイン切れ（`NeedsLogin`）になり、Clip と SSH が通らなくなった。Pinohub の tun とは別の原因と見ているが、beta.2 を入れたときと時期が近く、完全には切り分けていない。Windows も、同じときに通らなくなり、PC の再起動で直った（原因は不明）
8. 名前の重なり（同じ PC で OS の Tailscale と両方を登録すると、デバイスが 2 台出る。`pinohub-<PC の名前>` にしてある）
9. バイナリのサイズ（約 60 MB）を減らすか（使わない機能はタグで外してある）

## 正式版前の確認

`v0.3.10` から `v0.3.11-beta.16` までの差分をレビューした。beta.17 で PC の着信を SSH と SMB に限定したところ、Orca の TCP 6768 に接続できなくなった。オンのときはアプリごとのポート制限を撤廃し、Pinohub のプロキシと API だけは着信を拒否する。オフのときはすべての着信を拒否する。Windows では管理者用の設定を一度作り直す。DNS サフィックスは共有ピアの多数決ではなく、自分のデバイスの完全な名前から取る。

コードと CI で確認できない項目:

- Windows: 新規インストールと beta.16 からの更新。管理者設定が古い場合、起動時に Windows の通知が一度出て、スイッチがオフ表示になることを確認する。Settings とタスクバーにはバッジを出す。ウィンドウを最小化・開き直しても、再承認が必要な間はタスクバーのバッジを維持する。スイッチをオンにして承認したら、両方のバッジが消えることを確認する。有効な管理者設定を再利用できる場合は、バッジも通知も出さない。タスクの起動・停止、短い名前の解決、Tailscale アプリとの切り替え、アンインストールも確認する。設定フォルダの所有者と権限も確認する。
- Windows と Linux: Apps タブからの自己更新と自動再起動。「ログイン時に起動」「他のアプリケーションでも使えるようにする」の設定と、ノードの状態が維持されるか確認する。別のデバイスから SSH・SMB・Orca に接続でき、Pinohub のプロキシと API には接続できないことも確認する。
- Linux: 自動再起動からの復旧。管理者だけが使える `/usr/lib/pinohub/pinohub-core` に権限が付き、通常の `/usr/bin/pinohub-core` に付かないことを確認する。ログイン後に DNS の認証を求めず、短い名前と完全な名前の両方を解決できるか確認する。polkit ルールは Pinohub 固有ではなく、対象ユーザーの他のプログラムにもリンクの DNS 操作を許可する。ログイン前の復旧は保証しない。
- Android と PC: 狭い画面でも IP が一行で、名前列との間が空きすぎないことを確認する。長い IPv6 が省略される場合も、コピーで全文を確認できる。Tailscale の管理画面への遷移も確認する。
