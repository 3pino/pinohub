//! The picture of the virtual monitor, as H.264 on ffmpeg's standard output: ffmpeg's `ddagrab` (Desktop
//! Duplication) takes the picture on the GPU, and the encoder is the GPU's own when there is one (development/display.md).
//!
//! Only a picture that changed is taken and sent (`dup_frames=0`, `-fps_mode passthrough`): a screen that does not
//! move costs the PC nothing. No more are taken than the screen can show (`cap`). The cost of one picture is the copy from the GPU to the CPU and the change of its
//! colors (BGRA to NV12); the second is done on the GPU where it can be (NVENC takes the GPU's picture as it is;
//! QSV is given the CPU's picture back as it is, and changes the colors itself).

use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

/// An H.264 encoder, in the order that is tried: the GPU's own are quick and cost the PC little.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoder {
    Nvenc,
    Amf,
    /// Intel Quick Sync, the colors changed by the encoder on the GPU.
    QsvGpu,
    /// `QsvGpu` with the capture as ffmpeg's input, where more pictures wait when the encoder is behind: for a PC
    /// where the capture inside the graph does not run.
    QsvInput,
    /// Intel Quick Sync, the colors changed on the CPU (where `QsvGpu` does not run).
    Qsv,
    X264,
}

pub const ORDER: [Encoder; 6] = [
    Encoder::Nvenc,
    Encoder::Amf,
    Encoder::QsvGpu,
    Encoder::QsvInput,
    Encoder::Qsv,
    Encoder::X264,
];

/// The device QSV runs on. Direct3D 11 is not what the Intel runtime on the PC that was tried gives (error -9),
/// DXVA2 is.
const QSV_DEVICE: [&str; 4] = [
    "-init_hw_device",
    "qsv=hw:hw_any,child_device_type=dxva2",
    "-filter_hw_device",
    "hw",
];

/// What is done to the picture before QSV takes it.
const QSV_FILTER: &str = "setparams=range=tv,hwupload=extra_hw_frames=32";

/// A filter that runs `source`, a graph of ffmpeg's own with its own devices, inside another graph. QSV's device is
/// given to every filter of a graph that can take one, and `ddagrab` takes a Direct3D 11 device only: in here it makes
/// its own. The source is escaped once for the options of the filter and once for the graph (ffmpeg's "Notes on
/// filtergraph escaping").
fn within(source: &str) -> String {
    let escaped = |text: &str, special: &str| -> String {
        text.chars()
            .flat_map(|c| special.contains(c).then_some('\\').into_iter().chain([c]))
            .collect()
    };
    let once = escaped(source, "\\':");
    format!("movie=filename={}:f=lavfi", escaped(&once, "\\'[],;"))
}

impl Encoder {
    fn codec(self) -> &'static str {
        match self {
            Encoder::Nvenc => "h264_nvenc",
            Encoder::Amf => "h264_amf",
            Encoder::QsvGpu | Encoder::QsvInput | Encoder::Qsv => "h264_qsv",
            Encoder::X264 => "libx264",
        }
    }
}

pub struct Settings {
    /// ddagrab's output: the index of the virtual monitor among the monitors.
    pub output_index: usize,
    pub width: u32,
    pub height: u32,
    /// Pictures per second, at most (the user's choice).
    pub fps: u32,
    /// How often ffmpeg looks for a new picture; `fps` except in the measurement.
    pub capture_fps: u32,
    /// The rate of the monitor: a new picture cannot come more often.
    pub monitor_hz: u32,
}

/// The bitrate in kbit/s: a picture of this size and rate, with room for text to stay sharp. USB is far above it.
pub fn bitrate_kbps(width: u32, height: u32, fps: u32) -> u32 {
    let bits = u64::from(width) * u64::from(height) * u64::from(fps) / 6;
    ((bits / 1000) as u32).clamp(4000, 60000)
}

/// The filter after `ddagrab` that keeps the pictures to the rate. `ddagrab`'s own (`framerate`) holds only while
/// pictures keep coming: after a still screen it takes every change of the desktop until its clock has caught up, and a
/// pen moves the pointer 240 times a second. `select` leaves out what comes too soon after the last one, before it is
/// copied and encoded. Three quarters of a period: the screen's own pictures, a period apart give or take, all pass.
fn cap(settings: &Settings) -> String {
    let rate = settings.capture_fps.max(settings.monitor_hz).max(1);
    format!(
        ",select='isnan(prev_selected_t)+gte(t-prev_selected_t,{:.5})'",
        0.75 / f64::from(rate)
    )
}

