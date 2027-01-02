# tailnet とプロキシ（tunnel）

最終更新: v0.3.28

Pinohub の常駐サービスの中心。Android で **AdGuard（広告ブロック）・AdGuard VPN・tailnet** を同時に使う。
非公開の試作 neptuel（取り込んだあと、アーカイブした）から取り込んだ。設計は、この文書にまとめてある。考え方とコアは [LxBox](https://github.com/Leadaxe/LxBox) の `sing-box-lx`、電池の工夫は [lybox](https://github.com/3pino/lybox) から来ている。

## 制約

Android で動かせる `VpnService` は 1 つのみ。AdGuard は VPN として動くので、その枠を取る。他のものは、VPN ではなく**プロキシ**として AdGuard につなぐ。

AdGuard と AdGuard VPN は、どちらも任意。インストールされていないもの（と、設定で切ったもの）は使わない（`TunnelOptions.effective`）。

| AdGuard | AdGuard VPN | VPN を持つの | Pinohub の VPN が運ぶもの | tailnet 以外の行き先 |
| --- | --- | --- | --- | --- |
| あり | あり | AdGuard | （VPN なし。プロキシ） | AdGuard VPN |
| あり | なし | AdGuard | （VPN なし。プロキシ） | direct |
| なし | あり | Pinohub | すべて（AdGuard VPN 自身と Pinohub は除く） | AdGuard VPN |
| なし | なし | Pinohub | tailnet（`100.64.0.0/10`・`fd7a:115c:a1e0::/48`）と DNS のみ | ― |

AdGuard がないときは、`TunnelService`（`VpnService`）が tun inbound のインターフェースを作る（`openTun`）。DNS は常に Pinohub（`hijack-dns`）なので、tailnet の名前も引ける。Pinohub 自身は自分の VPN から外す（`addDisallowedApplication`）。このため、tun の `stack` は `gvisor` にする。既定の TCP の処理（system）は、Pinohub のソケットで応答するが、そのソケットは VPN の外なので、応答（172.19.0.2 宛て）がモバイル回線に出て行き、tun を通る TCP が全部止まる（ping と DNS は通る）。gvisor はコアの中で応答するので、ソケットを使わない。初めての起動で Android の VPN の許可を求める（アプリから起動したときに限る。自動起動では求められない）。Android の「VPN の常時接続」にも選べる。他のアプリが VPN を始めると、Pinohub は停止する（`onRevoke`）。

他のアプリ（AdGuard など）が常時接続になっていると、Android は許可の画面をすぐ閉じる。一度も許可していないアプリは、Android の VPN の設定の一覧にも出ない。そのときは「VPN の常時接続が AdGuard になっているため、起動できません」と出し、VPN の設定を開くボタンを付ける。

## つなぎ方（プロキシの形）

```
アプリ ──> AdGuard（ただ 1 つの VpnService。フィルタ・DNS）
             │  外向きのプロキシ: SOCKS5 127.0.0.1:<pinohub のポート>
             ▼
          pinohub（フォアグラウンドサービス。VpnService は使わない。127.0.0.1 の mixed inbound）
             ├─ tailnet のアドレス・MagicDNS の名前 ──> tailscale endpoint（tsnet、ユーザー空間）
             ├─ 除外するドメイン                   ──> direct
             └─ それ以外                           ──> socks 127.0.0.1:1080 = AdGuard VPN（SOCKS5 モード）

tailnet の相手 ──> tailscale endpoint ──>（ルール 5）direct ──> 127.0.0.1:<port>（KDE Connect の 1716 など）
```

- AdGuard VPN には、VpnService を使わない SOCKS5 モードがある（設定 → 高度な設定 → VPN モード → SOCKS5。既定は 127.0.0.1:1080、ユーザー名とパスワードが要る）。場所の選択は AdGuard VPN のアプリで行う
- 外向きの経由先を sing-box の `trusttunnel` にしないのは、AdGuard VPN のアカウントから TrustTunnel（`tt://`）の資格情報が取れないため。SOCKS5 モードが接続先になる
- AdGuard の「プロキシ」に、外向きのプロキシを 1 つ設定できる。それが Pinohub
- **ループを防ぐ**: Pinohub 自身の通信（DERP・コントロールサーバー・127.0.0.1:1080 への通信）は、AdGuard の VPN から除外する（AdGuard の除外するアプリに Pinohub を入れる）。そうしないと、Pinohub の通信が AdGuard → Pinohub と回る
- Tailscale の公式アプリは要らない（アカウントのみ使う）。公式アプリが VPN の枠を取ると、AdGuard が動けない

## 層

```
Tauri アプリ（Svelte の画面）                        app/src
  └─ hub プラグイン（Kotlin）                          app/src-tauri/plugins/hub
       └─ TunnelService（フォアグラウンドサービス）
            └─ libbox.aar = sing-box-lx + パッチ        core/
                 ├─ tailscale endpoint（sagernet/tailscale + 電池のパッチ）
                 └─ 外向きの outbound（socks → AdGuard VPN）
```

設定（sing-box の config）は、決まった形に、利用者の設定をいくつか入れて作る（`ConfigBuilder.kt`）。

## 設定の形

```
inbounds:   mixed 127.0.0.1:<port>、tun（AdGuard がないときのみ）
endpoints:  tailscale（認証キー・名前・状態の保存先・電池の方式）
outbounds:  exit（socks 127.0.0.1:1080）, direct
dns.servers: local、ts-dns（tailnet）、remote（DoH 94.140.14.140、exit 経由。exit があるときのみ）
dns.rules:  tailnet の名前 -> ts-dns、inbound=in, tun -> remote、それ以外 -> local
route.rules（この順）:
  1. inbound=tailscale, port=<port>            -> reject   # プロキシは、このデバイスの中のアプリのみが使う
  2. inbound=tailscale, udp, port=<OS の範囲>  -> reject   # 同じく、プロキシの UDP
  3. inbound=tailscale, rule_set=pinohub-share -> direct   # マウスとキーボードの共有: 承認したデバイスのみ
  4. inbound=tailscale, port=27824             -> reject   # その他からの、共有のポート
  5. inbound=tailscale                         -> direct   # tailnet から来た接続を、デバイスの中のアプリへ
  6. inbound=in, tun: sniff                               # AdGuard が IP で渡しても、ドメインの除外が効くように
     inbound=tun, protocol=dns: hijack-dns
  7. tailnet のアドレス・名前（100.64.0.0/10 など）-> tailscale
  8. プライベートなアドレス                      -> direct
  9. protocol=dns: hijack-dns                              # AdGuard の上流の DNS も pinohub が答える
 10. 除外するドメイン                            -> direct
  route.final                                  -> exit（AdGuard VPN を切っていれば direct）
```

ルール 1〜5 が大事: 相手がこのデバイスの tailnet のアドレスにつなぐと、endpoint は宛先を `127.0.0.1` に書き換えてルーターに渡す。ルール 5 が無いと `route.final`（exit）へ流れて、黙って失敗する。プロキシも `127.0.0.1` で待ち受けるので、その前のルール 1・2 で拒む。ルール 3・4 は [share.md](share.md)（3 は、許可した IP のファイルがある場合のみ）。

ルール 2 の範囲は、OS がソケットに自動で割り当てる番号（`/proc/sys/net/ipv4/ip_local_port_range`。読めないときは 32768〜60999。Android のアプリは SELinux の制限でこのファイルを読めないので、ふつうは後者。Android 15 のエミュレーターで確認）。プロキシの UDP のポートは OS が決めるので、範囲で拒む。そのため、**この範囲で待ち受けるアプリの UDP にも、tailnet からは届かない**（KDE Connect の 1716 などは範囲の外）。次にコアを更新するときに、コアの側で対象をプロキシに狭めて、このルールを外す。それまで、tailnet からこの範囲の UDP を受ける機能は作れない。

ルール 9: AdGuard は上流の DNS（暗号化なしの UDP）を、外向きのプロキシ経由で送る。AdGuard VPN の SOCKS5 は、続けて来た UDP の返事を落とすことが多い。返事が 1 つ落ちるたびに、AdGuard は 5 秒待つ。そのため Pinohub が答え、外へは DNS over HTTPS（TCP）で AdGuard VPN を通して問い合わせる。

## SOCKS5 の UDP（パッチ）

AdGuard は、1 つの UDP ASSOCIATE に、問い合わせごとに別のソケットから送る。sing の実装は、返事を最後に送ってきたソケットにしか返さない。そのため、他のソケットへの返事がなくなり、ページを開くたびに 5 秒単位で待たされていた。`core/patches/sing/0001-socks5-udp-reply-per-source.patch` が、送り元ごとに接続を分け、返事をその送り元へ返す。`core/build.sh` は、`sing-box-lx` の `go.mod` が求める版の `sagernet/sing` をモジュールのキャッシュから写し、パッチを当てて `replace` する。

## 電池

`core/patches/tailscale/0001-magicsock-power-profile.patch` が、`sagernet/tailscale` に `magicsock.PowerProfile`（ハートビート・直接の道の再試行・定期の STUN・netcheck のキャッシュ）を足す。`core/patches/sing-box-lx/0001-tailscale-power-policy.patch` が、endpoint の設定 `neptuel_power_mode`（`auto` | `stock` | `derp` | `relaxed`）を足し、既定のネットワークから方式を選ぶ（モバイル回線 → 中継（DERP）のみ）。設定の名前は neptuel で作ったときのまま。

## プロセス

Pinohub は、Android で 3 つのプロセスに分かれる。画面を閉じたあとに残るのは、常駐の部分と、同期フォルダがある場合の同期の部分。

| プロセス | 中身 | いつあるか |
| --- | --- | --- |
| `dev.pinohub.app`（コア） | `TunnelService`（libbox・Go のコア）、サーバーとの接続（`PushClient`）、通知、`LinkProvider`・`CoreProvider`・Shizuku の連携、起動時の受信 | 常駐サービスが動いている間。画面から呼ばれたときも |
| `dev.pinohub.app:ui`（画面） | `MainActivity`（Tauri の WebView と Rust）と `HubPlugin` | 画面を開いている間。閉じたあとは、Android がメモリを空けるときに終わらせる（タスクから消すと、すぐ終わる） |
| `dev.pinohub.app:sync`（同期） | Pinohub Sync の同期の処理（`SyncEngine`・`SyncProvider`・`SyncService`・`SyncJob`。[sync.md](sync.md#android-の-pinohub)） | 同期フォルダがある間と、追加している間。コアが bind する |

- 画面（`HubPlugin`）は、コアのものに直接触らない。`core/Core.kt` が `CoreProvider`（公開しない）に `call` で頼み、`core/CoreApi.kt` がコアのプロセスで処理して JSON で返す。大きな答え（診断ログのコアの部分・長いクリップの一覧）は、キャッシュのファイルで渡す（binder の 1 回の上限は 1 MB）
- 画面に残すのは、アクティビティが要るもの（ファイルの選択・VPN の許可・通知の許可・他のアプリや設定を開く）と、パッケージの情報のみで済むもの（アプリの版とアイコン）
- 設定（`TunnelSettings`）はコアのプロセスのみが読み書きする。SharedPreferences は、プロセスごとに中身を覚えていて、他のプロセスの書き込みが見えないため。サービスの起動・停止の intent も、`wantRunning` はサービスが自分で書く。設定の正本はファイルで、コアのプロセスが写しとそろえる（[data.md](data.md#android)）
- Shizuku の binder は、Shizuku と連携するコアのプロセスに来る。インストールと許可の依頼（`shizuku_request`）も、コアで行う
- 画面からファイルを選んだときの読む権限は、プロセスではなくアプリ（uid）に付くので、コアがそのまま読む
- Kotlin のログ（`AppLog`）は各プロセスが `native.log` に書く。行に `[core]`・`[ui]`・`[sync]` が付く（[diagnostics.md](diagnostics.md)）。レポートの「processes and memory」に、プロセスごとのメモリ（PSS とその内訳）が出る
- 画面のプロセスでは、androidx.startup のプロバイダ（`InitializationProvider`）が動かない（既定のプロセスにのみ属する）。`ProcessLifecycleOwner` が始まらず、Tauri の Rust が起動しないため、`MainActivity` が `InitializationProvider` の起動を自分で行う（`attachInfo`。`ProcessLifecycleInitializer` を直接呼ぶと、「遅延初期化できない」と例外になる）。外すと、起動したまま画面が真っ黒で固まる（v0.3.0）
- レポートの「exit_reasons」には各プロセスの終了が出る（`process=` で見分ける。画面のプロセスが終わるのは、ふつうのこと）。`native.log` に書く終了の理由は、コアのプロセスの分のみ

## 常駐が落ちるとき

落ちた原因は、Android が覚えている終了の記録（`ApplicationExitInfo`、Android 11 以上）で見分ける。`ExitReasons` が、起動のたびに前のプロセスの終了を `native.log` に書く。診断ログのレポートの「exit_reasons」には、新しい順に出る（理由・終了コードかシグナル・説明・重要度・メモリ）。理由の見方:

- `LOW_MEMORY`: メモリ不足。大きいプロセスから止められる。画面（Tauri の WebView）は別のプロセスなので、コアのプロセスは小さい（「プロセス」）
- `EXIT_SELF`: プロセスが自分で `exit()` した（Java の例外でもシグナルでもない）。Go のコアが回復できないエラー（`fatal error`、受け止められなかった `panic`）で終わると、終了コード 2 でこうなる。理由はレポートの「core crash reports」
- `SIGNALED`: シグナルで止められた。停止が 10 秒で終わらなかったときの自分の打ち切り（`native.log` に `did not finish` とスレッドの一覧が残る）か、システム
- `CRASH_NATIVE`: コアなどのネイティブのクラッシュ（レポートの「core crash reports」）
- `USER_STOPPED`: 強制停止、またはタスクからのスワイプ
- `OTHER` / `FREEZER` / `EXCESSIVE_RESOURCE_USAGE`: 電池・スタンバイバケット・フリーザーなどのシステムの制限
- 理由が無い停止: 他のアプリが VPN を始めた（`onRevoke`。ログに `VPN revoked`）か、アプリから停止した

Go のコアの最期の出力（`fatal error` や `panic` の理由と goroutine の一覧）は、libbox が作業フォルダ（`files/3pino-works/pinohub/secrets/libbox/`）の `CrashReport-pinohub.log` に書く。次の `Libbox.setup` で `crash_reports/<時刻>/go.log`（と `metadata.json`）へ移して、空のファイルを作り直すので、動いているプロセスでは、このファイルはいつも空。レポートの「core crash reports」（クラッシュの記録の部分）は、`crash_reports/` の新しい 3 件の先頭（理由が先頭にある）を出す。

終了コード 0 の `EXIT_SELF`（コードが `exit(0)` を呼んだ）は、Go のクラッシュではない（Go の `fatal error` は終了コード 2 で、`crash_reports/` に残る）。誰が呼んだかは、2 つで調べる:

- `ExitTrace`: Java の `System.exit` が呼ばれると、JVM のシャットダウンフックが `native.log` に「System.exit was called; callers」と、`System.exit` の中にいるスレッドのスタックを書く。何も書かれていなければ、ネイティブ（Go のコアの `os.Exit`）から終わっている
- `CoreLogs`: コアが動いている間は、`files/3pino-works/pinohub/local/core.running` がある。止め方が正常なら消える。次の起動で残っていれば、前の回は予期せず終わっている。その回のコアのログは `core.lost.1.log`（新しい 3 件を `core.lost.3.log` まで）に残し、レポートの「core log: a run that ended unexpectedly」に出す。更新による停止やユーザーの停止は、理由で分かるので残さない（`core.prev.log` に回す）。Tailscale の制御サーバーが終了を指示すると、コアは `exiting process with status N per controlplane` と書いて `os.Exit` する（sagernet/tailscale の `control/controlclient/direct.go`）ので、その行がこのログの末尾に出るはず

システムがプロセスを止めたあとの復帰は、まず `START_STICKY` に任せる。復帰の呼び出し（intent が null）は、`wantRunning` が false なら何もしない。`startForeground` が拒否されても、プロセスは終わらせず、ログに残す。

それでも戻らないことがある（`EXIT_SELF` のあと、アプリを開くまで数時間止まったことがあった）ので、その下に定期ジョブ（`Recovery`。実行は `RecoveryJob`）を置く:

- 15 分おき（`JobScheduler` の最短）。登録するのは、サービスを動かすとき（`wantRunning` を true にするとき）と、コアのプロセスの起動時（`wantRunning` が true のとき。更新や強制停止でジョブが消えていても戻る）。デバイスを再起動しても残る（`setPersisted`）
- ジョブは、`wantRunning` が true でコアが停止中なら、サービスを起動する。動作中・起動中・停止処理中は何もしない。`wantRunning` が false（ユーザーの停止、他のアプリの VPN、停止の打ち切り）なら、ジョブ自身を消す
- 起動しても動作中にならないとき、同じことを繰り返さない。起動の失敗をこのプロセスが見ていれば再試行しない（ユーザーが直すもの）。ジョブが起動した回数が、間に動作中を一度も見ずに 3 回になったら、それ以上は起動しない
- バックグラウンドからフォアグラウンドサービスを起動できるのは、電池の最適化から外したアプリのみ（Android 12 以上）。外していないと、システムが拒むことがある。拒まれたときは `native.log` に残る
- レポートの「アプリと状態」の「recovery job」行に、登録の有無・最後に動いた時刻と結果・最後に起動した時刻・電池の最適化が出る
- サービスの起動を続けて 2 回受けても、コアが 2 つ動かないように、ワーカーの中でも「停止中」を確認してから起動する

## PC

PC（Linux・Windows）では、Pinohub がコアを子プロセスとして動かし、Tailscale を別に入れなくても tailnet に入れる（OS の Tailscale の代わりになる）。AdGuard・AdGuard VPN との連携は Android のみ。

```
Pinohub（Rust。トレイに常駐する間のみ）               app/src-tauri/src/tunnel
  └─ pinohub-core（sing-box-lx + パッチ。子プロセス）     core/build.sh desktop
       ├─ mixed inbound 127.0.0.1:<ポート>（SOCKS5・HTTP）
       ├─ tailscale endpoint（ユーザー空間）
       ├─ tun inbound（tailnet のアドレスのみを入れる。権限が要り、無ければ作らない）
       └─ api サービス 127.0.0.1:<ポート>（状態を尋ねる API）

サーバーとの接続 ──> SOCKS5（名前もコアに解かせる） ──> tailnet
他のアプリ        ──> tun（tailnet のアドレスと名前。プロキシは使わない）
```

- **設定**: Android の `ConfigBuilder.kt` と同じ形で、使わないものを除いたもの。`tunnel/config.rs` が作る。`core/desktop-sample.json` は、決まった入力でのその出力で、Rust の試験が一致を確認し、`core.yml` が `sing-box check` に通す（コアが拒む設定を CI で見つける）。ポートと `api` の秘密は、起動のたびに作る。設定のファイルは認証キーを含むので、本人のみが読める（0600）
- **起動と停止**: Pinohub が動く間のみ。アプリと同じフォルダの `pinohub-core`（Tauri の `externalBin`。deb・NSIS に同梱）。落ちたら、2 秒から 1 分まで待ちを延ばして起動し直す（1 分動いたら戻す）。「設定」→「tailnet」の保存でも起動し直す。Pinohub が終わるとき（`RunEvent::Exit`）に止める。Pinohub が強制終了されて残ったプロセスは、次の起動で `core.pid` から止める（`pinohub-core` のときに限る）
- **Windows のサインアウト・シャットダウン**: 始まった後は、Pinohub はプロセスを起動しない（起動すると `0xc0000142` のダイアログが出て、サインアウトが止まる）。コア・adb・PowerShell などの起動はすべて `tauri_kit::session_end` を通す（`spawn`・`output`・`status`。`tokio::process::Command` は直前の `check()?`）。監視のループと拡張画面の取り込みの再開は、サインアウトが取り消されるまで待つ。終了処理でできなかった分は、次の起動かサインインで行う（仮想ディスプレイのアダプターは、タスク `Pinohub Display Off` がサインインのときに無効にする）。試験は `app/src-tauri/src/session_end_test.rs`（Windows）
- **状態**: `sing-box api tailscale status`（`BOX_API_URL`・`BOX_API_SECRET`）を、起動の直後は 1 秒おき、ログインを待つ間は 2 秒おき、動作中は 15 秒おきに実行して、`State`・`Network`・`Log in` の行を読む。`Running` になったら、プロキシを使う
- **ログイン**: Android と同じ。`NeedsLogin` のとき、ホームの「ログイン」で認証の URL をブラウザで開く。認証キー・別のコントロールサーバー（Headscale）・名前は「設定」→「tailnet」
- **サーバーとの接続**（`server/link.rs`）: コアが動作中なら、WebSocket と HTTP（クリップ）はプロキシを通る。コアが起動中・ログイン待ちの間は、つなごうとせず、待つ理由をホームに出す。**コアが無い**（開発のビルドで `scripts/fetch-core.sh --desktop` をしていない）なら、この PC のネットワークでつなぐ。OS の Tailscale が動作している間も同じ（下の「OS の Tailscale」）。**PC には内蔵コアをオフにする設定が無い**（以前の設定ファイルの `tunnel.enabled` は無視する）
- **ファイル**: `~/.3pino-works/pinohub/app/` の `secrets/core.json`・`secrets/tailscale-state/`（ノードの状態）・`logs/core*.log`・`local/core.pid`（[data.md](data.md)）
- **tun**: 常に使います（設定はありません。以前の設定ファイルの `tunnel.tun` は無視します）。tailnet のアドレスと DNS のみを tun に入れます。tailnet からこの PC のアプリに接続できます。Pinohub 自身のプロキシと管理用 API を除き、`127.0.0.1` のみで待ち受けるアプリにも接続できます。接続できる相手は tailnet のアクセスルールで制限してください。権限が無くて tun を作れないときは、プロキシのみで動き、着信を受け付けません。
- **画面の「他のアプリケーション」の行**: ホームと「設定」→「tailnet」では、許可が必要なとき（`tun` が `setup`・`outdated`）と、使えないとき（`unavailable`）のみ表示します。判定には `tun` のみを使い、接続の状態（`state`。「tailnet」の行が示す）は使わないので、起動や再接続で行が表示されたり消えたりしません。作成できなかった tun を再試行する間は、コアが起動するまで `tun` を変えません。初期設定の画面では、常に表示します。
- **Tailscale アプリ**: 動作中は内蔵コアを起動せず（状態 `conflict`）、通信を OS に任せます。Tailscale が止まると、自動で起動します。「Tailscale を終了」はサービスを停止しますが、自動起動は無効にしません。
- **MagicDNS**: 完全な名前（`host.tailnet.ts.net`）は、コアの `auto_route` が OS の DNS を tun に向け、`hijack-dns` で受けて解決します。短い名前のために、検索ドメインには、自分のデバイスの完全な名前のサフィックスを使います（共有されたピアの名前からは取りません）。Linux は `resolvectl`、Windows はタスク `Pinohub Core Dns` で設定します。
- **権限**:
  - **Linux**: `.deb` の postinst は、`root` と `sudo` グループのみが実行できる `/usr/lib/pinohub/pinohub-core` に `CAP_NET_ADMIN` を付けます。通常の `/usr/bin/pinohub-core` には付けません。権限が無い、または tun を付けたコアがすぐ終わるときは、プロキシに戻り、理由をホームに出します。権限が原因でなければ 10 分後にもう一度試します（値を変えての保存か Pinohub の再起動では、すぐに試します）。`50-pinohub.rules` はローカルでアクティブな `sudo` グループのセッションに限り、リンクの DNS 設定を許可します。この許可は Pinohub のプロセスには限定されません。
  - **Windows**: 管理者権限（UAC）を 1 回のみ求める（初期設定のログインの次の画面か、ホーム・設定の「許可」を押したとき。起動や更新の直後には出さない）。`%ProgramData%\Pinohub\core\`（管理者のみが書ける）にコアのコピー・設定・ノードの状態を置き、タスク `Pinohub Core`（最上位の特権・S4U。トリガーなし）と `Pinohub Core Stop` を登録する。以降、Pinohub はタスクを「始める」のみで、確認なしにコアを動かせる。**利用者がタスクを変えられたら、確認なしの管理者権限になる**ので、タスクの権限は「読む・始める」のみにし、タスクが動かすコアと設定も管理者のみが書ける場所に置く。その代わり、名前・認証キー・コントロールサーバーを変えたり、コアや管理者用の設定が更新されたりしたときは、許可をもう一度求める（下の「Windows の状態」）。ポートと `api` の秘密は、設定のときに決めて固定する。Windows は Hyper-V・WSL・Docker のために、使えないポートの範囲を予約し、再起動で動かす。固定したポートがその範囲に入ると、コアは `listen … bind: An attempt was made to access a socket in a way forbidden by its access permissions` で、すぐ終わる（タスクの結果は 1）。Pinohub は、起動の前にポートを自分で開いてみて、拒まれたら、許可をもう一度求める状態に戻す（新しいポートを決め直す）。タスクが動いている間は、ポートが使用中なので調べない。コアがすぐ終わった後は、他のプログラムが使っているポートも同じ扱いにする。アンインストールで全部消す（NSIS のフック）
  - タスク `Pinohub Core` が動かすのは、コアではなく `run-core.cmd`。`System32\cmd.exe /d` で動かす。`/d` が無いと、`cmd.exe` は利用者のレジストリの `AutoRun` を先に実行するので、利用者のプログラムが、タスクを始めて管理者権限を得られる（版 5 までの設定がこれ。許可し直すと直る）。コアを起動し、標準エラーを `core.stderr.log` に残す（タスクは捨てる）。起動のたびに、前の回の `core.log` と `core.stderr.log` を `core.prev.log`・`core.stderr.prev.log` に移す。コアの終了コードが、タスクの結果になる
  - タスク `Pinohub Core Dns` は、検索ドメインを設定する前に、状態ファイルのプロファイルから、ノードとログイン名のみを `logins.json` に書く（マウスとキーボードの共有が、自分の利用者を知るため。[share.md](share.md)）
  - このタスクのコアを Pinohub が終わるときに止めるのは `Pinohub Core Stop`（SYSTEM で `stop-core.ps1`）。`schtasks /End` が止めるのは `run-core.cmd` のみで、起動したコアは残る（実機で確認）。`stop-core.ps1` は、パスが `%ProgramData%\Pinohub\core\pinohub-core.exe` のコアを止めてから、タスクを止める。利用者の `pinohub-core`（tun なし）は止めない。強制終了後のコアは、同じ設定なら次の起動で再利用し、別の設定なら停止する
- **Windows の状態**（`elevated::choose`。試験は `what_runs_for_each_state_of_a_windows_pc`）:

  | 状態 | 動くもの | 画面 |
  | --- | --- | --- |
  | 初回、断った、許可なしで更新した（以前のスイッチがオフ） | プロキシ | 管理者権限が必要（許可） |
  | 許可した、コアが同じ版への更新 | 管理者用のコア | ― |
  | `logins.json` を書かない前の設定（`WITHOUT_LOGINS`）で、操作する相手を置いていない | 管理者用のコア | ―（共有の欄にのみ「許可」） |
  | 同じ設定で、操作する相手を置いている | 前に許可した管理者用のコア | 管理者権限が必要（許可） |
  | 更新でコアが新しくなった（断っても同じ） | 前に許可した管理者用のコア | 管理者権限が必要（許可） |
  | 名前・認証キー・コントロールサーバーを変えて、断った | プロキシ | 管理者権限が必要（許可） |
  | 残せないほど古い設定、固定ポートが使えない、タスクが無い | プロキシ | 管理者権限が必要（許可） |
  | 前の管理者用のコアが起動できない | プロキシ | 管理者権限が必要（許可） |
  | 許可した今のコアが起動できない | プロキシ（10 分後に試し直す） | 理由（ボタンなし） |
  | 同じ PC の別のユーザーが許可した（許可できるのは 1 人） | プロキシ | 理由（ボタンなし） |
  | 管理者でないユーザー | プロキシ | 理由（ボタンなし） |
  | Tailscale アプリが動作中 | コアなし | Tailscale アプリが動作中 |
  | アンインストール | タスクと `%ProgramData%\Pinohub\core` を削除 | ― |

  通知は、起動のときに、許可するものが前に通知したものと違う場合のみ出す（`tunnelNotice`）。管理者かどうかは、`whoami /groups` の `S-1-5-32-544` で見る。
- **古い管理者用のコア**: 残すのは、`%ProgramData%` のコアのハッシュと今のオプションから、`setup.json` の指紋が作れるときのみ（許可で置いたファイルのまま、同じオプション）。状態を尋ねるのは、アプリに同梱した新しいコアの `api` コマンド。新しいアプリで前の設定や API が使えなくなる変更、または前のコアを動かしてはいけない修正（セキュリティ）を入れるときは、`SETUP_VERSION` を上げて、`OLDEST_USABLE_SETUP` も同じ値にする。そうすると、許可するまではプロキシになる。ただし、古いタスクとコアは残り、そのユーザーのどのプログラムからも始められる。無くすには許可が要るので、脆弱性の修正では、リリースの説明で「許可」を押すように伝える。
- **次にコアを上げるときの確認**（`core.release` の `TAG` を変えると、試験 `a_new_core_comes_with_a_decision_on_the_old_ones` が失敗する）:
  - 前の管理者用のコアを動かし続けてよいかを決める（上の定数）。
  - Android の設定の、UDP のポートの範囲の規則を外す（[設定の形](#設定の形)のルール 2）。
  - 管理者用と利用者用のノードの状態は別々で、管理者用へのコピーは最初の許可の 1 回のみ。許可し直した後やプロキシに戻ったときに、ログインを求められないことを実機で確認する。
  - タスクが動作中のまま API が応答しないと、プロキシに戻らない（`session_elevated`）。前のコアに新しいアプリから尋ねられることを確認する。
- **CI**: Linux は、本物のコアが権限なしで失敗し、`CAP_NET_ADMIN` ありで tun の経路を作ることを確認する（`scripts/test-tun-privilege.sh`）。Windows は、管理者のランナーで、設定・タスクの起動・更新後に前のコアが動くこと・許可での置き換え・アンインストールのコマンド、利用者の `AutoRun` が実行されないこと、設定の失敗で前のコアが残ること、タスクの削除・ポートの使用中・読めない設定でプロキシに戻ること、`display` フォルダが先にある状態での設定と追加ディスプレイの設定を確認する（`privileged_windows_…`）。UAC の画面・管理者でないユーザー・NSIS のアンインストーラーは、実機で確認する。
- **他の 3pino のアプリは tun を前提にする**（アプリの通信は webview の `fetch` で、リクエストごとに SOCKS を指定できないため）。受け渡しの `proxy` は、いまは Pinohub 自身のみが使う
- **tun のアドレス**: デバイス自身は `198.19.0.1/30`（IPv6 は `fdfe:dcba:9876::1/126`）。Android の `172.19` は Docker と重なるので、PC では使いません。tun に入れるのは `100.64.0.0/10` と `fd7a:115c:a1e0::/48` のみで、インターネットの通信は OS のままです。`core/desktop-sample-tun.json` も、CI が `sing-box check` に通します。
- **tailnet に登録する名前**: 既定は `pinohub-<PC のホスト名>`（`default_hostname`）。同じ PC で OS の Tailscale にも登録しても、別のデバイスとして出ます。
- **配布と更新**: `.deb` と NSIS のインストーラーのみ（`release.yml` の `bundles: deb nsis`）。Linux の自己更新は、tauri-plugin-updater が `latest.json` の `linux-x86_64-deb` を見つけ、`pkexec dpkg -i` で入れ直します（beta.2 から beta.4 へ、アプリから更新でき、自動で再起動することを実機で確認）。
- **Windows の更新とコア**: 入れ先の `pinohub-core.exe` は、動いていると上書きできない。(1) アプリは、更新の準備（`tauri-plugin-update-restart` の interrupt）でコアを終わらせ、起動し直さない（`stop_for_update`）。90 秒たっても Pinohub が動いていれば、更新は行われなかったので、起動し直す。(2) インストーラーは、書き込みの前にアプリを終わらせ、次に入れ先のコアを終わらせる（NSIS のフック）。(1) の無い版からの更新は (2) で対応する。プロセスは実行ファイルのパスで選ぶので、`%ProgramData%` の管理者用のコアは対象外で、管理者権限の確認も出ない。
- **設定のスクリプト**: `%ProgramData%\Pinohub` は、先に誰が作っていても、所有者と権限を置き換える（利用者は読むのみ。追加ディスプレイの設定も同じ）。新しいコアは別の名前でコピーし、アプリが許可を求めたときのハッシュと比べてから置き換える。置き換えの途中で失敗したら、前のコア・`config.json`・`setup.json` に戻す。
- **アンインストール**: NSIS のフック（`app/src-tauri/windows/hooks.nsh`）が、アンインストールのとき（更新の `/UPDATE` では動かない）、UAC の承認を得て、タスクと `%ProgramData%\Pinohub` を消します。
- **強制終了のあと**: Windows の管理者権限のコアは残りますが、tailnet を保つのみで害は無いので、残してよいことにしています。止めるのは、アンインストールか、`Pinohub Core Stop`。
- **設定の失敗**: 管理者権限での設定（`tunnel/elevated.rs`）の記録は `%TEMP%\pinohub-setup.log`。コアのファイルが使用中で上書きできないことがあるので、コアを止めたあと、解放を待ってからコピーし直します。
- **コアの大きさ**: Linux・Windows とも約 60 MB（使わない機能は、ビルドのタグで外してあります）。ビルドは GitHub Actions のみ（`core/build.sh desktop`、`core.yml`）。タグ `core-N` を公開し、`core/core.release` を上げます。
- **開発**: `scripts/fetch-core.sh --desktop` で `app/src-tauri/binaries/` に置く（ビルドと `cargo test` にも要る）。コアを使わずに試すときは、`PINOHUB_CORE`（コアのパス）で差し替えられる

## デバイスの名前

Pinohub と 3pino Works のアプリで出すデバイスの名前は、tailnet の名前（MagicDNS の短い名前。例: `kaz-win10`）です。

- **`pinohub-`**: コアが tailnet に登録する名前の先頭の `pinohub-` は、出さず、対象外の条件でも比べない（OS の Tailscale が動作中の間と同じ名前になる）。
- **出どころ**: コアの状態の `selfDns` の最初の区切り（PC は `device_name.rs`、Android は `DeviceName.kt`）。PC で内蔵コアを使わない間（OS の Tailscale が動作中など）は、`tailscale status --json` に聞く。
- **保存**: 最後に分かった名前を保存し（PC は `app/local/device.json` の `tailnet_name`、Android は本体のプロセスの設定）、未接続の間はそれを使う。一度も分かっていなければ、OS の名前（PC はホスト名、Android は機種名）。
- **改名**: 状態を読み直して変わっていれば、サーバーにつなぎ直して `hello` で伝え、Sync にも渡す。Android は、接続中は 10 分ごとにも読む。
- **一覧**: tailnet のデバイスの一覧も、それぞれの `dns` の最初の区切りで出す（`devices.ts` の `shortName`）。

## コア（libbox.aar）

- `core/build.sh` が、`core/core.pin` の `sing-box-lx` のタグと `sagernet/tailscale` のコミットを取り、`core/patches/**` を当てて、arm64 の `libbox.aar`（`core/build.sh android`）と、PC の `pinohub-core-x86_64-unknown-linux-gnu`・`pinohub-core-x86_64-pc-windows-msvc.exe`（`core/build.sh desktop`。cgo なしの Go で、Linux 上で両方作る。タグは `with_gvisor,with_quic,with_utls,with_tailscale,with_lx_command` など）を作る。CI は `.github/workflows/core.yml`（タグ `core-*` で、3 つを 1 つのリリースに載せる）
- アプリのビルドは、`core/core.release` が指すリリースの `libbox.aar`（Android。`scripts/fetch-core.sh` が `app/src-tauri/libs/` に置く）と `pinohub-core-*`（PC。`scripts/fetch-core.sh --desktop` が `app/src-tauri/binaries/` に置く）を使う。hub プラグインは compileOnly で参照し、アプリのモジュールが同梱する（ライブラリはローカルの `.aar` を同梱できないため）
- コアを作り直したら、タグ `core-<番号>` を push し、`core.yml` がリリースを出したあとで `core/core.release` の `TAG` を上げる
- 次にコアを更新するときは、tailnet から拒む UDP をプロキシの分に狭め、`ConfigBuilder` の範囲の規則を外す（[設定の形](#設定の形)のルール 2）

## 実機で確認したこと（neptuel、Pixel 9a・Android 17）

うまくいかなかったことと、直し方:

1. **他の VPN アプリが枠を取っている・常時接続になっている**: AdGuard が始まらない（ログに `UserCanceledVpnProfileCreation`）、Pinohub のソケットが `Network.bindSocket` で `EPERM`。止めて、常時接続を切る（`settings get secure always_on_vpn_app`）
2. **バイパスできない VPN（AdGuard も）の中では、物理ネットワークへの bind が許されない**: `autoDetectInterfaceControl` は bind を試し、だめなら既定の経路を使う。ループを防ぐのは、Pinohub を AdGuard の VPN から除外すること（`dumpsys connectivity` で、VPN の `Uids` に Pinohub の uid が無いことを確認する）
3. **AdGuard VPN の SOCKS5 モードは、ユーザー名とパスワードが要る**（無いと `unsupported auth method: 255`）
4. **AdGuard は既定で `100.64.0.0/10`（CGNAT = tailnet）を VPN から除外する**: tailnet への通信がプロキシに届かない。AdGuard → 設定 → 一般設定 → 詳細設定 → ローレベル設定 →「フィルタリング対象外の IPv4 範囲」から消す
5. AdGuard には AdGuard VPN との連携（AdGuard VPN を VPN モードにすると、AdGuard の外向きのプロキシが AdGuard VPN になる）がある。Pinohub を挟むときは、AdGuard VPN を SOCKS5 モードにし、外向きのプロキシを Pinohub にする
6. **AdGuard の HTTPS フィルタリングがオンだと、多くの通信が失敗する**: オフにする（自動化には切り替えが無い。設定ファイルで直す）

画面の「接続確認」が、このうち確認できるものを順に見て、直す場所を示す。AdGuard の設定（プロキシ・HTTPS フィルタリング）は、他のアプリからは読めない。プロキシは、Pinohub に通信が届いているかで判断する。VPN の常時接続の設定は、新しい Android ではアプリから読めないので、Shizuku があれば shell で読む。起動の直後（15 秒）は、問題があっても「起動中」とのみ出す。ホームでは、問題がなければ「動作中」に緑のチェックを付け、問題があればその下に並べる。その下に、通信の経路（全体と tailnet）を、通るアプリの順のリストで出す。

診断ログのレポート（[diagnostics.md](diagnostics.md)）には、通信の診断も入る（`tunnel/NetState.kt`・`tunnel/NetProbe.kt`）。「見た目は正常なのに、一切通信できない」ときに、どの層で切れているかを、レポートのみで読むためのもの:

- 「device and networks」: 機内モード・グローバルプロキシ・プライベート DNS・データセーバー・電池セーバー・Doze・スタンバイバケット・時計（自動の時刻がオフか）。続けて、すべてのネットワークの種類（WIFI・CELLULAR・VPN）・`VALIDATED` などの属性・DNS サーバー・経路・MTU
- 「アプリと状態」の「server (push)」: サーバーのアドレスと、接続の状態・直前のエラー
- 「connection test」: 経路ごと（Pinohub 自身の既定の経路と、他の各ネットワークを単独で）に、DNS・IP アドレスへの TCP（DNS を使わない）・UDP の DNS・HTTPS（`generate_204`）を、時間つきで試す。上から読めば、「下のネットワークも通らない」「VPN の経路のみ通らない」「DNS のみ失敗」「HTTPS のみ失敗」「UDP のみ失敗」が `=>` で始まる行に出る。HTTPS では、サーバーの `Date` と比べた時計のずれも出す。AdGuard VPN の SOCKS5 の応答と、Pinohub のプロキシを通した取得も試す（対象は [diagnostics.md](diagnostics.md#画面)）
- 各テストは 5 秒で切り、経路のテストは全体でも 12 秒で打ち切る。プロキシを通した取得も 12 秒まで
- テストは、診断ログの画面の「通信テスト」を押したときのみ行う。レポートには直近の結果と時刻が入る（通信できなくても、レポートはすぐ作れる）

AdGuard VPN を VPN モードにすると、SOCKS5 が閉じ、Pinohub に通信が来なくなる（連携で、AdGuard の外向きのプロキシが AdGuard VPN になるため）。VPN をどのアプリが持っているかは、ふつうのアプリには見えない。そこで「VPN がある・SOCKS5 が閉じている・Pinohub に通信が来ない」がそろったら、VPN モードとみなし、「AdGuard VPN の動作モードが SOCKS5 ではありません」のみを出す（他の項目は、その結果でしかないので隠す）。

## AdGuard の設定ファイル

AdGuard は設定を zip にエクスポート・インポートできる（AdGuard VPN には無い）。中身は `json/*.json`・フィルタ・ユーザースクリプトと `Manifest.mf`。一部のみを選んでエクスポートすると、選ばなかった項目は `null` になる。ただし、すべてエクスポートしても、一度も変えていない項目は `null` のことがある（入れたばかりの AdGuard の `HttpsFilteringEnabled` など）。そのため `null` も「直すもの」として扱い、ファイル自体が無いときのみ「分からない」とする。初期設定と「設定」→「AdGuard と AdGuard VPN」でファイルを選ぶと、Pinohub（`tunnel/AdGuardBackup.kt`）が次を読む。

| ファイル | キー | あるべき値 |
| --- | --- | --- |
| `filtering_settings.json` | `TrafficFilteringPermissionsList["dev.pinohub.app"]` | `false`（AdGuard を経由しない。`null` は既定 = 経由する） |
| `outbound_proxy_settings.json` | `OutboundProxyEnabled`・`SelectedProxyId`・`OutboundProxiesList` | 有効で、選んだものが SOCKS5 `127.0.0.1:<ポート>` |
| `protection_settings.json` | `ExcludedIPv4Routes`（1 行に 1 つ、`//` は注釈） | `100.64.0.0/10` に重なる範囲が無い |
| `https_filtering_settings.json` | `HttpsFilteringEnabled` | `false` |
| `integration_settings.json` | `IntegrationEnabled`（AdGuard VPN との連携） | `false` |
| `automation_settings.json` | `AutomationEnabled`・`AutomationPinCode` | `true`。パスワードを Pinohub の設定に入れる。無効でも、AdGuard が作ったパスワードがあれば、それで有効にする |

AdGuard の zip には、圧縮しないエントリーで、大きさをデータの後ろに書いたもの（データディスクリプタ付きの STORED）がある。Java の `ZipInputStream` はここから先を読めない（Android では、エラーにならずに読み終わったことになる）。そのため、いったんファイルに写して `ZipFile`（末尾の目次から読む）で読む。

違うものがあれば、そのキーのみを書き換えたコピーを `Download/pinohub/adguard_settings_pinohub.zip` に作る（他のエントリーはそのまま写す）。プロキシは、既存の項目を残して Pinohub の項目を足し、それを選ぶ。ユーザーが AdGuard でインポートする。確認したのは AdGuard 4.16.2（`Manifest.mf` の `id` 88）のエクスポートのみ。
