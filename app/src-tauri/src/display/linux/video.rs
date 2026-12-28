//! The picture of the virtual monitor, as H.264: GStreamer in this process takes KWin's PipeWire node and encodes
//! it on the GPU (VA-API, NVIDIA), or on the CPU where the GPU cannot.
//!
//! - The picture goes from KWin to the encoder in the GPU's memory (VA), and a picture that did not change is not
//!   given at all: a still screen costs nothing.
//! - The pipeline has no clock. With one, `pipewiresrc` holds every picture back by the time of the first one, and a
//!   pipeline that started on a still screen ran about half a second late.
//! - The encoder is fed by hand (`appsrc`): the last picture can be given to it again, which makes a still screen
//!   sharp. A picture that the encoder is too slow for is dropped before it, never after.
//! - Neither sink waits for a first picture to start (`async=false`): the second half gets its first one from the
//!   first half, which would else hold it back until both have one.

use super::super::encoder::bitrate_kbps;
use super::super::settle::{BETWEEN, REPAINTS};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app as gst_app;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

/// How long the first picture may take.
const FIRST_PICTURE: Duration = Duration::from_secs(10);
/// How long the try of an encoder may take.
const TRY: Duration = Duration::from_secs(5);

/// What the picture is converted by when a GPU's VA encoder takes it.
const VA: &str = "vapostproc ! video/x-raw(memory:VAMemory),format=NV12,colorimetry=bt709";

/// An H.264 encoder, in the order that is tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoder {
    Va,
    /// The GPU's encoder for little power, which is the only one some Intel GPUs have.
    VaLowPower,
    Nvidia,
    OpenH264,
    X264,
}

pub const ORDER: [Encoder; 5] = [
    Encoder::Va,
    Encoder::VaLowPower,
    Encoder::Nvidia,
    Encoder::OpenH264,
    Encoder::X264,
];

impl Encoder {
    pub fn element(self) -> &'static str {
        match self {
            Encoder::Va => "vah264enc",
            Encoder::VaLowPower => "vah264lpenc",
            Encoder::Nvidia => "nvh264enc",
            Encoder::OpenH264 => "openh264enc",
            Encoder::X264 => "x264enc",
        }
    }

    pub fn hardware(self) -> bool {
        matches!(self, Encoder::Va | Encoder::VaLowPower | Encoder::Nvidia)
    }

    /// The conversion of the picture to what the encoder takes.
    fn conversion(self) -> &'static str {
        match self {
            Encoder::Va | Encoder::VaLowPower => VA,
            Encoder::Nvidia => {
                "videoconvert n-threads=4 ! video/x-raw,format=NV12,colorimetry=bt709"
            }
            Encoder::OpenH264 | Encoder::X264 => {
                "videoconvert n-threads=4 ! video/x-raw,format=I420,colorimetry=bt709"
            }
        }
    }

    /// The settings of the encoder, as Windows' (`encoder::capture_args`): a constant rate, a buffer of a quarter
    /// second, a key picture every two seconds, no pictures that wait for later ones.
    fn settings(self, kbps: u32, fps: u32) -> Vec<(&'static str, String)> {
        let gop = (fps * 2).to_string();
        let buffer = (kbps / 4).to_string();
        let rate = kbps.to_string();
        let mut settings = match self {
            Encoder::Va | Encoder::VaLowPower => vec![
                ("rate-control", "cbr".to_string()),
                ("bitrate", rate),
                ("cpb-size", buffer),
                ("b-frames", "0".to_string()),
                ("ref-frames", "1".to_string()),
                ("key-int-max", gop),
            ],
            Encoder::Nvidia => vec![
                ("rc-mode", "cbr".to_string()),
                ("bitrate", rate),
                ("vbv-buffer-size", buffer),
                ("bframes", "0".to_string()),
                ("zerolatency", "true".to_string()),
                ("gop-size", gop),
            ],
            Encoder::OpenH264 => vec![
                ("rate-control", "bitrate".to_string()),
                // In bits a second, unlike the others
                ("bitrate", (u64::from(kbps) * 1000).to_string()),
                ("gop-size", gop),
                ("complexity", "low".to_string()),
                ("multi-thread", "4".to_string()),
            ],
            Encoder::X264 => vec![
                ("tune", "zerolatency".to_string()),
                ("speed-preset", "ultrafast".to_string()),
                ("bitrate", rate),
                ("vbv-buf-capacity", "250".to_string()),
                ("bframes", "0".to_string()),
                ("byte-stream", "true".to_string()),
                ("key-int-max", gop),
            ],
        };
        settings.push(("aud", "true".to_string()));
        settings
    }
}

