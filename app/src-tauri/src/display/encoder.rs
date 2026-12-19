//! The picture of the virtual monitor, as H.264 on ffmpeg's standard output: ffmpeg's `ddagrab` (Desktop
//! Duplication) takes the picture on the GPU, and the encoder is the GPU's own when there is one (docs/display.md).
//!
//! Only a picture that changed is taken and sent (`dup_frames=0`, `-fps_mode passthrough`): a screen that does not
//! move costs the PC nothing. The cost of one picture is the copy from the GPU to the CPU and the change of its
//! colors (BGRA to NV12); the second is done on the GPU where it can be (NVENC takes the GPU's picture as it is;
//! QSV is given the CPU's picture back as it is, and changes the colors itself).

use std::path::Path;
use std::process::Stdio;

/// An H.264 encoder, in the order that is tried: the GPU's own are quick and cost the PC little.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoder {
    Nvenc,
    Amf,
    /// Intel Quick Sync, the colors changed by the encoder on the GPU.
    QsvGpu,
    /// Intel Quick Sync, the colors changed on the CPU (where `QsvGpu` does not run).
    Qsv,
    X264,
}

pub const ORDER: [Encoder; 5] = [
    Encoder::Nvenc,
    Encoder::Amf,
    Encoder::QsvGpu,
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

impl Encoder {
    fn codec(self) -> &'static str {
        match self {
            Encoder::Nvenc => "h264_nvenc",
            Encoder::Amf => "h264_amf",
            Encoder::QsvGpu | Encoder::Qsv => "h264_qsv",
            Encoder::X264 => "libx264",
        }
    }
}

pub struct Settings {
    /// ddagrab's output: the index of the virtual monitor among the monitors.
    pub output_index: usize,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// The bitrate in kbit/s: a picture of this size and rate, with room for text to stay sharp. USB is far above it.
pub fn bitrate_kbps(width: u32, height: u32, fps: u32) -> u32 {
    let bits = u64::from(width) * u64::from(height) * u64::from(fps) / 6;
    ((bits / 1000) as u32).clamp(4000, 60000)
}

/// The arguments of ffmpeg that capture the monitor and encode it to stdout.
pub fn capture_args(encoder: Encoder, settings: &Settings) -> Vec<String> {
    let kbps = bitrate_kbps(settings.width, settings.height, settings.fps);
    let gop = settings.fps * 2;
    let source = format!(
        "ddagrab=output_idx={}:framerate={}:draw_mouse=true:dup_frames=0",
        settings.output_index, settings.fps
    );
    let mut args = strings(&["-hide_banner", "-loglevel", "warning", "-nostdin"]);
    if encoder == Encoder::QsvGpu {
        args.extend(strings(&QSV_DEVICE));
    }
    args.extend(strings(&["-f", "lavfi", "-i"]));
    match encoder {
        // The frames stay on the GPU
        Encoder::Nvenc => {
            args.push(source);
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
            ]));
        }
        Encoder::Amf => {
            args.push(format!("{source},hwdownload,format=bgra"));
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
        Encoder::QsvGpu => {
            // The picture goes to the CPU and straight back to the GPU of QSV, which changes its colors. The
            // graph of `-vf` is where a device can be given to `hwupload`: the one of `-i` has none.
            // `setparams`: the stream would say that its colors are for the full range (the picture is RGB), and
            // they are not, so they come out wrong. `vpp_qsv` is not used: it keeps the last picture until the next
            // one comes, which a screen that stands still never sends.
            args.push(format!("{source},hwdownload,format=bgra"));
            args.extend(strings(&["-vf", QSV_FILTER]));
            args.extend(qsv_options());
        }
        Encoder::Qsv => {
            args.push(format!("{source},hwdownload,format=bgra"));
            args.extend(qsv_options());
            args.extend(strings(&["-pix_fmt", "nv12"]));
        }
        Encoder::X264 => {
            args.push(format!("{source},hwdownload,format=bgra"));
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
        // delimiter, which is where the PC cuts the stream
        "-bsf:v",
        "dump_extra=freq=keyframe,h264_metadata=aud=insert",
        "-flush_packets",
        "1",
        "-f",
        "h264",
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
    if encoder == Encoder::QsvGpu {
        args.extend(strings(&QSV_DEVICE));
    }
    args.extend(strings(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=black:s=640x360:r=30",
    ]));
    if encoder == Encoder::QsvGpu {
        // The same graph as the capture's, from a picture that is not on the screen
        args.extend(strings(&[
            "-vf",
            &format!("format=bgra,{QSV_FILTER}"),
            "-frames:v",
            "5",
        ]));
    } else {
        args.extend(strings(&["-frames:v", "5", "-pix_fmt", "yuv420p"]));
    }
    args.push("-c:v".to_string());
    args.push(encoder.codec().to_string());
    args.extend(strings(&["-f", "null", "-"]));
    args
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// The first encoder of [ORDER] that this PC's ffmpeg can run.
pub fn pick(ffmpeg: &Path) -> Encoder {
    for encoder in ORDER {
        if encoder == Encoder::X264 {
            break;
        }
        if works(ffmpeg, encoder) {
            return encoder;
        }
    }
    Encoder::X264
}

fn works(ffmpeg: &Path, encoder: Encoder) -> bool {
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
    command.status().map(|s| s.success()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> Settings {
        Settings {
            output_index: 2,
            width: 2560,
            height: 1600,
            fps: 60,
        }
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
            &"ddagrab=output_idx=2:framerate=60:draw_mouse=true:dup_frames=0".to_string()
        ));
        assert!(args.contains(&"h264_nvenc".to_string()));
        assert!(!args.iter().any(|a| a.contains("hwdownload")));
    }

    #[test]
    fn the_others_bring_the_frames_to_the_cpu() {
        for encoder in [Encoder::Amf, Encoder::QsvGpu, Encoder::Qsv, Encoder::X264] {
            let args = capture_args(encoder, &settings());
            assert!(args.iter().any(|a| a.ends_with(",hwdownload,format=bgra")));
        }
        let x264 = capture_args(Encoder::X264, &settings());
        assert!(x264.contains(&"zerolatency".to_string()));
    }

    #[test]
    fn qsv_changes_the_colors_on_the_gpu_when_it_can() {
        let at = |args: &[String], what: &str| args.iter().position(|a| a == what);
        let gpu = capture_args(Encoder::QsvGpu, &settings());
        // The device and the graph with `hwupload` are before the codec, and the graph is not the input's
        assert!(at(&gpu, "-init_hw_device").unwrap() < at(&gpu, "-i").unwrap());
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
        let args = probe_args(Encoder::QsvGpu);
        assert!(args
            .iter()
            .any(|a| a.contains("setparams=range=tv,hwupload")));
        assert!(args.contains(&"-filter_hw_device".to_string()));
        let at = args.iter().position(|a| a == "-c:v").unwrap();
        assert_eq!(args[at + 1], "h264_qsv");
    }
}
