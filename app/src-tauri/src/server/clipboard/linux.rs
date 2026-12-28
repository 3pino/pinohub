//! Linux: the clipboard tells of each new owner. Wayland with the data control protocol (KDE and wlroots), else the X11
//! clipboard with XFixes (an X11 session; on GNOME, XWayland's copy of the same clipboard). The content is read at
//! once: an app may be gone right after it copied (a screenshot tool).

use super::{png_of, Copied, Picture};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use wl_clipboard_rs::paste::Seat;
use wl_clipboard_rs::watch::{ClipboardEvent, ClipboardType, Watcher};
use x11rb::connection::Connection;
use x11rb::protocol::xfixes::{ConnectionExt as _, SelectionEventMask};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt as _, CreateWindowAux, EventMask, GetPropertyReply, Property,
    Window, WindowClass,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

/// An app which stops sending what was asked of it for this long is given up, or no later copy would be seen.
const STALL: Duration = Duration::from_secs(30);
/// Before watching again after the display server was lost.
const AGAIN: Duration = Duration::from_secs(5);

/// The clipboard has a new owner which is being read.
static READING: AtomicBool = AtomicBool::new(false);

pub fn unread() -> bool {
    READING.load(Ordering::SeqCst)
}

pub fn run(mut seen: impl FnMut(Copied, bool)) {
    loop {
        let wayland = std::env::var_os("WAYLAND_DISPLAY")
            .map(|_| Watcher::new(ClipboardType::Regular, Seat::Unspecified));
        let why = match wayland {
            Some(Ok(watcher)) => wayland_watch(watcher, &mut seen),
            // GNOME has no data control protocol
            _ => x11_watch(&mut seen),
        };
        if let Err(why) = why {
            crate::diag::warn_change("clip", &format!("cannot watch the clipboard: {why}"));
        }
        std::thread::sleep(AGAIN);
    }
}

fn cannot_read(why: String) {
    crate::diag::warn_change("clip", &format!("cannot read the clipboard: {why}"));
}

fn wayland_watch(mut watcher: Watcher, seen: &mut impl FnMut(Copied, bool)) -> Result<(), String> {
    // The first event is of what is there already
    let mut existing = true;
    while let Some(event) = watcher.next_event().map_err(|e| format!("Wayland: {e}"))? {
        match event {
            ClipboardEvent::Changed {
                mime_types,
                mut offer,
                ..
            } => {
                READING.store(true, Ordering::SeqCst);
                let copied = classify(&mime_types, |mime| {
                    read_all(offer.receive(mime).map_err(|e| e.to_string())?)
                });
                match copied {
                    Ok(copied) => seen(copied, existing),
                    Err(why) => cannot_read(why),
                }
                READING.store(false, Ordering::SeqCst);
            }
            ClipboardEvent::Cleared { .. } => seen(Copied::Empty, existing),
        }
        existing = false;
    }
    Ok(())
}

/// Reads to the end of what an app sends.
fn read_all(mut pipe: impl Read + AsRawFd) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut part = vec![0u8; 64 * 1024];
    loop {
        let mut fd = libc::pollfd {
            fd: pipe.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one descriptor, which lives through the call
        match unsafe { libc::poll(&mut fd, 1, STALL.as_millis() as libc::c_int) } {
            0 => return Err("the app which copied sends nothing".into()),
            n if n < 0 => {
                let error = std::io::Error::last_os_error();
                if error.kind() != std::io::ErrorKind::Interrupted {
                    return Err(error.to_string());
                }
            }
            _ => match pipe.read(&mut part).map_err(|e| e.to_string())? {
                0 => return Ok(out),
                n => out.extend_from_slice(&part[..n]),
            },
        }
    }
}

const TEXTS: [&str; 5] = [
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
    "TEXT",
];
/// The formats of a picture, the one to take first.
const PICTURES: [&str; 5] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
    "image/bmp",
];
/// KDE's mark of a password (KeePassXC and others). GTK needs a `/` in a name, so some use the second.
const SECRETS: [&str; 2] = ["x-kde-passwordManagerHint", "text/x-kde-passwordManagerHint"];