/// Gives the encoder of the pipeline (`name=encoder`) its settings. Which of them there are differs with the version
/// of GStreamer.
fn set_up(pipeline: &gst::Element, settings: &[(&str, String)]) {
    let Some(encoder) = pipeline
        .downcast_ref::<gst::Bin>()
        .and_then(|bin| bin.by_name("encoder"))
    else {
        return;
    };
    for (name, value) in settings {
        if encoder.has_property(name) {
            encoder.set_property_from_str(name, value);
        }
    }
}

/// The picture with an access unit delimiter at its start (`protocol`); not every encoder puts one.
fn delimited(picture: &[u8]) -> Vec<u8> {
    if picture.starts_with(&[0, 0, 0, 1, 9]) || picture.starts_with(&[0, 0, 1, 9]) {
        return picture.to_vec();
    }
    // Any slice types
    let mut out = vec![0, 0, 0, 1, 9, 0xf0];
    out.extend_from_slice(picture);
    out
}

pub fn init() -> Result<(), String> {
    gst::init().map_err(|e| format!("GStreamer を使えません（{e}）"))
}

/// Whether GStreamer has the element (its package is there, and for a GPU's, its driver).
pub fn has(element: &str) -> bool {
    gst::ElementFactory::find(element).is_some()
}

/// Whether the plugin is installed, with or without elements that this GPU can use.
pub fn has_plugin(name: &str) -> bool {
    gst::Registry::get().find_plugin(name).is_some()
}

/// The first encoder that encodes a few pictures on this PC. Blocks.
pub fn pick() -> Option<Encoder> {
    ORDER.into_iter().find(|encoder| {
        has(encoder.element())
            && match encodes(*encoder) {
                Ok(()) => true,
                Err(why) => {
                    crate::display::log::line(&format!(
                        "{} does not encode: {why}",
                        encoder.element()
                    ));
                    false
                }
            }
    })
}

fn encodes(encoder: Encoder) -> Result<(), String> {
    let description = format!(
        "videotestsrc num-buffers=3 ! video/x-raw,width=640,height=360,framerate=30/1 ! {} ! {} name=encoder ! fakesink",
        encoder.conversion(),
        encoder.element()
    );
    let pipeline = gst::parse::launch(&description).map_err(|e| e.to_string())?;
    set_up(&pipeline, &encoder.settings(4000, 30));
    let result = (|| {
        pipeline
            .set_state(gst::State::Playing)
            .map_err(|e| e.to_string())?;
        let bus = pipeline.bus().ok_or("no bus")?;
        let message = bus.timed_pop_filtered(
            gst::ClockTime::from_mseconds(TRY.as_millis() as u64),
            &[gst::MessageType::Eos, gst::MessageType::Error],
        );
        match message.as_ref().map(|m| m.view()) {
            Some(gst::MessageView::Eos(_)) => Ok(()),
            Some(gst::MessageView::Error(e)) => Err(e.error().to_string()),
            _ => Err("no answer".to_string()),
        }
    })();
    let _ = pipeline.set_state(gst::State::Null);
    result
}

/// What gives the encoder its pictures.
struct Feed {
    source: gst_app::AppSrc,
    caps: Option<gst::Caps>,
    last: Option<gst::Buffer>,
    started: Instant,
    pts: u64,
    fps: u32,
}

