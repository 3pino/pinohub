# アプリのインストールと更新（installer）

最終更新: v0.3.24-beta.2

Android の「Apps」では [Shizuku](https://github.com/RikkaApps/Shizuku) を使い、shell 権限で `pm install` する。Pinohub の初回導入は [README](../README.md#インストールと初期設定) を参照。

## Shizuku

Shizuku の API（`moe.shizuku.privileged.api`）に応えるものなら、どれでもよい。動作しているかは、API が応えるか（`ShizukuShell.state`）で見るので、下のどれでも検知する。画面（初期設定と「アプリ」）で紹介するのは、Shizuku と Shizuku-Next のみ（`lib/apps.ts` の `SHIZUKU_SOURCES`）。

| アプリ | メモ |
| --- | --- |
| [Shizuku](https://github.com/RikkaApps/Shizuku) | 本家 |
| [Shizuku-Next](https://github.com/rushiranpise/Shizuku-Next) | 同じパッケージ名で置き換える。署名が違うので、本家は先にアンインストール |
| [Shizuku+](https://github.com/thejaustin/ShizukuPlus) | 本体は `af.shizuku.plus.api`。本家の代わりにするなら Drop-In 版（または Compat Hub） |
| [Porter](https://github.com/d4rken-org/porter) | 同梱の Porter Compatibility で、Shizuku として使える |

root が無いと、Shizuku はデバイスを再起動するたびに止まる（ワイヤレスデバッグで開始し直す）。「アプリ」の画面が、入っていない・動いていない・許可が無い、を見分けて知らせる。

## 入れる手順（`installer/Installer.kt`）

アプリが自分の更新を頼んだときは、1 の版の代わりに、アプリが渡したタグを使う（`installer/AppUpdates.kt`。入っている版より新しいものに限る）。2 から先は同じ。

1. 最新のリリースの版: `https://github.com/<repo>/releases/latest` のリダイレクト先（`/releases/tag/<タグ>`）から読む（API を使わないので、回数の制限が無い）。「アプリ」の「ベータ版」がオンなら、`https://github.com/<repo>/releases.atom`（新しいリリース 10 個。プレリリースも含む）のタグも読み、いちばん新しい版を使う。版の比べ方は semver と同じ（`0.2.0-beta.10` > `0.2.0-beta.9`、`0.2.0-beta.1` < `0.2.0`）。新しい順に 3 つまで見て、**入れるファイル（APK）が取れるいちばん新しいもの**を使う。下書き（ドラフト）や、ビルドの途中で見えているタグは、ファイルが取れない（404）ので、紹介しない（`latest.json` ではなくファイルそのものを見る。Android 専用アプリ（Widfull）には `latest.json` が無いため）
2. APK を取る: 名前は [works のリリース規約](https://github.com/3pino/works/blob/main/docs/release.md) に従う（`<アプリ>_<版>_android-arm64.apk`）。GitHub と配布ファイルのホストに限定し、内部ストレージ（`no_backup/apks/`。他のアプリは書き換えられず、バックアップにも入らない）の更新ごとのフォルダに置く。処理後は削除し、残ったもの（Pinohub 自身の更新など）は、次の起動で消す
3. Android 自身に APK を読ませて確認する: パッケージ名・版がリリースと同じか、署名の証明書（SHA-256）が**カタログに固定したもの**か。入っているアプリの署名が違えば、入れる前に止める
4. 入れる直前に 3 をもう一度行い、Shizuku で `pm install -r -i dev.pinohub.app --user current -S <大きさ>` に標準入力で渡す（shell は内部ストレージを読めない）

## 動いているアプリと Pinohub 自身（`installer/ScreenInstall.kt`）

「アプリ」の画面の更新は、アプリに作業を尋ね、保存させてから入れる（tauri-kit の `tauri-plugin-update-restart`。`UpdateRestartClient` が `<パッケージ>.updaterestart` に尋ねる）。

1. ボタンを押した直後に、対象の作業を尋ねる（`update_work`）。作業の途中のときのみ、確認を出す。動いていないアプリ（`pidof`）には尋ねない
2. 取得と確認
3. `pm install` の順番が来たら `prepare`（保存と中断）。新しい作業があれば、もう一度確認する
4. 保存できない・答えが無いで、アプリの画面が前面に無い場合は、Shizuku でそのアプリを前面に出して、もう一度頼む（`installer/FrontSave.kt`。背景の画面は動かず、保存に答えられないことがある）。その後は Pinohub の画面に戻る
5. それでも保存できない場合は、未送信の内容が失われることがあると示して、更新するかを聞く。「更新」を選んだ場合のみ、保存なしで入れる
6. 仕組みの無い版（と `status` に答えないアプリ）は、そのまま入れる（Android がアプリを終了させる）

画面から更新したアプリは開かない（前面は Pinohub）。アプリが自分で頼んだ更新（[link.md](link.md#更新を頼むandroid)）は、もう一度開く。

Pinohub 自身の更新:

- 作業は、クリップの送信と保存、拡張画面の接続。常駐の作業なので、Kotlin の `UpdateRestart.begin` で登録し（`core/UpdateWork.kt`）、Pinohub 自身の `dev.pinohub.app.updaterestart` に尋ねる。tailnet が切れるので、他のアプリの通話・送信・転送も確認に含める
- 他のインストール（アプリが頼んだものを含む）が終わるのを待つ
- 画面の状態を保存する（tauri-plugin-update-restart の `prepare`）。拡張画面を終わらせ、保存中のクリップは中止する
- 他のアプリの結果と、画面が前面かを `local/` に残す（`installer/SelfUpdate.kt`）
- Android が Pinohub を入れ替えるときにプロセスが終わる。`pm` は Shizuku の側で動いているので、入れ替えは最後まで進む。更新のあと（`MY_PACKAGE_REPLACED`）、止めていなければ常駐サービスが自動で始まる。画面が前面だった場合は、Shizuku で画面を再表示する。次の画面は、残した結果を 1 回だけ表示する
- 設定の画面の更新（システムのインストーラー）も、同じく待ち、保存し、`MY_PACKAGE_REPLACED` で画面を再表示する（Shizuku が使える場合）

## カタログ（`installer/Catalog.kt`）

| アプリ | パッケージ | リポジトリ |
| --- | --- | --- |
| Pinohub | `dev.pinohub.app` | 3pino/pinohub |
| Disnans | `dev.disnans.app` | 3pino/disnans |
| Fixplor | `dev.fixplor.app` | 3pino/fixplor |
| Hastrok | `dev.hastrok.app` | 3pino/hastrok |
| Offsave | `dev.offsave.app` | 3pino/offsave |
| Widfull | `dev.widfull.app` | 3pino/widfull |

apps.json で `beta` のアプリは、ベータ版がオンのときのみ一覧に出ます。

中身（名前・パッケージ・リポジトリ・証明書の SHA-256・説明・ベータ版か）は、[3pino/works の apps.json](https://github.com/3pino/works/blob/main/apps.json) から `scripts/works-apps.mjs` が書く `installer/CatalogEntries.kt`（手で直さない）。APK を出すアプリが全部入る。Pinohub の説明は「このアプリ」に置き換える。アプリの鍵や説明を変えるときは、apps.json を変えて works をリリースし、`scripts/works-apps.mjs` の固定を上げて実行する（CI の `--check` が、ずれを見つける）。アプリを足すときは、`AndroidManifest.xml` の `<queries>` にもパッケージを足す（入っているかを見るため）。

## AdGuard と AdGuard VPN（`Companions.kt`、`Installer.installCompanion`）

公式サイトのダウンロードボタンと同じリンクから APK を取り、Shizuku で入れる（初期設定と「アプリ」の画面）。未インストールのときは、版を比べず、リンクが返したものを、パッケージ名と署名が合えば入れる。更新は下の「依存関係の更新」。

| アプリ | リンク | リダイレクト先 | 証明書の SHA-256 |
| --- | --- | --- | --- |
| AdGuard | `https://agrd.io/apk` | `static.adtidy.org` | `bdcc3c69c26d4627773ae6d7e7e5b2c89e94ed8dc02261525ff80ac4c9412db7` |
| AdGuard VPN | `https://agrd.io/android_vpn_apk` | `static.adtidy.net` | `d2a1529cdff93bef67e50259326f248f82f0e0bc8443e714eedb87a05aca2415` |

Play ストアの AdGuard VPN は、署名が違うことがある（Play の署名）。そのときは上書きできないので、先にアンインストールする。

## 依存関係の更新（`installer/CompanionUpdates.kt`）

Shizuku・AdGuard・AdGuard VPN は、新しい版があると「アプリ」の「依存関係」の行に「更新」が出て、「すべて更新」にも入る。入っているものの署名が、固定したもの（`Companions.UPDATABLE`）と違うとき（Shizuku-Next、Play ストアの AdGuard VPN など）は出さない。

| アプリ | 新しい版の調べ方 | 取る APK |
| --- | --- | --- |
| Shizuku | `RikkaApps/Shizuku` の `releases/latest` のタグ（番号のみを比べる） | そのリリースの `-release.apk`（名前にビルド番号が入るので、GitHub の API で一覧を読む） |
| AdGuard・AdGuard VPN | ダウンロードのリンクの APK の `versionCode`（`installer/ApkManifest.kt`） | 同じリンク |

- AdGuard の 2 つのリンクは版を公開していないので、APK の `AndroidManifest.xml` だけを Range で読む（数百 KB。`ETag` が同じ間は HEAD のみ）。GitHub の `AdguardTeam` は、AdGuard VPN の APK を置いていない
- 入れるのは、ダウンロードした APK のパッケージ名と署名が合い、`versionCode` が上がるときのみ。`pm install` はファイル全体を受け取ってから入れ替えるので、途中で切れても、入っている版が残る
- Shizuku は、本体を入れ替えてもサービスが動き続ける（開始し直しは要らない）。順番は他のアプリと同じ
- AdGuard と AdGuard VPN の入れ替えは VPN が切れるので、他のダウンロードが終わるのを待つ。接続していたときは、接続が戻るまでを更新とする。自分で戻らなければ、Automation（[tunnel.md](tunnel.md)）で頼む

## PC（Linux・Windows）

デスクトップ版の「アプリ」の画面も、同じ 4 つの操作（一覧・ベータ版・インストール／更新・開く）を、Rust（`app/src-tauri/src/apps/`）で行う。Shizuku は要らない。Pinohub 自身は、この一覧と、設定の画面の更新（updater）から更新する。

手順は Android と同じ形:

1. 最新の版: Android と同じ（`releases/latest` のリダイレクトと、ベータ版のときは `releases.atom`。配布ファイルを取得できる版に限る）
2. ファイルと、その `.sig` を GitHub から取る（`github.com` と `*.githubusercontent.com` に限定。HTTPS のみ）。名前は works のリリースの決まり: `<アプリ>_<版>_amd64.deb`・`_x64-setup.exe`
3. **署名を確認する**: `.sig`（minisign）を、カタログに固定した公開鍵（apps.json の `updaterPubkey`。各アプリの `tauri.conf.json` の `plugins.updater.pubkey` と同じ）で確認する。合わなければ入れない。一覧は `apps/catalog_entries.rs`（`scripts/works-apps.mjs` が書く。どのアプリを載せるかは、そのスクリプトの `PC_APPS`）
4. OS ごとに入れる
5. アプリの入れたあとの処理があれば実行する（`apps/after_install.rs`。下の「入れたあとの処理」）

| OS | 入っているかの見分け方 | 入れ方 |
| --- | --- | --- |
| Linux | `dpkg-query` | `pkexec dpkg -i`（パスワードを聞かれる） |
| Windows | レジストリの `Software\Microsoft\Windows\CurrentVersion\Uninstall\<アプリ>`（`DisplayVersion`・`InstallLocation`・`MainBinaryName`。HKCU の次に HKLM） | インストーラーを `/P`（進捗のみ表示）で動かす |

- Linux は `.deb`、Windows は setup.exe を入れる
- アプリごとの違い（インストーラーが付ける名前 `product`、全ユーザー向けか）は、apps.json に無いので `scripts/works-apps.mjs` の `PC_TRAITS` に書く。Kakiume は、deb のパッケージも実行ファイルも Windows の登録名も `kakiume-tool`（`productName`）。Windows のインストーラーは全ユーザー向け（`perMachine`）で管理者権限を求めるので、PowerShell の `Start-Process -Verb RunAs` で動かす（確認の画面が出る。取り消すと「管理者権限の認証が取り消されました」）。Kakiume の IME は、deb の依存（`fcitx5`）が入っていないと `dpkg -i` が止まる
- ベータ版のスイッチは、Kakiume にも効く（`v0.11.11-beta.1` のようなタグが入る）
- ベータ版の設定は、`settings.jsonc` の `beta`（[data.md](data.md)）
- 試験: `cd app/src-tauri && cargo test`。GitHub や、この PC のインストール済みの一覧を読む試験は `--ignored`（`PINOHUB_SIGN_FIXTURE=<.deb と .sig のあるフォルダ>` で署名の試験も）

### 入れたあとの処理

アプリごとの入れたあとの処理は、カタログの `after_install`（`scripts/works-apps.mjs` の `PC_TRAITS` の `afterInstall`）で指定する。Linux のみで、入ったアプリのプログラム（`/usr/bin/<product>`）を Pinohub の権限（利用者。`pkexec` は使わない）で実行する（Windows は何も実行せず、何も表示しない）。1 個の更新、「すべて更新」、初めてのインストールどれでも実行する。失敗してもインストールは成功とし、必要なときのみ画面で伝える。結果は診断ログの `app.log` に残る。

| アプリ | 処理 | 終了コード |
| --- | --- | --- |
| Kakiume（`ReloadIme`） | `kakiume-tool --reload-ime`。fcitx5 を再起動して新しいファイルを読み込ませる（方法は Kakiume の development/architecture.md） | 0: 再起動した・fcitx5 が動いていない。2: オプションの無い古い版（使い方を出して終わり、ウィンドウは開かない）。どちらも何も伝えない。それ以外（実行できない・60 秒で終わらないを含む）は「fcitx5 の再起動が必要」を表示する |

60 秒で終わらなくても、処理は止めない（仮想キーボードを切った途中で止めると、切れたままになる）。

### 動いているアプリ（`apps/running.rs`）

動いているアプリは、Pinohub が終了させて、新しい版で再起動する。使うのは tauri-kit の `tauri-plugin-update-restart`（作業の確認、保存して終了・再起動、復元）。

| | Windows | Linux |
| --- | --- | --- |
| 順番 | 保存して終了（`exit`）→ インストーラー → 起動 | `pkexec dpkg -i` → 保存して再起動（`restart`） |
| 仕組みの無い版 | インストーラーが終了させる → 起動 | SIGTERM → 起動 |
| インストールの失敗・認証の取り消し | 旧版を起動する | 旧版が動き続ける |

- 確認は、途中の作業（通話・送信・ファイル操作など）があるときだけ出す。Pinohub を更新するときは、他のアプリの通話・送信・転送も含める（Pinohub の tailnet が切れるため）。インストールの前に始まった作業は、もう一度確認する（`apps/confirm.rs`）
- Pinohub が仕組みの無い版（と、応答の無いアプリ）を終了させるときは、入っているプログラムを動かしている、この利用者のプロセスのみを選ぶ。開発中のもの（別の場所のプログラム）は選ばない
- Windows のインストーラー（NSIS）も、入れ先の実行ファイルを使っているプロセスを終了させる。全ユーザー向けの Kakiume は、他の利用者の分も終了させる
- ウィンドウの無かったアプリは、ウィンドウなしで再起動する（仕組みの無い版の Linux は、ウィンドウを出す）。開く作業フォルダはホーム。開けなかった場合は失敗として表示する
- Pinohub は最後に更新する。Windows は保存してからインストーラー（`/R`）を動かし、インストーラーが失敗したら Pinohub を起動し直す（次の画面は失敗を表示する）。Linux は保存して再起動する
- Linux で pkexec の後に始まった作業（Pinohub 自身の作業と、他のアプリの通話・送信・転送）は、何も聞かず、終わってから Pinohub が自分で再起動する。保存に失敗した場合は、後でもう一度試す。待っている間、Pinohub の行は「待機中」、設定の画面は「インストール中」
- Linux で画面が再起動を頼まない場合（更新の途中でウィンドウを閉じた、パッケージを手で入れた）は、プラグインが Pinohub を再起動する。この再起動も、他のアプリの通話・送信・転送と、アプリのインストールの間は止めておく（`watch_own_restart`）
- 設定の画面からの Pinohub の更新は、アプリのインストールが終わるまで待つ。その `dpkg` とインストーラーの間は、「アプリ」のインストールと更新を押せない
- Pinohub が終了の前にすること: 保存中のクリップのファイルを消し、拡張画面を終わらせ、tailnet のコアを止める。再起動の後は、表示していた画面を戻す
- 画面に返せなかった結果（Pinohub の再起動、ウィンドウを閉じた場合）は、状態ファイル（`app/local/state.json` の `installResults`）に残し、次の画面が 1 回だけ行とトーストに表示する（`take_install_results`）

## 並行更新と一括更新

- ダウンロードと検証はアプリごとに並行する。インストール直前にファイルを再検証する。各行の状態は `install_status` で取得する。
- 作業の確認は、始める前にまとめて 1 回。
- 入ったアプリの行は、一覧の読み直しを待たずに、入った版にする。Android は Pinohub 自身の更新で画面が終わるので、読み直しまで待てない。PC の `install_apps` は最後にまとめて結果を返すので、先に終わったアプリは `install_status` の `done` で反映する。
- 「すべて更新」は更新可能なアプリのうち、インストール中のものを除く。Android では Pinohub 以外を並行で準備し、`pm install` は直列化する。Pinohub の更新は他がすべて成功した後に行い、それまで Pinohub の行は「待機中」になる。Linux の PC は、`dpkg` で入らなかったアプリがあっても Pinohub を再起動し、再起動後に失敗を表示する。
- PC の一括更新は `install_apps` が処理する。Linux の `.deb` は `pkexec dpkg -i` 1 回でまとめて処理し、Windows の全ユーザー向けインストーラーでは個別に UAC の承認が必要になる。
- 対応アプリは [Pinohub に自分の更新を依頼](link.md#更新を頼むandroid)できる。アプリ自身が Shizuku の許可を持つ必要はない。
