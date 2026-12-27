//! What of a use is Linux's (`session`): KDE Plasma 6 on Wayland.

use super::protocol::{Pen, Touch};
use super::session::{Measure, Measured, Report};
use super::{vdd, Diagnosed};
use std::sync::Arc;

/// What is said on a desktop that the screen does not work with.
const UNSUPPORTED: &str = "未対応";

/// Whether this desktop gives the app what the screen needs.
pub(super) fn supported() -> bool {
    false
}

/// Whether the user let the app make input devices (the pen).
pub(super) fn pen_allowed() -> bool {
    false
}

pub(super) fn permit_pen() -> Result<(), String> {
    Err(UNSUPPORTED.to_string())
}

/// What takes the monitor away at the end of the use.
pub(super) type Closer = Box<dyn FnOnce() + Send>;

pub(super) struct Host;

impl Host {
    pub(super) async fn prepare(_report: &Report) -> Result<Self, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub(super) fn closer(&self) -> Closer {
        Box::new(|| {})
    }

    pub(super) async fn open(
        &mut self,
        _base: vdd::Mode,
        _device: &super::adb::Device,
    ) -> Result<vdd::Mode, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub(super) async fn turn(&mut self, _mode: vdd::Mode) -> Result<(), String> {
        Err(UNSUPPORTED.to_string())
    }

    pub(super) async fn input(&mut self) -> Result<Arc<Input>, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub(super) fn follow(&self) {}

    pub(super) async fn capture(&mut self, _mode: vdd::Mode, _fps: u32) -> Result<Capture, String> {
        Err(UNSUPPORTED.to_string())
    }

    pub(super) async fn capture_again(
        &mut self,
        mode: vdd::Mode,
        fps: u32,
    ) -> Result<Capture, String> {
        self.capture(mode, fps).await
    }

    pub(super) async fn turned_capture(
        &mut self,
        mode: vdd::Mode,
        fps: u32,
    ) -> Result<Capture, String> {
        self.turn(mode).await?;
        self.capture(mode, fps).await
    }

    pub(super) async fn measure(&mut self, _cx: Measure<'_>) -> Measured {
        Measured {
            outcome: Diagnosed::Failed(UNSUPPORTED),
            saying: None,
        }
    }
}

pub(super) struct Input;

impl Input {
    pub fn touch(&self, _touch: Touch) {}

    pub fn takes_pen(&self) -> bool {
        false
    }

    pub fn pen(&self, _pen: Pen) {}

    pub fn release(&self) {}
}

pub(super) struct Capture;

impl Capture {
    pub(super) fn first(&mut self) -> Vec<Vec<u8>> {
        Vec::new()
    }

    pub(super) async fn next(&mut self) -> Result<Vec<Vec<u8>>, ()> {
        Err(())
    }

    pub(super) fn sharpen(&self) {}

    pub(super) async fn stop(self) {}

    pub(super) async fn ended(self) -> Ended {
        Ended::default()
    }
}

/// Why a capture ended.
#[derive(Default)]
pub(super) struct Ended {
    /// It can be made again.
    pub lost: bool,
    text: String,
}

impl Ended {
    pub(super) fn last_line(&self) -> String {
        self.text.lines().last().unwrap_or("").to_string()
    }

    pub(super) fn into_error(self) -> String {
        "画面の取り込みが終了しました".to_string()
    }
}