impl Feed {
    /// The caps of the pictures, at the rate they come at most: the encoder gives each picture its share of the
    /// bitrate by it (KWin's say no rate).
    fn set_caps(&mut self, seen: &gst::CapsRef) {
        let mut caps = seen.to_owned();
        for structure in caps.make_mut().iter_mut() {
            structure.set("framerate", gst::Fraction::new(self.fps as i32, 1));
            structure.remove_field("max-framerate");
        }
        if self.caps.as_ref() != Some(&caps) {
            self.source.set_caps(Some(&caps));
            self.caps = Some(caps);
        }
    }

    /// Gives the encoder the last picture, at this time. Does not wait: a picture the encoder has not taken yet is
    /// dropped for this one.
    fn push(&mut self) -> Result<(), gst::FlowError> {
        let Some(last) = &self.last else {
            return Ok(());
        };
        let mut picture = last.copy();
        self.pts = (self.started.elapsed().as_nanos() as u64).max(self.pts + 1);
        {
            let picture = picture.make_mut();
            picture.set_pts(gst::ClockTime::from_nseconds(self.pts));
            picture.set_dts(gst::ClockTime::NONE);
            picture.set_duration(gst::ClockTime::NONE);
        }
        self.source.push_buffer(picture).map(|_| ())
    }
}

fn lock(feed: &Mutex<Feed>) -> MutexGuard<'_, Feed> {
    feed.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The pipeline of one capture, with the pictures it gives.
pub struct Capture {
    pipeline: gst::Pipeline,
    pictures: mpsc::Receiver<Vec<u8>>,
    errors: mpsc::UnboundedReceiver<String>,
    feed: Arc<Mutex<Feed>>,
    /// The pictures that KWin gave.
    taken: Arc<AtomicU64>,
    first: Option<Vec<u8>>,
    error: String,
}

