# 開発の手引き

Pinohub の開発・リリースの手順です。利用の説明は [README.md](README.md)、tailnet とプロキシの仕組みは [development/tunnel.md](development/tunnel.md) にあります。

## 構成

- `app`: Tauri + Svelte の画面。見た目は [@3pino/design-system](https://github.com/3pino/design-system)・[ui-kit-web](https://github.com/3pino/ui-kit-web)・[app-kit-web](https://github.com/3pino/app-kit-web)（Disnans・Offsave と同じ）。色相は 170（`app/src/app.css`）。アイコンはリポジトリ直下の `icon.svg`（ui-kit-web の `pinohub-logo` と同じ線画）から `npm run icons`。
- `app/src-tauri/plugins/hub`: Android の常駐サービス（Kotlin）。`tunnel`（tailnet とプロキシ。neptuel から）、`installer`（Shizuku でのインストール。[development/installer.md](development/installer.md)）、`push`（3pino Works Server からの配達とクリップ。[development/push.md](development/push.md)）、`copy`（コピー時の送信ボタン。[development/push.md](development/push.md#android-でコピーしたものcopy)）、`link`（アプリがサーバーを尋ねる口。[development/link.md](development/link.md)）。どれも同じサービスの中（フォアグラウンドサービスを 1 つにするため）。画面は別のプロセス（`:ui`）で、`core`（`CoreProvider`）を通してこれらに頼む（[development/tunnel.md](development/tunnel.md#プロセス)）。
- `development`: 開発者向けの設計の文書。[サーバー連携の分担と決めたこと](development/server-link.md)。
- `app/src-tauri/src/display`・`plugins/hub/.../display`: USB の Android デバイスを PC の拡張画面にする（PC 側は Windows。デバイス側は `DisplayActivity`）。[development/display.md](development/display.md)。
- `app/src-tauri/src/tunnel`: PC の tailnet（コアを子プロセスで動かし、ローカルのプロキシにする）。[development/tunnel.md](development/tunnel.md#pc)。
- `core`: コア（Android の `libbox.aar`・PC の `pinohub-core-*`）のビルド。[development/tunnel.md](development/tunnel.md#コアlibboxaar)。
- 戻る操作（Android の戻る・PC の Alt+←）: `ui.pushLayer` で、開いているサブ画面・ダイアログを積む（Offsave と同じ）。
- Android のアプリ更新（APK を取ってインストーラーを開く）は、共通の [3pino/tauri-kit](https://github.com/3pino/tauri-kit) の `apk-updater`。

## テスト

```sh
git config core.hooksPath .githooks                         # 一度だけ。commit の前に check-typos --staged（誤字・画面の言葉）を動かす
npx --yes -p github:3pino/works#v0.20.0 check-docs
npx --yes -p github:3pino/works#v0.20.0 check-typos         # 誤字と画面の言葉（共通の語と scripts/typos.tsv）
cd app && npm install && npm run check && npm test          # 画面の型検査・試験
cd app/src-tauri/gen/android && ./gradlew :tauri-plugin-hub:testDebugUnitTest :tauri-plugin-apk-updater:testDebugUnitTest
```

## ビルド

Android（実機の arm64。コアを先に取る）:

```sh
scripts/fetch-core.sh                                        # core/core.release のリリースから libbox.aar を取る（gh が要る）
cd app
export ANDROID_HOME=$HOME/Android/Sdk NDK_HOME=$ANDROID_HOME/ndk/<版> JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64
npx tauri android build --debug --target aarch64 --apk
```

コアだけを作り直すとき（Go が要る。Android は JDK 17・NDK も。ふだんは CI の `core.yml` に任せる）: `core/build.sh android`（`libbox.aar`）・`core/build.sh desktop`（PC の `pinohub-core-*`）。

デスクトップ（tailnet のコアを先に取る。ビルドにも `cargo test` にも要る）:

```sh
scripts/fetch-core.sh --desktop                              # core/core.release のリリースから pinohub-core-* を取る（gh が要る）
cd app && npx tauri build --no-bundle
```

## 更新の仕組み

- **Android**: 「設定」の「バージョン」が、GitHub の最新リリースを見て、APK を取ってインストーラーを開く。APK はリリースの鍵で署名してあり、Android のインストーラーが「入っているアプリと同じ鍵」でないと入れない。
- **Windows / Linux**: Tauri のアップデーター。`latest.json` を見て、署名（minisign）を確かめてから入れる。

## リリースの作り方

```sh
npx --yes -p github:3pino/works#v0.20.0 release-version bump 0.2.0   # 版をそろえる（scripts/version-files.txt の全ファイルと Cargo.lock）
git commit -am "v0.2.0" && git push
git tag -a v0.2.0 -m "..." && git push origin v0.2.0   # Actions がビルドし、署名して、Release を公開する
```

署名の鍵（手元の `~/.config/pinohub-keys/`、GitHub の Secrets にも同じもの）:

| 鍵 | 用途 | Secrets | 失うと |
|---|---|---|---|
| `android.jks`（`android.password`、別名 `pinohub`） | APK の署名 | `ANDROID_KEYSTORE_BASE64`・`ANDROID_KEYSTORE_PASSWORD` | 既存のアプリを更新できない（入れ直し） |
| `updater.key`（`updater.password`） | デスクトップの自動更新の署名 | `TAURI_SIGNING_PRIVATE_KEY`・`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | 既存のデスクトップ版が自動更新できない（入れ直し） |

**鍵は必ずバックアップすること**（リポジトリには入れない）。手元でビルドするときも、同じ鍵を `~/.config/pinohub-keys/` から読む（デバッグ版もリリースと同じ鍵で署名するので、入れ替えてもアンインストールは要らない）。

## ライセンス

GPL-3.0（中核の `libbox` が GPL-3.0 のため）。3pino の MIT のパッケージを使うのは問題ない。
