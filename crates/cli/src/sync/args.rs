//! `3pino-works sync …`. A folder is named as in the list, or by its path of the share; 「アプリの設定」 is
//! `app-settings`.

use std::path::PathBuf;

use clap::{Args, Subcommand, ValueEnum};

use crate::args::{non_empty, non_empty_path};

#[derive(Debug, Args)]
pub struct SyncArgs {
    /// JSON で出力する。
    #[arg(long, global = true)]
    pub json: bool,

    #[command(subcommand)]
    pub action: Option<Action>,
}

#[derive(Debug, Subcommand)]
pub enum Action {
    /// フォルダの状態、設定、デバイスを表示する。
    Show(Folder),
    /// このデバイスのフォルダの同期を始める。
    Add(AddArgs),
    /// 他のデバイスの同期フォルダをダウンロードする。
    Download(DownloadArgs),
    /// アプリの設定の同期を始める。
    AppSettings(AppSettingsArgs),
    /// 今すぐ同期して、終わるまで待つ。省略時はすべてのフォルダ。
    Now {
        #[arg(value_name = "フォルダ", value_parser = non_empty)]
        folder: Option<String>,
    },
    /// このデバイスの同期を一時停止する。
    Pause(Folder),
    /// このデバイスの同期を再開する。
    Resume(Folder),
    /// 同期を解除する。ファイルは残る。
    Remove {
        #[command(flatten)]
        folder: Folder,
        /// 全デバイスで解除する。
        #[arg(long)]
        all: bool,
        #[command(flatten)]
        confirm: Yes,
    },
    /// 競合したときの扱い（全デバイス共通）を表示・変更する。
    Policy {
        #[command(flatten)]
        folder: Folder,
        /// manual は手動で選択、latest は最新を採用。省略時は表示。
        policy: Option<Policy>,
    },
    /// 確認が必要な変更を表示し、反映するか元に戻す。
    Confirm {
        #[command(flatten)]
        folder: Folder,
        /// 省略時は表示。
        action: Option<ConfirmAction>,
        #[command(flatten)]
        confirm: Yes,
    },
    /// 競合の一覧と内容を表示する。
    Conflicts {
        #[command(flatten)]
        folder: Folder,
        /// ファイルか競合 ID。指定すると内容を表示。
        #[arg(value_name = "ファイル", value_parser = non_empty)]
        file: Option<String>,
    },
    /// 競合で残す内容を選ぶ。
    Resolve {
        #[command(flatten)]
        folder: Folder,
        /// ファイルか競合 ID。
        #[arg(value_name = "ファイル", value_parser = non_empty)]
        file: String,
        /// current は現在の版、other はもう一方の版、both は両方を残す。
        choice: Keep,
    },
    /// 同期できないファイルを表示する。
    Problems(Folder),
    /// 履歴、変更のファイル、ファイルの差分を表示する。
    History {
        #[command(flatten)]
        folder: Folder,
        #[arg(value_name = "履歴ID", value_parser = non_empty)]
        entry: Option<String>,
        #[arg(value_name = "ファイル", value_parser = non_empty)]
        file: Option<String>,
        /// これより前の履歴を表示する。
        #[arg(long, value_name = "ID", value_parser = non_empty, conflicts_with = "entry")]
        before: Option<String>,
    },
    /// 変更を取り消す。ファイルを指定すると、そのファイルだけを変更の前に戻す。
    Undo {
        #[command(flatten)]
        folder: Folder,
        #[arg(value_name = "履歴ID", value_parser = non_empty)]
        entry: String,
        #[arg(value_name = "ファイル", value_parser = non_empty)]
        file: Option<String>,
        #[command(flatten)]
        confirm: Yes,
    },
    /// フォルダを、変更の直後の状態に戻す。
    Rollback {
        #[command(flatten)]
        folder: Folder,
        #[arg(value_name = "履歴ID", value_parser = non_empty)]
        entry: String,
        #[command(flatten)]
        confirm: Yes,
    },
    /// ファイルの一覧と、ファイルの版を表示する。
    Versions {
        #[command(flatten)]
        folder: Folder,
        #[arg(value_name = "ファイル", value_parser = non_empty)]
        file: Option<String>,
        /// これより前の版を表示する。
        #[arg(long, value_name = "ID", value_parser = non_empty, requires = "file")]
        before: Option<String>,
    },
    /// ファイルを以前の版に戻す。
    Restore {
        #[command(flatten)]
        folder: Folder,
        #[arg(value_name = "ファイル", value_parser = non_empty)]
        file: String,
        #[arg(value_name = "版ID", value_parser = non_empty)]
        version: String,
    },
    /// 対象外の指定を表示・変更する。
    Exclude {
        #[command(flatten)]
        folder: Folder,
        #[command(subcommand)]
        action: Option<ExcludeAction>,
    },
}

#[derive(Debug, Args)]
pub struct Folder {
    /// 一覧の名前か、共有の場所。アプリの設定は app-settings。
    #[arg(value_name = "フォルダ", value_parser = non_empty)]
    pub folder: String,
}

#[derive(Debug, Args)]
pub struct Yes {
    /// 確認せずに実行する。
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct Start {
    /// 対象外に足す指定。
    #[arg(long, value_name = "指定", value_parser = non_empty, allow_hyphen_values = true)]
    pub exclude: Vec<String>,

    /// 内容が違うファイルは、download は共有、upload はこのデバイスの内容にする。
    #[arg(long)]
    pub differ: Option<Side>,

    #[command(flatten)]
    pub confirm: Yes,
}

#[derive(Debug, Args)]
pub struct AddArgs {
    /// このデバイスのフォルダ。
    #[arg(value_name = "パス", value_parser = non_empty_path)]
    pub path: PathBuf,

    /// 共有の場所。省略時はフォルダの名前。
    #[arg(long, value_name = "場所", value_parser = non_empty)]
    pub share: Option<String>,

    #[command(flatten)]
    pub start: Start,
}

#[derive(Debug, Args)]
pub struct DownloadArgs {
    #[command(flatten)]
    pub folder: Folder,

    /// 保存先。省略時はドキュメント内。
    #[arg(value_name = "パス", value_parser = non_empty_path)]
    pub path: Option<PathBuf>,

    #[command(flatten)]
    pub start: Start,
}

#[derive(Debug, Args)]
pub struct AppSettingsArgs {
    /// 内容が違うファイルは、download は他のデバイス、upload はこのデバイスの設定にする。
    #[arg(long)]
    pub differ: Option<Side>,

    #[command(flatten)]
    pub confirm: Yes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Side {
    Download,
    Upload,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Policy {
    Manual,
    Latest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ConfirmAction {
    /// 反映する。
    Apply,
    /// 元に戻す。
    Undo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Keep {
    Current,
    Other,
    Both,
}

#[derive(Debug, Subcommand)]
pub enum ExcludeAction {
    /// 指定を足す。
    Add {
        #[arg(value_name = "指定", required = true, value_parser = non_empty)]
        lines: Vec<String>,
    },
    /// 指定を消す。
    Remove {
        #[arg(value_name = "指定", required = true, value_parser = non_empty)]
        lines: Vec<String>,
    },
    /// 全体を、ファイルの内容にする。- は標準入力。
    Set {
        #[arg(value_name = "ファイル", value_parser = non_empty)]
        file: String,
    },
    /// 初期値に戻す。
    Reset,
}