impl Capture {
    /// Takes the PipeWire node, and waits for the first picture of it.
    pub async fn start(
        encoder: Encoder,
        node: u32,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<Self, String> {
        // Starting a pipeline waits for PipeWire, for as long as 30 s when the stream does not come
        let mut capture = tokio::task::spawn_blocking(move || {
            Self::launch(encoder, node, width, height, fps)
        })
        .await
        .map_err(|e| format!("画面を取り込めません（{e}）"))??;
        let first = tokio::time::timeout(FIRST_PICTURE, capture.picture())
            .await
            .map_err(|_| "画面を取り込めません（応答がありません）".to_string())?;
        match first {
            Ok(picture) => {
                capture.first = Some(picture);
                Ok(capture)
            }
            Err(()) => Err(format!("画面を取り込めません（{}）", capture.error)),
        }
    }

    fn launch(
        encoder: Encoder,
        node: u32,
        width: u32,
        height: u32,
        fps: u32,
    ) -> Result<Self, String> {
        let failed = |e: &dyn std::fmt::Display| format!("画面を取り込めません（{e}）");
        let description = format!(
            "pipewiresrc path={node} do-timestamp=true ! video/x-raw(ANY),max-framerate=[0/1,{fps}/1] ! {} \
             ! appsink name=taken sync=false async=false max-buffers=1 \
             appsrc name=feed is-live=true format=time max-buffers=1 max-bytes=0 leaky-type=downstream \
             ! {} name=encoder ! video/x-h264,stream-format=byte-stream,alignment=au \
             ! appsink name=encoded sync=false async=false max-buffers=1",
            encoder.conversion(),
            encoder.element()
        );
        let pipeline = gst::parse::launch(&description).map_err(|e| failed(&e))?;
        set_up(
            &pipeline,
            &encoder.settings(bitrate_kbps(width, height, fps), fps),
        );
        let pipeline = pipeline
            .downcast::<gst::Pipeline>()
            .map_err(|_| failed(&"no pipeline"))?;
        pipeline.use_clock(None::<&gst::Clock>);
        let sink = |name: &str| {
            pipeline
                .by_name(name)
                .and_then(|e| e.downcast::<gst_app::AppSink>().ok())
                .ok_or_else(|| failed(&name))
        };
        let source = pipeline
            .by_name("feed")
            .and_then(|e| e.downcast::<gst_app::AppSrc>().ok())
            .ok_or_else(|| failed(&"feed"))?;
        let feed = Arc::new(Mutex::new(Feed {
            source,
            caps: None,
            last: None,
            started: Instant::now(),
            pts: 0,
            fps,
        }));
        let taken = Arc::new(AtomicU64::new(0));
        sink("taken")?.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample({
                    let (feed, taken) = (feed.clone(), taken.clone());
                    move |sink| {
                        let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                        let (Some(caps), Some(picture)) = (sample.caps(), sample.buffer_owned())
                        else {
                            return Ok(gst::FlowSuccess::Ok);
                        };
                        taken.fetch_add(1, Ordering::SeqCst);
                        let mut feed = lock(&feed);
                        feed.set_caps(caps);
                        feed.last = Some(picture);
                        feed.push()?;
                        Ok(gst::FlowSuccess::Ok)
                    }
                })
                .build(),
        );
        let (encoded, pictures) = mpsc::channel(1);
        sink("encoded")?.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                    let picture = buffer.map_readable().map_err(|_| gst::FlowError::Error)?;
                    // Waits when the line to the device is behind: the encoder waits, and pictures are dropped
                    // before it
                    encoded
                        .blocking_send(delimited(picture.as_slice()))
                        .map_err(|_| gst::FlowError::Flushing)?;
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );
        let (failure, errors) = mpsc::unbounded_channel();
        let bus = pipeline.bus().ok_or_else(|| failed(&"no bus"))?;
        bus.set_sync_handler(move |_, message| {
            match message.view() {
                gst::MessageView::Error(e) => {
                    let _ = failure.send(format!(
                        "{}\n{}",
                        e.debug().map(|d| d.to_string()).unwrap_or_default(),
                        e.error()
                    ));
                }
                gst::MessageView::Eos(_) => {
                    let _ = failure.send("end of stream".to_string());
                }
                _ => {}
            }
            gst::BusSyncReply::Drop
        });
        let capture = Self {
            pipeline,
            pictures,
            errors,
            feed,
            taken,
            first: None,
            error: String::new(),
        };
        if let Err(e) = capture.pipeline.set_state(gst::State::Playing) {
            crate::display::log::line(&format!("the capture did not start: {e}"));
            return Err("画面を取り込めません（応答がありません）".to_string());
        }
        Ok(capture)
    }

    /// The pictures that came with the start.
    pub fn first(&mut self) -> Vec<Vec<u8>> {
        self.first.take().into_iter().collect()
    }

    /// The next picture; an error when the pipeline ended. Cancel safe.
    pub async fn picture(&mut self) -> Result<Vec<u8>, ()> {
        tokio::select! {
            biased;
            why = self.errors.recv() => {
                self.error = why.unwrap_or_default();
                Err(())
            }
            picture = self.pictures.recv() => picture.ok_or(()),
        }
    }

    /// The last picture is encoded again a few times, which makes a still screen sharp.
    pub fn sharpen(&self) {
        let (feed, taken) = (self.feed.clone(), self.taken.clone());
        let at = taken.load(Ordering::SeqCst);
        std::thread::spawn(move || {
            for _ in 0..REPAINTS {
                // The screen moved again: its own pictures come
                if taken.load(Ordering::SeqCst) != at || lock(&feed).push().is_err() {
                    break;
                }
                std::thread::sleep(BETWEEN);
            }
        });
    }

    /// What GStreamer said when it ended.
    pub fn error(&self) -> &str {
        &self.error
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // The thread that waits for the line to take a picture stops waiting
        self.pictures.close();
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}