/// The arguments of ffmpeg that capture the monitor and encode it to stdout.
pub fn capture_args(encoder: Encoder, settings: &Settings) -> Vec<String> {
    // The encoder gives each picture its share of the bitrate at the rate it is told, which is the rate of looking:
    // where pictures come less often than that, each gets as much more
    let comes = settings.monitor_hz.min(settings.capture_fps).max(1);
    let kbps =
        bitrate_kbps(settings.width, settings.height, settings.fps) * settings.capture_fps / comes;
    let gop = settings.fps * 2;
    let source = format!(
        "ddagrab=output_idx={}:framerate={}:draw_mouse=true:dup_frames=0{}",
        settings.output_index,
        settings.capture_fps,
        cap(settings)
    );
    let mut args = strings(&["-hide_banner", "-loglevel", "warning", "-nostdin"]);
    // The source is in a graph rather than an input: an input has more places where pictures wait when the encoder is
    // too slow for them (16 against 4). A picture that does not fit is not taken from the screen, so the next one that
    // is taken is the newest
    let graph = |filters: String| {
        strings(&[
            "-filter_complex",
            &format!("{filters}[picture]"),
            "-map",
            "[picture]",
        ])
    };
    let downloaded = ",hwdownload,format=bgra";
    match encoder {
        // The frames stay on the GPU
        Encoder::Nvenc => {
            args.extend(graph(source));
            args.extend(strings(&[
                "-c:v",
                "h264_nvenc",
                "-preset",
                "p1",
                "-tune",
                "ll",
                "-rc",
                "cbr",
                "-bf",
                "0",
                // Without it the encoder holds several pictures back until the next ones come, which a screen
                // that stands still never sends
                "-delay",
                "0",
            ]));
        }
        Encoder::Amf => {
            args.extend(graph(format!("{source}{downloaded}")));
            args.extend(strings(&[
                "-c:v",
                "h264_amf",
                "-usage",
                "ultralowlatency",
                "-quality",
                "speed",
                "-rc",
                "cbr",
                "-pix_fmt",
                "nv12",
            ]));
        }
        // The picture goes to the CPU and straight back to the GPU of QSV, which changes its colors. `setparams`: the
        // stream would say that its colors are for the full range (the picture is RGB), and they are not, so they
        // come out wrong. `vpp_qsv` is not used: it keeps the last picture until the next one comes, which a screen
        // that stands still never sends.
        Encoder::QsvGpu => {
            args.extend(strings(&QSV_DEVICE));
            let captured = within(&format!("{source}{downloaded}"));
            args.extend(graph(format!("{captured},{QSV_FILTER}")));
            args.extend(qsv_options());
        }
        Encoder::QsvInput => {
            // The graph of `-vf` is where a device can be given to `hwupload`: the one of `-i` has none
            args.extend(strings(&QSV_DEVICE));
            args.extend(strings(&["-f", "lavfi", "-i"]));
            args.push(format!("{source}{downloaded}"));
            args.extend(strings(&["-vf", QSV_FILTER]));
            args.extend(qsv_options());
        }
        Encoder::Qsv => {
            args.extend(graph(format!("{source}{downloaded}")));
            args.extend(qsv_options());
            args.extend(strings(&["-pix_fmt", "nv12"]));
        }
        Encoder::X264 => {
            args.extend(graph(format!("{source}{downloaded}")));
            args.extend(strings(&[
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-tune",
                "zerolatency",
                "-pix_fmt",
                "yuv420p",
            ]));
        }
    }
    args.extend(strings(&[
        "-b:v",
        &format!("{kbps}k"),
        "-maxrate",
        &format!("{kbps}k"),
        "-bufsize",
        &format!("{}k", kbps / 4),
        "-g",
        &gop.to_string(),
        // A picture goes out when it is made, at its own time: no copy of the last one to keep the rate
        "-fps_mode",
        "passthrough",
        // The decoder starts from a key frame and needs the parameter sets in it; each picture starts with a
        // delimiter
        "-bsf:v",
        "dump_extra=freq=keyframe,h264_metadata=aud=insert",
        "-flush_packets",
        "1",
        // FLV says how long each picture is, which is how the PC cuts the stream (`protocol::Pictures`). The
        // header of a pipe cannot be written again at the end: without the flag ffmpeg says so as an error
        "-flvflags",
        "no_duration_filesize",
        "-f",
        "flv",
        "pipe:1",
    ]));
    args
}

fn qsv_options() -> Vec<String> {
    strings(&[
        "-c:v",
        "h264_qsv",
        "-preset",
        "veryfast",
        "-look_ahead",
        "0",
        "-async_depth",
        "1",
        "-bf",
        "0",
    ])
}

