use super::encoder::{self, Settings};
use super::protocol::Pictures;
use super::session::{blocking, Measure, Measured, Report};
use super::{measure_run, repaint, tools, vdd, Update};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::AsyncReadExt;
use tokio::process::Command;

pub(super) use super::inject::Input;

pub(super) type Closer = Box<dyn FnOnce() + Send>;

const FIRST_PICTURE: Duration = Duration::from_secs(15);

const CAPTURE_TRIES: u32 = 8;

/// How many of them take the capture inside the graph (`QsvGpu`) before the capture as ffmpeg's input is taken.
const GRAPH_TRIES: u32 = 4;

/// The check of the encoder does not end when the graphics driver does not answer.
const GRAPHICS_NOT_ANSWERING: &str = "グラフィックスが応答しません";

pub(super) struct Host {
    ffmpeg: PathBuf,
    encoder: encoder::Encoder,
    monitor: Option<vdd::Monitor>,
    input: Option<Arc<Input>>,
}

impl Host {
    pub(super) async fn prepare(report: &Report) -> Result<Self, String> {
        let step = |text: &str| report(Update::Step(text.to_string()));
        let progress = |percent: u8| report(Update::Progress(percent));
        step("ffmpeg を準備中");
        progress(26);
        let ffmpeg: PathBuf = tools::ensure_ffmpeg({
            let report = report.clone();
            move |percent: u8| {
                report(Update::Step(format!("ffmpeg をダウンロード中 {percent}%")));
                report(Update::Progress(
                    26 + (34 * u32::from(percent.min(100)) / 100) as u8,
                ));
            }
        })
        .await?;
        progress(60);
        let encoder = {
            let ffmpeg = ffmpeg.clone();
            blocking(move || encoder::pick(&ffmpeg))
                .await?
                .map_err(|_| {
                    super::log::line(
                        "the check of the encoder did not end: the graphics do not answer",
                    );
                    GRAPHICS_NOT_ANSWERING.to_string()
                })?
        };
        super::log::line(&format!("the encoder is {encoder:?}"));
        progress(64);

        if !blocking(vdd::installed).await? {
            step("ドライバーをインストール中");
            blocking(vdd::install).await??;
        }
        progress(72);
        Ok(Self {
            ffmpeg,
            encoder,
            monitor: None,
            input: None,
        })
    }

    pub(super) fn closer(&self) -> Closer {
        Box::new(vdd::close)
    }

    /// Returns the mode the monitor has: 60 Hz when the driver does not take the one of `base`.
    pub(super) async fn open(
        &mut self,
        base: vdd::Mode,
        _device: &super::adb::Device,
    ) -> Result<vdd::Mode, String> {
        // The modes of 60 Hz are in the driver's settings too, for when a faster one is not taken
        let plain = vdd::Mode {
            hz: super::options::PLAIN,
            ..base
        };
        let opened =
            blocking(move || vdd::open_with(base, &[plain, plain.turned()]).map(|m| (base, m)))
                .await?;
        let (base, monitor) = match opened {
            Ok(opened) => opened,
            Err(why) if base != plain => {
                super::log::line(&format!("the monitor does not take {} Hz: {why}", base.hz));
                (plain, blocking(move || vdd::open(plain)).await??)
            }
            Err(why) => return Err(why),
        };
        self.monitor = Some(monitor);
        Ok(base)
    }

    pub(super) async fn turn(&mut self, mode: vdd::Mode) -> Result<(), String> {
        self.monitor = Some(blocking(move || vdd::turn(mode)).await??);
        Ok(())
    }

    pub(super) async fn input(&mut self) -> Result<Arc<Input>, String> {
        let monitor = self.monitor()?.clone();
        let input = Arc::new(blocking(move || Input::new(&monitor)).await?);
        self.input = Some(input.clone());
        Ok(input)
    }

    pub(super) fn follow(&self) {
        if let (Some(input), Some(monitor)) = (&self.input, &self.monitor) {
            input.follow(monitor);
        }
    }

    pub(super) async fn capture(&mut self, mode: vdd::Mode, fps: u32) -> Result<Capture, String> {
        let index = self.monitor()?.output_index;
        let mut capture = start_capture(&self.ffmpeg, self.encoder, mode, fps, fps, index).await?;
        capture.corner = corner_of(self.monitor()?);
        Ok(capture)
    }