/// What the clipboard holds, from the names of its formats; `read` gets one of them.
fn classify(
    formats: &[String],
    mut read: impl FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<Copied, String> {
    if formats.is_empty() {
        return Ok(Copied::Empty);
    }
    let held = |name: &&str| formats.iter().any(|f| f == name);
    for mark in SECRETS.iter().filter(|m| held(m)) {
        if read(mark)?.trim_ascii() == b"secret" {
            return Ok(Copied::Private);
        }
    }
    if let Some(format) = TEXTS.iter().find(|f| held(f)) {
        let text = String::from_utf8_lossy(&read(format)?).into_owned();
        if !text.trim().is_empty() {
            return Ok(Copied::Text(text));
        }
    }
    if let Some(&mime) = PICTURES.iter().find(|f| held(f)) {
        let bytes = read(mime)?;
        if !bytes.is_empty() {
            return Ok(Copied::Picture(match mime {
                "image/bmp" => png_of(&bytes)?,
                _ => Picture { mime, bytes },
            }));
        }
    }
    Ok(Copied::Other)
}

type X11Result<T> = Result<T, Box<dyn std::error::Error>>;

struct X11 {
    conn: RustConnection,
    /// Unseen: what is asked of the clipboard arrives in its property.
    window: Window,
    clipboard: Atom,
    targets: Atom,
    incr: Atom,
    property: Atom,
    /// The clipboard has a new owner which was not read yet.
    changed: bool,
}

impl X11 {
    fn new() -> X11Result<Self> {
        let (conn, screen) = x11rb::connect(None)?;
        let window = conn.generate_id()?;
        let root = conn.setup().roots[screen].root;
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        let atom = |name: &str| -> X11Result<Atom> {
            Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
        };
        let (clipboard, targets) = (atom("CLIPBOARD")?, atom("TARGETS")?);
        let (incr, property) = (atom("INCR")?, atom("PINOHUB_CLIP")?);
        conn.xfixes_query_version(5, 0)?.reply()?;
        conn.xfixes_select_selection_input(
            window,
            clipboard,
            SelectionEventMask::SET_SELECTION_OWNER
                | SelectionEventMask::SELECTION_WINDOW_DESTROY
                | SelectionEventMask::SELECTION_CLIENT_CLOSE,
        )?;
        conn.flush()?;
        Ok(Self {
            conn,
            window,
            clipboard,
            targets,
            incr,
            property,
            changed: false,
        })
    }

    /// The next event which is not of a new owner; those are only noted.
    fn event(&mut self, until: Instant) -> X11Result<Event> {
        loop {
            match self.conn.poll_for_event()? {
                Some(Event::XfixesSelectionNotify(_)) => self.changed = true,
                Some(event) => return Ok(event),
                None if Instant::now() > until => {
                    return Err("the app which copied does not answer".into())
                }
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        }
    }

    fn take_property(&self) -> X11Result<GetPropertyReply> {
        let reply = self
            .conn
            .get_property(
                true,
                self.window,
                self.property,
                AtomEnum::ANY,
                0,
                u32::MAX / 4,
            )?
            .reply()?;
        Ok(reply)
    }

    /// The clipboard's content as `target`; None: its owner does not give that.
    fn convert(&mut self, target: Atom) -> X11Result<Option<GetPropertyReply>> {
        self.conn.delete_property(self.window, self.property)?;
        self.conn.convert_selection(
            self.window,
            self.clipboard,
            target,
            self.property,
            x11rb::CURRENT_TIME,
        )?;
        self.conn.flush()?;
        let until = Instant::now() + STALL;
        let property = loop {
            if let Event::SelectionNotify(e) = self.event(until)? {
                if e.requestor == self.window && e.target == target {
                    break e.property;
                }
            }
        };
        if property == x11rb::NONE {
            return Ok(None);
        }
        let mut reply = self.take_property()?;
        if reply.type_ != self.incr {
            return Ok(Some(reply));
        }
        // A large content comes in parts: each one is a new value of the property, an empty one is the end
        let mut all = Vec::new();
        loop {
            let until = Instant::now() + STALL;
            loop {
                if let Event::PropertyNotify(e) = self.event(until)? {
                    if e.window == self.window
                        && e.atom == self.property
                        && e.state == Property::NEW_VALUE
                    {
                        break;
                    }
                }
            }
            let part = self.take_property()?;
            if part.value.is_empty() {
                reply.value = all;
                return Ok(Some(reply));
            }
            all.extend(part.value);
        }
    }

    fn read(&mut self) -> X11Result<Copied> {
        let Some(targets) = self.convert(self.targets)? else {
            return Ok(Copied::Empty);
        };
        let atoms: Vec<Atom> = targets.value32().into_iter().flatten().collect();
        let mut names = Vec::with_capacity(atoms.len());
        for &atom in &atoms {
            let name = self.conn.get_atom_name(atom)?.reply()?.name;
            names.push(String::from_utf8_lossy(&name).into_owned());
        }
        classify(&names, |name| {
            let Some(at) = names.iter().position(|n| n == name) else {
                return Ok(Vec::new());
            };
            let reply = self.convert(atoms[at]).map_err(|e| e.to_string())?;
            Ok(reply.map(|r| r.value).unwrap_or_default())
        })
        .map_err(Into::into)
    }

    /// Returns when the clipboard has a new owner.
    fn wait(&mut self) -> X11Result<()> {
        while !self.changed {
            if let Event::XfixesSelectionNotify(_) = self.conn.wait_for_event()? {
                self.changed = true;
            }
        }
        self.changed = false;
        Ok(())
    }
}

fn x11_watch(seen: &mut impl FnMut(Copied, bool)) -> Result<(), String> {
    let mut x = X11::new().map_err(|e| format!("X11: {e}"))?;
    let mut existing = true;
    loop {
        READING.store(true, Ordering::SeqCst);
        match x.read() {
            Ok(copied) => seen(copied, existing),
            Err(why) => cannot_read(why.to_string()),
        }
        READING.store(false, Ordering::SeqCst);
        existing = false;
        x.wait().map_err(|e| format!("X11: {e}"))?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;

    fn of(formats: &[(&str, &[u8])]) -> Copied {
        let names: Vec<String> = formats.iter().map(|(n, _)| (*n).to_owned()).collect();
        classify(&names, |name| {
            Ok(formats.iter().find(|(n, _)| *n == name).unwrap().1.to_vec())
        })
        .unwrap()
    }

    #[test]
    fn a_text_before_a_picture_and_a_secret_before_both() {
        let png = ("image/png", b"png".as_slice());
        let picture = Copied::Picture(Picture {
            mime: "image/png",
            bytes: b"png".to_vec(),
        });
        assert_eq!(of(&[("TARGETS", b""), png]), picture);
        assert_eq!(of(&[("image/jpeg", b"jpg"), png]), picture);
        assert_eq!(of(&[("text/plain", b" "), png]), picture);
        assert_eq!(
            of(&[png, ("UTF8_STRING", b"hi")]),
            Copied::Text("hi".into())
        );
        assert_eq!(
            of(&[
                ("text/plain", b"pw"),
                ("x-kde-passwordManagerHint", b"secret")
            ]),
            Copied::Private
        );
        assert_eq!(
            of(&[("text/uri-list", b"file:///a"), ("image/png", b"")]),
            Copied::Other
        );
    }

    /// Runs `command` with `input`; it stays behind as the clipboard's owner.
    fn copy(command: &[&str], input: &[u8]) {
        let mut child = Command::new(command[0])
            .args(&command[1..])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("{command:?}: {e}"));
        child.stdin.take().unwrap().write_all(input).unwrap();
        assert!(child.wait().unwrap().success(), "{command:?}");
    }

    /// Copies of the kinds a screenshot tool and a password manager make, seen by the watch of the display server of
    /// this process (scripts/test-clipboard.sh starts one without a screen, for Wayland and for X11).
    #[test]
    #[ignore = "needs a display server of its own: scripts/test-clipboard.sh"]
    fn copies_on_a_display_server() {
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
        let set = |format: &str, input: &[u8]| {
            if wayland {
                copy(&["wl-copy", "--type", format], input);
            } else {
                copy(
                    &["xclip", "-selection", "clipboard", "-t", format, "-i"],
                    input,
                );
            }
        };
        set("UTF8_STRING", "before".as_bytes());
        // xclip takes the clipboard after it has returned
        std::thread::sleep(Duration::from_secs(1));
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            run(move |copied, existing| {
                let _ = tx.send((copied, existing));
            })
        });
        let next = || rx.recv_timeout(Duration::from_secs(60)).unwrap();
        let mut last = Copied::Text("before".into());
        assert_eq!(next(), (last.clone(), true));
        // Larger than one request of X11 holds: it comes in parts
        let large: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        for bytes in [b"a small one".to_vec(), large, b"another one".to_vec()] {
            set("image/png", &bytes);
            // The owner which leaves can be told of as an empty clipboard or as the content before first
            let (copied, existing) = std::iter::from_fn(|| Some(next()))
                .find(|(c, _)| !matches!(c, Copied::Other | Copied::Empty) && *c != last)
                .unwrap();
            assert!(!existing);
            last = Copied::Picture(Picture {
                mime: "image/png",
                bytes,
            });
            assert_eq!(copied, last);
        }

        // What Pinohub writes (a picture from another device) is read back with the same pixels, so it is known and
        // not sent back
        let rgba: Vec<u8> = (0..16u8 * 4).map(|i| i.wrapping_mul(37)).collect();
        let mut ours = arboard::Clipboard::new().unwrap();
        ours.set_image(arboard::ImageData {
            width: 4,
            height: 4,
            bytes: rgba.as_slice().into(),
        })
        .unwrap();
        let (copied, _) = std::iter::from_fn(|| Some(next()))
            .find(|(c, _)| !matches!(c, Copied::Other | Copied::Empty) && *c != last)
            .unwrap();
        let Copied::Picture(picture) = copied else {
            panic!("not a picture: {copied:?}");
        };
        assert_eq!(super::super::pixels(&picture.bytes), Some((4, 4, rgba)));
    }
}
