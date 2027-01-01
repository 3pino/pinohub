//! KDE Plasma 6 on Wayland is the only desktop the extra screen works with on Linux.

mod input;
mod kwin;
mod monitor;
pub(super) mod notify;
mod rate;
mod report;
mod setup;
mod tablet;
mod video;

use super::adb::Device;
use super::session::{blocking, Measure, Measured, Report};
use super::{vdd, Diagnosed, Update};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

pub(super) use input::Input;
pub(crate) use monitor::process as monitor_process;
pub(super) use report::report;
use setup::elevated;
pub(super) use tablet::{allowed as pen_allowed, permit as permit_pen};

pub(super) fn supported() -> bool {
    // It does not become unsupported while it runs; a KDE that did not give it may give it a moment after an install
    static SUPPORTED: AtomicBool = AtomicBool::new(false);
    if SUPPORTED.load(Ordering::Relaxed) {
        return true;
    }
    let kde = std::env::var("XDG_CURRENT_DESKTOP")
        .is_ok_and(|v| v.split(':').any(|d| d.eq_ignore_ascii_case("KDE")));
    let supported = kde && std::env::var_os("WAYLAND_DISPLAY").is_some() && kwin::available();
    SUPPORTED.store(supported, Ordering::Relaxed);
    supported
}

pub(super) type Closer = Box<dyn FnOnce() + Send>;

pub(super) struct Host {
    kwin: Arc<kwin::Kwin>,
    encoder: video::Encoder,
    /// The name the monitor is made with: KDE remembers its place and scale by it.
    name: String,
    description: String,
    input: Option<Arc<Input>>,
}

impl Host {
    pub(super) async fn prepare(report: &Report) -> Result<Self, String> {
        report(Update::Step("映像の準備中".to_string()));
        report(Update::Progress(30));
        let encoder = {
            let report = report.clone();
            blocking(move || {
                setup::prepare(move || {
                    report(Update::Step("必要なソフトをインストール中".to_string()));
                })
            })
            .await??
        };
        super::log::line(&format!("the encoder is {}", encoder.element()));
        report(Update::Progress(64));
        let kwin = blocking(kwin::Kwin::connect).await??;
        report(Update::Progress(72));
        Ok(Self {
            kwin,
            encoder,
            name: String::new(),
            description: String::new(),
            input: None,
        })
    }

    pub(super) fn closer(&self) -> Closer {
        let kwin = self.kwin.clone();
        Box::new(move || kwin.close())
    }

    /// Returns the mode the monitor has.
    pub(super) async fn open(
        &mut self,
        base: vdd::Mode,
        device: &Device,
    ) -> Result<vdd::Mode, String> {
        self.name = monitor_name(&device.serial);
        self.description = device.name();
        let hz = self.make(base).await?;
        Ok(vdd::Mode { hz, ..base })
    }

    /// The monitor is made again; the one of before goes.
    pub(super) async fn turn(&mut self, mode: vdd::Mode) -> Result<(), String> {
        self.make(mode).await.map(|_| ())
    }

    /// Returns the Hz the monitor took.
    async fn make(&mut self, mode: vdd::Mode) -> Result<u32, String> {
        let (kwin, name, description) = (
            self.kwin.clone(),
            self.name.clone(),
            self.description.clone(),
        );
        blocking(move || -> Result<u32, String> {
            kwin.make(&name, &description, mode.width, mode.height)?;
            let output = kwin.output().ok_or("仮想モニターがありません")?;
            Ok(rate::set(&output, mode.width, mode.height, mode.hz))
        })
        .await?
    }

    pub(super) async fn input(&mut self) -> Result<Arc<Input>, String> {
        let kwin = self.kwin.clone();
        let input = blocking(move || Input::new(kwin)).await?;
        self.input = Some(input.clone());
        Ok(input)
    }

    pub(super) fn follow(&self) {
        if let Some(input) = &self.input {
            input.follow();
        }
    }

    pub(super) async fn capture(&mut self, mode: vdd::Mode, fps: u32) -> Result<Capture, String> {
        let node = self.kwin.node().ok_or("仮想モニターがありません")?;
        let picture =
            video::Capture::start(self.encoder, node, mode.width, mode.height, fps).await?;
        Ok(Capture(picture))
    }

    /// The monitor is made again when KWin closed it.
    pub(super) async fn capture_again(
        &mut self,
        mode: vdd::Mode,
        fps: u32,
    ) -> Result<Capture, String> {
        if self.kwin.node().is_none() {
            self.turn(mode).await?;
            self.follow();
        }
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

    /// The delay is measured on Windows only; the screen is not asked for it here (`Status::diagnosable`).
    pub(super) async fn measure(&mut self, _cx: Measure<'_>) -> Measured {
        Measured {
            outcome: Diagnosed::Failed("未対応"),
            saying: None,
        }
    }
}

/// The same for the same device each time (`Host::name`).
fn monitor_name(serial: &str) -> String {
    let kept: String = serial
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .take(32)
        .collect();
    format!("Pinohub-{kept}")
}

pub(super) struct Capture(video::Capture);

impl Capture {
    pub(super) fn first(&mut self) -> Vec<Vec<u8>> {
        self.0.first()
    }

    /// An error: the capture ended. Cancel safe.
    pub(super) async fn next(&mut self) -> Result<Vec<Vec<u8>>, ()> {
        self.0.picture().await.map(|picture| vec![picture])
    }

    /// The last picture is encoded again, for a still screen to be sharp.
    pub(super) fn sharpen(&self) {
        self.0.sharpen();
    }

    /// Windows' capture says when it took each picture; this one does not.
    pub(super) fn stamps(&self) -> &[u32] {
        &[]
    }

    /// Nothing is left out here: PipeWire gives the last picture.
    pub(super) fn flush(&self) {}

    pub(super) async fn stop(self) {
        let _ = blocking(move || drop(self.0)).await;
    }

    pub(super) async fn ended(self) -> Ended {
        let text = self.0.error().to_string();
        self.stop().await;
        // Whatever ended it, a new capture may get the picture back
        Ended { lost: true, text }
    }
}

#[derive(Default)]
pub(super) struct Ended {
    /// It can be made again.
    pub lost: bool,
    text: String,
}

impl Ended {
    pub(super) fn last_line(&self) -> String {
        self.text
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_string()
    }

    /// The whole of what GStreamer said is kept in a file.
    pub(super) fn into_error(self) -> String {
        if let Some(layout) = crate::data::layout() {
            let path = layout.display_last_error();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(path, &self.text);
        }
        let last = self.last_line();
        if last.is_empty() {
            "画面の取り込みが終了しました".to_string()
        } else {
            format!("画面を取り込めません（{last}）")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_device_has_the_same_monitor() {
        assert_eq!(monitor_name("HA2PPYVH"), "Pinohub-HA2PPYVH");
        assert_eq!(monitor_name("192.168.0.2:5555"), "Pinohub-192168025555");
    }
}