/// The arguments that try to encode a few pictures with [encoder]: whether this PC has it.
pub fn probe_args(encoder: Encoder) -> Vec<String> {
    let mut args = strings(&["-hide_banner", "-loglevel", "error", "-nostdin"]);
    let picture = "color=c=black:s=640x360:r=30";
    // The same graph as the capture's, from a picture that is not on the screen
    match encoder {
        Encoder::QsvGpu => {
            args.extend(strings(&QSV_DEVICE));
            let captured = within(&format!("{picture},format=bgra"));
            args.extend(strings(&[
                "-filter_complex",
                &format!("{captured},{QSV_FILTER}[picture]"),
                "-map",
                "[picture]",
                "-frames:v",
                "5",
            ]));
        }
        Encoder::QsvInput => {
            args.extend(strings(&QSV_DEVICE));
            args.extend(strings(&["-f", "lavfi", "-i", picture]));
            args.extend(strings(&[
                "-vf",
                &format!("format=bgra,{QSV_FILTER}"),
                "-frames:v",
                "5",
            ]));
        }
        _ => {
            args.extend(strings(&["-f", "lavfi", "-i", picture]));
            args.extend(strings(&["-frames:v", "5", "-pix_fmt", "yuv420p"]));
        }
    }
    args.push("-c:v".to_string());
    args.push(encoder.codec().to_string());
    args.extend(strings(&["-f", "null", "-"]));
    args
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// How long a probe may take. One that runs takes a second or two. One that goes on for longer is waiting for a
/// graphics driver that does not answer (seen on a PC: the probe stayed, the desktop was frozen, and it ended when the
/// driver was reset).
const PROBE_LIMIT: Duration = Duration::from_secs(20);

/// A probe did not end within [PROBE_LIMIT].
#[derive(Debug, PartialEq, Eq)]
pub struct NotAnswering;

/// The first encoder of [ORDER] that this PC's ffmpeg can run. A probe that does not end is not a no: the graphics
/// do not answer, and what comes after it (the monitor, the capture) would wait for them as well.
pub fn pick(ffmpeg: &Path) -> Result<Encoder, NotAnswering> {
    for encoder in ORDER {
        if encoder == Encoder::X264 {
            break;
        }
        match works(ffmpeg, encoder) {
            Probe::Works => return Ok(encoder),
            Probe::Fails => {}
            Probe::NotAnswering => return Err(NotAnswering),
        }
    }
    Ok(Encoder::X264)
}

enum Probe {
    Works,
    Fails,
    NotAnswering,
}

fn works(ffmpeg: &Path, encoder: Encoder) -> Probe {
    let mut command = std::process::Command::new(ffmpeg);
    command
        .args(probe_args(encoder))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(super::CREATE_NO_WINDOW);
    }
    let Ok(mut child) = tauri_kit::session_end::spawn(&mut command) else {
        return Probe::Fails;
    };
    match finished_within(&mut child, PROBE_LIMIT) {
        Some(true) => Probe::Works,
        Some(false) => Probe::Fails,
        None => {
            // Not waited for after this: a process that the driver holds does not end
            let _ = child.kill();
            Probe::NotAnswering
        }
    }
}

