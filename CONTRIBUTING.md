# 開発の手引き

最終更新: v0.3.21

Pinohub の開発・リリースの手順です。利用の説明は [README.md](README.md)、tailnet とプロキシの仕組みは [development/tunnel.md](development/tunnel.md) にあります。

## 構成

- `app`: Tauri + Svelte の画面。見た目は [@3pino/design-system](https://github.com/3pino/design-system)・[ui-kit-web](https://github.com/3pino/ui-kit-web)・[app-kit-web](https://github.com/3pino/app-kit-web)（Disnans・Offsave と同じ）。色相は 170（`app/src/app.css`）。アイコンはリポジトリ直下の `icon.svg`（ui-kit-web の `pinohub-logo` と同じ線画）から `npm run icons`。
- `app/src-tauri/plugins/hub`: Android の常駐サービス（Kotlin）。`tunnel`（tailnet とプロキシ。neptuel から）、`installer`（Shizuku でのインストール。[development/installer.md](development/installer.md)）、`push`（3pino Works Server からの配達とクリップ。[development/push.md](development/push.md)）、`copy`（コピーの自動送信。[development/push.md](development/push.md#android-でコピーしたものcopy)）、`link`（アプリがサーバーを尋ねるインターフェース。[development/link.md](development/link.md)）、`permissions`（権限の不足の通知。[development/permissions.md](development/permissions.md)）。どれも同じサービスの中（フォアグラウンドサービスを 1 つにするため）。`sync`（フォルダの同期。[development/sync.md](development/sync.md#android-の-pinohub)）は別のプロセス（`:sync`）。画面は別のプロセス（`:ui`）で、`core`（`CoreProvider`）を通してこれらに頼む（[development/tunnel.md](development/tunnel.md#プロセス)）。
- `crates/cli`: PC の `3pino-works` コマンド（[docs/dev-cli.md](docs/dev-cli.md)）。`scripts/prepare-cli.mjs` がビルドして、deb・NSIS に同梱する（Tauri の `externalBin`）。
- `crates/sync-protocol`・`crates/sync-core`: Pinohub Sync（フォルダの同期）のサーバーと共通の型と、デバイスのエンジン。アプリの側は `app/src-tauri/src/sync` と `app/src/components/sync`。[development/sync.md](development/sync.md)。
- `development`: 開発者向けの設計の文書。[サーバー連携の分担と決めたこと](development/server-link.md)、[保存するファイルの置き場所と移行](development/data.md)、[診断ログ](development/diagnostics.md)（ログの書き方と秘密の扱い）。
- `app/src-tauri/src/display`・`plugins/hub/.../display`: USB の Android デバイスを PC の拡張画面にする（PC 側は Windows と Linux の KDE Plasma。デバイス側は `DisplayActivity`）。[development/display.md](development/display.md)。
- `app/src-tauri/src/tunnel`: PC の tailnet（コアを子プロセスで動かし、ローカルのプロキシにする）。[development/tunnel.md](development/tunnel.md#pc)。
- `app/src-tauri/src/share`: マウスとキーボードの共有（PC の画面の端で取り込み、他のデバイスに送る）。[development/share.md](development/share.md)。
- `core`: コア（Android の `libbox.aar`・PC の `pinohub-core-*`）のビルド。[development/tunnel.md](development/tunnel.md#コアlibboxaar)。
- 戻る操作（Android の戻る・PC の Alt+←）: `ui.pushLayer` で、開いているサブ画面・ダイアログを積む（Offsave と同じ）。
- Android のアプリ更新（APK を取ってインストーラーを開く）は、共通の [3pino/tauri-kit](https://github.com/3pino/tauri-kit) の `apk-updater`。

## 確認

```sh
git config core.hooksPath .githooks  # 初回のみ。コミット前に check-typos --staged を実行
npx --yes -p github:3pino/works#v0.29.9 check-docs
npx --yes -p github:3pino/works#v0.29.9 check-typos
```

push の前には、`.githooks/pre-push` が CI の検査のうちコンパイルの要らないものを動かします。

[CI](.github/workflows/ci.yml) は PR と `main` への push で動きます。文書・依存・版・アプリカタログを確認し、Svelte の型検査と試験、Android のデバッグビルドと Kotlin の単体試験、エミュレーターでの拡張画面のペンと指の試験、Linux・Windows のビルドと Rust の試験を行います。Clippy は Linux のみです。

## ビルド

Android（実機の arm64。コアを先に取る）:

```sh
scripts/fetch-core.sh                                        # core/core.release のリリースから libbox.aar を取る（gh が要る）
cd app
export ANDROID_HOME=$HOME/Android/Sdk NDK_HOME=$ANDROID_HOME/ndk/<版> JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64
npx tauri android build --debug --target aarch64 --apk
```

コアのビルドは [Core ワークフロー](.github/workflows/core.yml) を使います。`core/build.sh android`（`libbox.aar`）は JDK 17 と NDK が必要で、Tauri アプリ本体の JDK 21 とは異なります。PC 用は `core/build.sh desktop` です。

デスクトップ（tailnet のコアを先に取る。ビルドにも `cargo test` にも要る）:

```sh
scripts/fetch-core.sh --desktop                              # core/core.release のリリースから pinohub-core-* を取る（gh が要る）
cd app && npx tauri build --no-bundle
```

## 更新の仕組み

- **Android**: 「Apps」では Shizuku で入れます。「設定」の「バージョン」からは共通の `apk-updater` を使い、Android のインストーラーを開きます。詳しくは [インストールと更新](development/installer.md)。
- **Windows / Linux**: 「設定」の「バージョン」からは Tauri のアップデーター。`latest.json` を見て、署名（minisign）を確認してから入れる。「Apps」からの更新は [インストールと更新](development/installer.md) を参照。

## リリースの作り方

```sh
npx --yes -p github:3pino/works#v0.29.9 release-version bump 0.2.0   # 版をそろえる（scripts/version-files.txt の全ファイルと Cargo.lock）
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
