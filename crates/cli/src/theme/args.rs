use clap::{Args, Subcommand};

use crate::args::{non_empty, DevApp};

#[derive(Debug, Args)]
pub struct ThemeArgs {
    #[command(subcommand)]
    pub action: Action,
}

#[derive(Debug, Subcommand)]
pub enum Action {
    /// Print how to make a theme, with the variables it can set (for AI agents too).
    Guide,
    /// Show the themes and which apps use them.
    List,
    /// Turn a theme on, for all apps or for one.
    On(Choice),
    /// Turn a theme off, for all apps or for one.
    Off(Choice),
    /// Let an app which has themes of its own follow the ones for all apps again.
    Follow {
        #[arg(value_enum)]
        app: DevApp,
    },
    /// Find unknown variables and broken values, with the CSS engine of a running app.
    Check {
        /// The theme: its file name without .css.
        #[arg(value_parser = non_empty)]
        name: String,

        /// A running app.
        #[arg(value_enum)]
        app: DevApp,
    },
}

#[derive(Debug, Args)]
pub struct Choice {
    /// The theme: its file name without .css.
    #[arg(value_parser = non_empty)]
    pub name: String,

    /// For this app only. Without it, for the apps which have no themes of their own.
    #[arg(long, value_enum)]
    pub app: Option<DevApp>,
}