/// Whether the child ended well; none when it is still going after `limit`.
fn finished_within(child: &mut Child, limit: Duration) -> Option<bool> {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status.success()),
            Ok(None) => {}
            Err(_) => return Some(false),
        }
        if start.elapsed() >= limit {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    /// A command that ends at once, and one that goes on for seconds.
    fn quick() -> Command {
        #[cfg(windows)]
        let mut command = Command::new("cmd");
        #[cfg(windows)]
        command.args(["/c", "exit", "0"]);
        #[cfg(not(windows))]
        let command = Command::new("true");
        command
    }

    fn slow() -> Command {
        #[cfg(windows)]
        let mut command = Command::new("ping");
        #[cfg(windows)]
        command.args(["-n", "6", "127.0.0.1"]);
        #[cfg(not(windows))]
        let mut command = Command::new("sleep");
        #[cfg(not(windows))]
        command.arg("5");
        command.stdout(Stdio::null());
        command
    }

    #[test]
    fn a_probe_that_ends_is_told_and_one_that_does_not_is_given_up() {
        let mut ended = quick().spawn().unwrap();
        assert_eq!(
            finished_within(&mut ended, Duration::from_secs(10)),
            Some(true)
        );
        let mut going = slow().spawn().unwrap();
        assert_eq!(
            finished_within(&mut going, Duration::from_millis(200)),
            None
        );
        let _ = going.kill();
    }

    #[test]
    fn a_program_that_is_not_there_does_not_work() {
        assert!(matches!(
            works(Path::new("no-such-ffmpeg-here"), Encoder::Qsv),
            Probe::Fails
        ));
    }

    fn settings() -> Settings {
        Settings {
            output_index: 2,
            width: 2560,
            height: 1600,
            fps: 60,
            capture_fps: 60,
            monitor_hz: 60,
        }
    }

    #[test]
    fn a_finer_look_keeps_the_share_of_a_picture() {
        let bitrate = |capture_fps, monitor_hz| {
            let args = capture_args(
                Encoder::X264,
                &Settings {
                    capture_fps,
                    monitor_hz,
                    ..settings()
                },
            );
            let at = args.iter().position(|a| a == "-b:v").unwrap();
            args[at + 1].clone()
        };
        assert_eq!(bitrate(60, 60), "40960k");
        // Twice as often a look, the same pictures: twice the number that the encoder shares out
        assert_eq!(bitrate(120, 60), "81920k");
        // The pictures come twice as often too: the number is the same
        assert_eq!(bitrate(120, 120), "40960k");
        // A rate below the monitor's (the user chose 30) stays as it is
        assert_eq!(bitrate(30, 60), "40960k");
    }

    #[test]
    fn the_bitrate_follows_the_size_and_stays_in_bounds() {
        assert_eq!(bitrate_kbps(1920, 1080, 60), 20736);
        assert_eq!(bitrate_kbps(320, 240, 30), 4000);
        assert_eq!(bitrate_kbps(7680, 4320, 120), 60000);
    }

    #[test]
    fn nvenc_keeps_the_frames_on_the_gpu() {
        let args = capture_args(Encoder::Nvenc, &settings());
        assert!(args.contains(
            &"ddagrab=output_idx=2:framerate=60:draw_mouse=true:dup_frames=0,\
              select='isnan(prev_selected_t)+gte(t-prev_selected_t,0.01250)'[picture]"
                .to_string()
        ));
        assert!(args.contains(&"h264_nvenc".to_string()));
        assert!(!args.iter().any(|a| a.contains("hwdownload")));
        let at = args.iter().position(|a| a == "-delay").unwrap();
        assert_eq!(args[at + 1], "0");
    }

    #[test]
    fn the_others_bring_the_frames_to_the_cpu() {
        for encoder in [Encoder::Amf, Encoder::QsvInput, Encoder::Qsv, Encoder::X264] {
            let args = capture_args(encoder, &settings());
            assert!(args.iter().any(|a| a.contains(",hwdownload,format=bgra")));
        }
        let x264 = capture_args(Encoder::X264, &settings());
        assert!(x264.contains(&"zerolatency".to_string()));
    }

    #[test]
    fn qsv_captures_inside_the_graph_that_uploads() {
        let at = |args: &[String], what: &str| args.iter().position(|a| a == what);
        let gpu = capture_args(Encoder::QsvGpu, &settings());
        assert!(at(&gpu, "-i").is_none());
        assert!(at(&gpu, "-vf").is_none());
        let filter = at(&gpu, "-filter_complex").unwrap();
        assert!(at(&gpu, "-init_hw_device").unwrap() < filter);
        assert!(filter < at(&gpu, "-c:v").unwrap());
        // Checked with ffmpeg 8.1: the source is one option of `movie`, with its own quotes, commas and colons
        assert_eq!(
            gpu[filter + 1],
            r"movie=filename=ddagrab=output_idx=2\\:framerate=60\\:draw_mouse=true\\:dup_frames=0\,select=\\\'isnan(prev_selected_t)+gte(t-prev_selected_t\,0.01250)\\\'\,hwdownload\,format=bgra:f=lavfi,setparams=range=tv,hwupload=extra_hw_frames=32[picture]"
        );
        // The same from the picture to the encoder as with the capture as the input
        let input = capture_args(Encoder::QsvInput, &settings());
        assert_eq!(
            gpu[at(&gpu, "-c:v").unwrap()..],
            input[at(&input, "-c:v").unwrap()..]
        );
    }

    #[test]
    fn qsv_changes_the_colors_on_the_gpu_when_it_can() {
        let at = |args: &[String], what: &str| args.iter().position(|a| a == what);
        let gpu = capture_args(Encoder::QsvInput, &settings());
        // The device and the graph with `hwupload` are before the codec, and the graph is not the input's
        assert!(at(&gpu, "-init_hw_device").unwrap() < at(&gpu, "-i").unwrap());
        assert!(at(&gpu, "-filter_complex").is_none());
        let filter = at(&gpu, "-vf").unwrap();
        assert!(filter > at(&gpu, "-i").unwrap());
        // The range is said (the stream is for the limited range) before the picture goes up
        assert!(gpu[filter + 1].starts_with("setparams=range=tv,hwupload"));
        assert!(!gpu[filter + 1].contains("vpp_qsv"));
        assert!(filter < at(&gpu, "-c:v").unwrap());
        assert!(at(&gpu, "-pix_fmt").is_none());
        // Without it the CPU changes the colors
        let cpu = capture_args(Encoder::Qsv, &settings());
        assert!(at(&cpu, "-init_hw_device").is_none());
        assert!(at(&cpu, "-vf").is_none());
        assert_eq!(cpu[at(&cpu, "-pix_fmt").unwrap() + 1], "nv12");
    }

    #[test]
    fn the_source_is_a_graph_of_its_own_where_it_can_be() {
        for encoder in ORDER.into_iter().filter(|e| *e != Encoder::QsvInput) {
            let args = capture_args(encoder, &settings());
            assert!(!args.contains(&"-i".to_string()));
            let at = args.iter().position(|a| a == "-filter_complex").unwrap();
            let source = if encoder == Encoder::QsvGpu {
                "movie=filename=ddagrab="
            } else {
                "ddagrab="
            };
            assert!(args[at + 1].starts_with(source));
            assert!(args[at + 1].ends_with("[picture]"));
            assert_eq!(args[at + 2], "-map");
            assert_eq!(args[at + 3], "[picture]");
        }
    }

    #[test]
    fn no_more_pictures_are_taken_than_the_screen_shows() {
        let faster_screen = Settings {
            monitor_hz: 120,
            ..settings()
        };
        // The one inside the graph has the same source, escaped
        for encoder in ORDER.into_iter().filter(|e| *e != Encoder::QsvGpu) {
            let args = capture_args(encoder, &faster_screen);
            let source = args.iter().find(|a| a.starts_with("ddagrab=")).unwrap();
            // Three quarters of a period of the screen, so that all of its own pictures pass
            let cap = "select='isnan(prev_selected_t)+gte(t-prev_selected_t,0.00625)'";
            let at = source.find(cap).unwrap();
            // Before the copy to the CPU
            assert!(source.find("hwdownload").is_none_or(|copy| copy > at));
        }
    }

    #[test]
    fn only_the_pictures_that_changed_are_sent() {
        for encoder in ORDER {
            let args = capture_args(encoder, &settings());
            assert!(args.iter().any(|a| a.contains(":dup_frames=0")));
            let at = args.iter().position(|a| a == "-fps_mode").unwrap();
            assert_eq!(args[at + 1], "passthrough");
        }
    }

    #[test]
    fn the_stream_has_delimiters_and_goes_to_stdout() {
        let args = capture_args(Encoder::X264, &settings());
        assert_eq!(args.last().map(String::as_str), Some("pipe:1"));
        assert_eq!(args[args.len() - 2], "flv");
        let at = args.iter().position(|a| a == "-bsf:v").unwrap();
        assert_eq!(
            args[at + 1],
            "dump_extra=freq=keyframe,h264_metadata=aud=insert"
        );
        let at = args.iter().position(|a| a == "-g").unwrap();
        assert_eq!(args[at + 1], "120");
    }

    #[test]
    fn a_probe_names_the_codec() {
        let args = probe_args(Encoder::Amf);
        let at = args.iter().position(|a| a == "-c:v").unwrap();
        assert_eq!(args[at + 1], "h264_amf");
        assert_eq!(args.last().map(String::as_str), Some("-"));
    }

    #[test]
    fn the_probe_of_qsv_on_the_gpu_runs_the_graph_of_the_capture() {
        for (encoder, graph) in [
            (Encoder::QsvGpu, "-filter_complex"),
            (Encoder::QsvInput, "-vf"),
        ] {
            assert!(probe_args(encoder).contains(&graph.to_string()));
        }
        let args = probe_args(Encoder::QsvGpu);
        assert!(args
            .iter()
            .any(|a| a.starts_with("movie=filename=color=")
                && a.contains("setparams=range=tv,hwupload")));
        assert!(args.contains(&"-filter_hw_device".to_string()));
        let at = args.iter().position(|a| a == "-c:v").unwrap();
        assert_eq!(args[at + 1], "h264_qsv");
    }
}