    /// The monitor is there already when only the desktop was taken away.
    pub(super) async fn capture_again(
        &mut self,
        mode: vdd::Mode,
        fps: u32,
    ) -> Result<Capture, String> {
        self.monitor = Some(blocking(move || vdd::open(mode)).await??);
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

    pub(super) async fn measure(&mut self, cx: Measure<'_>) -> Measured {
        let Some(input) = self.input.clone() else {
            return Measured {
                outcome: super::Diagnosed::Failed("拡張画面の準備ができていません"),
                saying: None,
            };
        };
        let taken = measure_run::run(measure_run::Context {
            ffmpeg: &self.ffmpeg,
            encoder: self.encoder,
            fps: cx.fps,
            mode: cx.mode,
            writer: cx.writer,
            input: &input,
            sayings: cx.sayings,
            open: cx.open,
            epoch: cx.epoch,
            heard: cx.heard,
            reading: cx.reading,
            cancel: cx.cancel,
        })
        .await;
        Measured {
            outcome: taken.outcome,
            saying: taken.saying,
        }
    }

    fn monitor(&self) -> Result<&vdd::Monitor, String> {
        self.monitor
            .as_ref()
            .ok_or_else(|| "仮想モニターがありません".to_string())
    }
}

/// Where the screen is painted again.
fn corner_of(monitor: &vdd::Monitor) -> (i32, i32) {
    (
        monitor.left + monitor.width - 2,
        monitor.top + monitor.height - 2,
    )
}

pub(super) struct Capture {
    pub(super) child: tokio::process::Child,
    pub(super) picture: tokio::process::ChildStdout,
    said: tokio::task::JoinHandle<String>,
    pub(super) first: Vec<u8>,
    cutter: Pictures,
    chunk: Vec<u8>,
    corner: (i32, i32),
}

impl Capture {
    pub(super) fn first(&mut self) -> Vec<Vec<u8>> {
        let first = std::mem::take(&mut self.first);
        self.cutter.push(&first)
    }

    /// An error: ffmpeg ended. Cancel safe.
    pub(super) async fn next(&mut self) -> Result<Vec<Vec<u8>>, ()> {
        match self.picture.read(&mut self.chunk).await {
            Ok(n) if n > 0 => Ok(self.cutter.push(&self.chunk[..n])),
            _ => Err(()),
        }
    }

    /// When ffmpeg took each picture that the last [Capture::first] or [Capture::next] gave (`protocol::Pictures`).
    pub(super) fn stamps(&self) -> &[u32] {
        &self.cutter.stamps
    }

    /// The screen is painted again, for the capture to give the last picture once more.
    pub(super) fn sharpen(&self) {
        repaint::burst(self.corner.0, self.corner.1);
    }

    /// The screen is painted once, for the capture to take what is there now (`settle::Flush`).
    pub(super) fn flush(&self) {
        repaint::once(self.corner.0, self.corner.1);
    }

    pub(super) async fn stop(mut self) {
        let _ = self.child.kill().await;
    }

    pub(super) async fn ended(self) -> Ended {
        let text = tokio::time::timeout(Duration::from_secs(1), self.said)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        Ended {
            lost: capture_lost(&text),
            text,
        }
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
        last_line(&self.text)
    }

