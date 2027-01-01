//! Every message of the host, of the requests to the server and of the store has a line here: a test reads their
//! sources for one which has none.

const ENGLISH: &[(&str, &str)] = &[
    // host.rs
    (
        "このフォルダは同期できません",
        "this folder cannot be synced",
    ),
    ("指定が正しくありません", "invalid exclusion"),
    ("サーバーが未対応です", "the server does not support this"),
    (
        "他のデバイスで指定が変わりました",
        "another device changed the exclusions",
    ),
    (
        "このデバイスの指定が変わりました",
        "the exclusions of this device have changed",
    ),
    (
        "サーバーに接続できないため、保存できたか確認できません",
        "cannot connect to the server, so the save cannot be confirmed",
    ),
    (
        "サーバーに接続できないため、前の保存を確認できません",
        "cannot connect to the server, so the former save cannot be confirmed",
    ),
    ("同期停止中", "sync is stopped"),
    ("同期フォルダがありません", "the sync folder is gone"),
    ("権限が必要", "permission is needed"),
    (
        "同期の設定を読み込めません",
        "cannot read the sync settings",
    ),
    (
        "アプリの設定は変更できません",
        "app-settings cannot be changed",
    ),
    (
        "内容が変わりました。もう一度確認してください",
        "the content has changed; look again",
    ),
    (
        "ファイルを読み書きできません",
        "cannot read or write the files",
    ),
    (
        "同期の状態を読み書きできません",
        "cannot read or write the sync state",
    ),
    ("指定の誤り", "invalid pattern"),
    ("フォルダが見つかりません", "folder not found"),
    ("追加済みです", "already added"),
    (
        "サーバーのフォルダを使えません",
        "the server's folder cannot be used",
    ),
    ("フォルダを作成できません", "cannot create the folder"),
    ("フォルダがありません", "no such folder"),
    (
        "ドライブ全体は同期できません",
        "a whole drive cannot be synced",
    ),
    (
        "共有のフォルダ名に使えない文字があります",
        "the folder name on the share has characters which cannot be used",
    ),
    (
        "他の同期フォルダと重なっています",
        "overlaps another sync folder",
    ),
    ("同期中のフォルダです", "the folder is already synced"),
    (
        "この競合は解決済みです",
        "this conflict is already resolved",
    ),
    // remote.rs
    ("サーバーに接続できません", "cannot connect to the server"),
    (
        "サーバーの保存先を使えません",
        "the server's storage is not available",
    ),
    (
        "サーバーの空き容量が不足しています",
        "no space left on the server",
    ),
    ("サーバーにありません", "not found on the server"),
    (
        "Pinohub かサーバーの更新が必要です",
        "update Pinohub or the server",
    ),
    (
        "大文字と小文字のみ違う名前があります",
        "a name which differs only in letter case exists",
    ),
    ("サーバーのエラー", "server error"),
    // store.rs
    ("設定を保存できません", "cannot save the settings"),
    (
        "以前の状態を削除できません",
        "cannot delete the former state",
    ),
];

/// What is not the host's is returned as it is.
pub(super) fn english(message: &str) -> String {
    ENGLISH
        .iter()
        .find(|(japanese, _)| *japanese == message)
        .map_or(message, |(_, english)| english)
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The string literals with Japanese in them, outside comments and tests; a format is not a message.
    fn literals(source: &str) -> Vec<&str> {
        source
            .lines()
            .take_while(|line| !line.starts_with("mod tests"))
            .filter(|line| !line.trim_start().starts_with("//"))
            .flat_map(|line| line.split('"').skip(1).step_by(2))
            .filter(|text| !text.contains('{'))
            .filter(|text| text.chars().any(|c| matches!(c, '\u{3040}'..='\u{9fff}')))
            .collect()
    }

    #[test]
    fn every_message_of_the_host_has_its_english() {
        let sources = [
            include_str!("host.rs"),
            include_str!("remote.rs"),
            include_str!("store.rs"),
        ];
        let mut read = 0;
        for message in sources.iter().flat_map(|source| literals(source)) {
            assert!(english(message).is_ascii(), "{message}");
            read += 1;
        }
        assert!(read > 30, "{read}");
    }
}