    /// The whole of what ffmpeg said is kept in a file.
    pub(super) fn into_error(self) -> String {
        capture_error(&self.text)
    }
}

/// The last line of what ffmpeg said, without its `[in#0 @ 000001]` prefix.
fn last_line(text: &str) -> String {
    let line = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    match (line.starts_with('['), line.find("] ")) {
        (true, Some(end)) => line[end + 2..].to_string(),
        _ => line.to_string(),
    }
}

fn capture_error(text: &str) -> String {
    if let Some(layout) = crate::data::layout() {
        let path = layout.display_last_error();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(path, text);
    }
    let last = last_line(text);
    if last.is_empty() {
        "画面の取り込みが終了しました".to_string()
    } else {
        format!("画面を取り込めません（{last}）")
    }
}

/// Whether ffmpeg ended because Windows took the picture of the desktop away (`DXGI_ERROR_ACCESS_LOST`). It does
/// when the driver of the monitor starts again, and Microsoft documents it for the secure desktop too (a prompt for
/// the administrator's approval, the lock screen). A new capture gets the picture back.
fn capture_lost(text: &str) -> bool {
    text.contains("AcquireNextFrame failed")
}

/// Starts ffmpeg and waits for its first picture. The capture fails when it starts while Windows makes the monitor
/// again (it does after the mode changed, and the monitor's name changes with it): it is started again, with the
/// monitor looked up again, a few times.
pub(super) async fn start_capture(
    ffmpeg: &Path,
    encoder: encoder::Encoder,
    mode: vdd::Mode,
    fps: u32,
    capture_fps: u32,
    first_index: usize,
) -> Result<Capture, String> {
    let mut output_index = first_index;
    let mut used = encoder;
    for attempt in 1..=CAPTURE_TRIES {
        if attempt > 1 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if let Some(monitor) = blocking(vdd::find_monitor).await? {
                output_index = monitor.output_index;
            }
        }
        if attempt > GRAPH_TRIES && used == encoder::Encoder::QsvGpu {
            super::log::line("no picture from the capture inside the graph: the capture as the input");
            used = encoder::Encoder::QsvInput;
        }
        let args = encoder::capture_args(
            used,
            &Settings {
                output_index,
                width: mode.width,
                height: mode.height,
                fps,
                capture_fps,
                monitor_hz: mode.hz,
            },
        );
        let mut command = Command::new(ffmpeg);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .creation_flags(super::CREATE_NO_WINDOW);
        // A capture that the sign-out ended starts again when the sign-out is cancelled
        crate::session_goes_on().await;
        let mut child = command
            .spawn()
            .map_err(|e| format!("ffmpeg を起動できません（{e}）"))?;
        let mut picture = child.stdout.take().ok_or("ffmpeg の出力を取得できません")?;
        let mut stderr = child.stderr.take().ok_or("ffmpeg の出力を取得できません")?;
        let said = tokio::spawn(async move {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes).await;
            String::from_utf8_lossy(&bytes).into_owned()
        });
        let mut first = vec![0u8; 1 << 16];
        // The first picture comes within seconds, or the capture is stuck (a graphics driver can hang there)
        match tokio::time::timeout(FIRST_PICTURE, picture.read(&mut first)).await {
            Ok(Ok(n)) if n > 0 => {
                first.truncate(n);
                return Ok(Capture {
                    child,
                    picture,
                    said,
                    first,
                    cutter: Pictures::new(),
                    chunk: vec![0u8; 1 << 16],
                    corner: (0, 0),
                });
            }
            Ok(_) => {
                // It ended without a picture
                let _ = child.kill().await;
                let text = tokio::time::timeout(Duration::from_secs(1), said)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or_default();
                if attempt == CAPTURE_TRIES {
                    return Err(capture_error(&text));
                }
                super::log::line(&format!("ffmpeg ended at once (try {attempt}): {text}"));
            }
            Err(_) => {
                let _ = child.kill().await;
                if used == encoder::Encoder::QsvGpu {
                    super::log::line(
                        "the capture inside the graph does not answer: the capture as the input",
                    );
                    used = encoder::Encoder::QsvInput;
                    continue;
                }
                return Err("画面を取り込めません（応答がありません）".to_string());
            }
        }
    }
    Err("画面の取り込みが終了しました".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lost_desktop_is_told_from_the_other_ends_of_ffmpeg() {
        let lost = "[Parsed_ddagrab_0 @ 0000021fb0bbc740] AcquireNextFrame failed: 887a0026\n[Parsed_ddagrab_0 @ 0000021fb0bbc740] EOF timestamp not reliable\n[in#0/lavfi @ 0000021fbade6c80] Error during demuxing: Generic error in an external library\n";
        assert!(capture_lost(lost));
        assert!(!capture_lost(
            "[Parsed_ddagrab_0 @ 0] Failed duplicating output\nError opening input file"
        ));
        assert!(!capture_lost(""));
    }

    #[test]
    fn the_last_line_has_no_prefix() {
        let said = "[a @ 0000] first\n[in#0/lavfi @ 000002258897fcc0] Error during demuxing: Function not implemented\n\n";
        assert_eq!(
            last_line(said),
            "Error during demuxing: Function not implemented"
        );
        assert_eq!(last_line("plain\n"), "plain");
        assert_eq!(last_line(""), "");
    }
}
