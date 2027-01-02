//! Mouse and keyboard sharing: this PC's input goes to another of the user's devices over a screen edge
//! (development/share.md).
//!
//! One task holds it all: the devices at the edges, the approvals asked through the server, a connection to each
//! approved device, and the capture, which watches the edges of the devices that can be controlled now.

pub mod capture;
mod devices;
mod signal;
mod target;
mod tls;
pub mod wire;

use crate::data::store;
use crate::server::{PeerEvent, ServerLink};
use crate::tunnel::{Route, Tunnel};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use capture::Capture;
use devices::Node;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use signal::Signal;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::State;
use tokio::sync::{broadcast, mpsc};
use wire::{Side, TargetState};

/// A request which got no answer is sent again.
const ASK_AGAIN: Duration = Duration::from_secs(10);
/// The waits between connections to a device which is not there, and between requests it does not answer, grow to
/// this.
const LONGEST_WAIT: Duration = Duration::from_secs(30);

/// A PC is not controlled yet.
fn controllable(node: &Node) -> bool {
    node.os == "android"
}

/// A device at an edge, as kept in `secrets/share.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Target {
    /// Its tailnet node's stable ID.
    node: String,
    side: Side,
    name: String,
    /// Of the request (signal.rs).
    add: String,
    /// Its certificate, once it approved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cert: Option<String>,
    /// Its ID on the server, once it answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    device: Option<String>,
    /// The node of this PC it approved: a PC has one with its own core and one with the OS's Tailscale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    as_node: Option<String>,
    /// It did not approve, or took the approval back.
    #[serde(default)]
    refused: bool,
}

impl Target {
    fn refuse(&mut self) {
        self.refused = true;
        self.cert = None;
    }
}

/// What an answer of a target makes happen to its connection.
#[derive(Debug, PartialEq)]
enum Effect {
    Connect,
    /// It took the approval back.
    Drop,
}

/// Takes an answer which came from the device `from` into the target it is about.
fn answered(target: &mut Target, from: &str, signal: Signal) -> Option<Effect> {
    // Answers count only for a request: a certificate once pinned is not replaced
    let waiting = target.cert.is_none() && !target.refused;
    match signal {
        // It goes on being asked: a target which restarted shows the question again
        Signal::Pending { .. } if waiting => target.device = Some(from.to_owned()),
        Signal::Approved { cert, peer, .. } if waiting && BASE64.decode(&cert).is_ok() => {
            target.device = Some(from.to_owned());
            target.cert = Some(cert);
            target.as_node = Some(peer);
            return Some(Effect::Connect);
        }
        // Asked again from another node of this PC
        Signal::Approved { cert, peer, .. } if target.cert.as_ref() == Some(&cert) => {
            target.as_node = Some(peer);
            return Some(Effect::Connect);
        }
        Signal::Denied { .. } if waiting => target.refused = true,
        Signal::Removed { .. } if target.device.as_deref() == Some(from) => {
            target.refuse();
            return Some(Effect::Drop);
        }
        _ => {}
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TargetStatus {
    /// For its approval.
    Waiting,
    Refused,
    Offline,
    Connected,
    Shizuku,
    Screen,
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    node: String,
    side: Side,
    name: String,
    state: TargetStatus,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    targets: Vec<Row>,
    /// Why the input cannot be captured, empty when it can.
    error: String,
    /// The devices cannot be listed until the user gives the administrator rights again (Windows).
    approve: bool,
}

enum Command {
    Add { node: Node, side: Side },
    Remove { node: String },
}

/// The handle the screen uses.
#[derive(Clone)]
pub struct Share {
    commands: mpsc::UnboundedSender<Command>,
    status: Arc<Mutex<Status>>,
    tunnel: Tunnel,
}

pub fn start(tunnel: Tunnel, link: ServerLink) -> Share {
    let (commands, queued) = mpsc::unbounded_channel();
    let status = Arc::new(Mutex::new(Status::default()));
    let saved = store::share();
    let targets = saved
        .get("targets")
        .and_then(|list| serde_json::from_value(list.clone()).ok())
        .unwrap_or_default();
    let manager = Manager {
        tunnel: tunnel.clone(),
        link,
        status: status.clone(),
        targets,
        live: HashMap::new(),
        serial: 0,
        capture: None,
        watched: Vec::new(),
        capture_after: Instant::now(),
        active: None,
        error: String::new(),
    };
    tauri::async_runtime::spawn(manager.run(queued));
    Share {
        commands,
        status,
        tunnel,
    }
}

/// Whether this PC is set up to control another device.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn controls_another() -> bool {
    store::share()
        .get("targets")
        .and_then(Value::as_array)
        .is_some_and(|targets| !targets.is_empty())
}

#[tauri::command]
pub fn share_status(share: State<'_, Share>) -> Status {
    let mut status = share.status.lock().map(|s| s.clone()).unwrap_or_default();
    status.approve = share.tunnel.logins_unwritten();
    status
}

#[tauri::command]
pub async fn share_approve(share: State<'_, Share>) -> Result<(), String> {
    crate::tunnel::approve(share.tunnel.clone(), true).await
}

/// The user's devices which can be put at an edge.
#[tauri::command]
pub async fn share_candidates(share: State<'_, Share>) -> Result<Vec<Node>, String> {
    let devices = devices::tailnet(&share.tunnel, None).await?.devices;
    Ok(devices.into_iter().filter(controllable).collect())
}

#[tauri::command]
pub async fn share_add(share: State<'_, Share>, node: String, side: Side) -> Result<(), String> {
    let node = devices::own_device(&share.tunnel, &node)
        .await?
        .filter(controllable)
        .ok_or("このデバイスは使えません")?;
    // A phone is left by its left and right edges only: its bars cover the top and the bottom
    if matches!(side, Side::Top | Side::Bottom) {
        return Err("Android は左右のみ".into());
    }
    let _ = share.commands.send(Command::Add { node, side });
    Ok(())
}

#[tauri::command]
pub fn share_remove(share: State<'_, Share>, node: String) {
    let _ = share.commands.send(Command::Remove { node });
}

/// What is known of a target while Pinohub runs.
struct Live {
    conn: Option<target::Conn>,
    /// Which connection the events belong to.
    serial: u64,
    connected: bool,
    state: Option<TargetState>,
    wait: Duration,
    /// When to connect next.
    due: Instant,
    /// When to send the request next, and how long to wait after that.
    ask: Instant,
    ask_wait: Duration,
}

impl Default for Live {
    fn default() -> Self {
        Live {
            conn: None,
            serial: 0,
            connected: false,
            state: None,
            wait: Duration::from_secs(1),
            due: Instant::now(),
            ask: Instant::now(),
            ask_wait: ASK_AGAIN,
        }
    }
}

type ConnEvent = (String, u64, target::Event);
type Captured = (u64, capture::Event);

struct Manager {
    tunnel: Tunnel,
    link: ServerLink,
    status: Arc<Mutex<Status>>,
    targets: Vec<Target>,
    live: HashMap<String, Live>,
    /// Numbers connections and captures, so that what an old one still says is not taken.
    serial: u64,
    capture: Option<(u64, Capture)>,
    /// The edges the capture was told to watch.
    watched: Vec<Side>,
    capture_after: Instant,
    /// The target which has the input.
    active: Option<String>,
    error: String,
}

impl Manager {
    async fn run(mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        let mut peers = self.link.peers();
        let mut route = self.tunnel.route();
        let (connections, mut connected) = mpsc::unbounded_channel::<ConnEvent>();
        let (captures, mut captured) = mpsc::unbounded_channel::<Captured>();
        let mut tick = tokio::time::interval(Duration::from_secs(1));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                command = commands.recv() => {
                    let Some(command) = command else { return };
                    self.command(command);
                }
                peer = peers.recv() => match peer {
                    Ok(peer) => self.peer(peer),
                    Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(broadcast::error::RecvError::Closed) => return,
                },
                Some((node, serial, event)) = connected.recv() => self.connection(&node, serial, event),
                Some((serial, event)) = captured.recv() => {
                    if self.capture.as_ref().is_some_and(|(now, _)| *now == serial) {
                        let input = matches!(event, capture::Event::Input(_));
                        self.captured(event);
                        // A line of input changes nothing else, and a fast mouse sends a thousand a second
                        if input {
                            continue;
                        }
                    }
                }
                changed = route.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    self.soon();
                }
                // Without a target there is nothing to do by time
                _ = tick.tick(), if !self.targets.is_empty() => {
                    // The capture lets the input go when this stops (capture/child.rs)
                    if let Some((_, capture)) = &self.capture {
                        capture.alive();
                    }
                }
            }
            self.connect_due(&connections);
            self.ask_due();
            self.follow_capture(&captures);
            self.publish();
        }
    }

    fn command(&mut self, command: Command) {
        match command {
            Command::Add { node, side } => {
                // The same device at another edge keeps its approval
                let before = self.targets.iter().find(|t| t.node == node.id).cloned();
                let replaced: Vec<String> = self
                    .targets
                    .iter()
                    .filter(|t| t.side == side && t.node != node.id)
                    .map(|t| t.node.clone())
                    .collect();
                for other in replaced {
                    self.remove(&other);
                }
                self.drop_live(&node.id);
                self.targets.retain(|t| t.node != node.id);
                let kept = before.filter(|t| !t.refused);
                let add = kept.as_ref().map_or_else(new_add, |t| t.add.clone());
                self.targets.push(Target {
                    node: node.id,
                    side,
                    name: node.name,
                    add,
                    cert: kept.as_ref().and_then(|t| t.cert.clone()),
                    as_node: kept.as_ref().and_then(|t| t.as_node.clone()),
                    device: kept.and_then(|t| t.device),
                    refused: false,
                });
                self.save();
            }
            Command::Remove { node } => {
                self.remove(&node);
                self.save();
                if self.targets.is_empty() {
                    self.tunnel.sharing_ended();
                }
            }
        }
    }

    fn remove(&mut self, node: &str) {
        self.drop_live(node);
        let Some(at) = self.targets.iter().position(|t| t.node == node) else {
            return;
        };
        let gone = self.targets.remove(at);
        if let Some(device) = gone.device {
            self.tell_removed(device, gone.node);
        }
    }

    /// Tells the target `node` that this PC no longer controls it, so that it forgets the approval and closes its
    /// port to this PC. Best effort.
    fn tell_removed(&self, device: String, node: String) {
        let (tunnel, link) = (self.tunnel.clone(), self.link.clone());
        tauri::async_runtime::spawn(async move {
            if let Ok(net) = devices::tailnet(&tunnel, Some(&node)).await {
                let _ = link.send_peer(&device, &Signal::Removed { node: net.me }.data());
            }
        });
    }

    /// Closes what is open to `node`.
    fn drop_live(&mut self, node: &str) {
        if self.active.as_deref() == Some(node) {
            self.take_back();
        }
        self.live.remove(node);
    }

    /// The input comes back to this PC, and the target is told.
    fn take_back(&mut self) {
        let Some(node) = self.active.take() else {
            return;
        };
        if let Some((_, capture)) = &self.capture {
            capture.release();
        }
        if let Some(conn) = self.live.get(&node).and_then(|live| live.conn.as_ref()) {
            conn.send("leave".into());
            conn.set_active(false);
        }
    }

    /// Try again now.
    fn soon(&mut self) {
        for live in self.live.values_mut() {
            live.wait = Duration::from_secs(1);
            live.due = Instant::now();
        }
    }

    fn peer(&mut self, peer: PeerEvent) {
        match peer {
            PeerEvent::Ready => {
                // Nothing is stored on the way: ask again what is not answered
                for live in self.live.values_mut() {
                    live.ask = Instant::now();
                    live.ask_wait = ASK_AGAIN;
                }
                self.soon();
            }
            PeerEvent::Gone { to } => {
                for target in &mut self.targets {
                    if target.device.as_deref() == Some(&to) && target.cert.is_none() {
                        // Perhaps another ID now: ask everyone again
                        target.device = None;
                        self.live.entry(target.node.clone()).or_default().ask =
                            Instant::now() + ASK_AGAIN;
                    }
                }
            }
            PeerEvent::Message { from, data } => {
                if let Some(signal) = Signal::read(&data) {
                    self.signal(from, signal);
                }
            }
        }
    }

    fn signal(&mut self, from: String, signal: Signal) {
        let node = match &signal {
            Signal::Pending { node }
            | Signal::Approved { node, .. }
            | Signal::Denied { node }
            | Signal::Removed { node } => node.clone(),
            // A PC is not controlled yet
            Signal::Request { .. } => return,
        };
        let Some(target) = self.targets.iter_mut().find(|t| t.node == node) else {
            return;
        };
        let before = target.clone();
        let effect = answered(target, &from, signal);
        let changed = *target != before;
        match effect {
            Some(Effect::Connect) => self.live.entry(node).or_default().due = Instant::now(),
            Some(Effect::Drop) => {
                self.drop_live(&node);
                self.tell_removed(from, node);
            }
            None => {}
        }
        // The same answer comes to every request: nothing to write then
        if changed {
            self.save();
        }
    }

    fn connect_due(&mut self, events: &mpsc::UnboundedSender<ConnEvent>) {
        let now = Instant::now();
        let due: Vec<(Target, Vec<u8>)> = self
            .targets
            .iter()
            .filter(|t| !t.refused)
            .filter_map(|t| Some((t.clone(), BASE64.decode(t.cert.as_ref()?).ok()?)))
            .filter(|(target, _)| {
                self.live
                    .get(&target.node)
                    .is_none_or(|live| live.conn.is_none() && live.due <= now)
            })
            .collect();
        if due.is_empty() {
            return;
        }
        let Some(me) = self.identity() else {
            return;
        };
        for (target, theirs) in due {
            self.serial += 1;
            let serial = self.serial;
            let node = target.node.clone();
            let reach = reach(
                self.tunnel.clone(),
                self.link.clone(),
                target,
                BASE64.encode(&me.cert),
            );
            let (events, id) = (events.clone(), node.clone());
            let conn = target::connect(reach, me.clone(), theirs, move |event| {
                let _ = events.send((id.clone(), serial, event));
            });
            let live = self.live.entry(node).or_default();
            live.conn = Some(conn);
            live.serial = serial;
        }
    }

    fn connection(&mut self, node: &str, serial: u64, event: target::Event) {
        let active = self.active.as_deref() == Some(node);
        let Some(live) = self.live.get_mut(node).filter(|l| l.serial == serial) else {
            return;
        };
        match event {
            target::Event::Connected => {
                crate::diag::info("share", "connected to a target");
                live.connected = true;
                live.wait = Duration::from_secs(1);
            }
            target::Event::State(state) => {
                live.state = Some(state);
                if active && state != TargetState::Ok {
                    self.take_back();
                }
            }
            target::Event::Back => {
                if active {
                    if let Some(conn) = &live.conn {
                        conn.set_active(false);
                    }
                    if let Some((_, capture)) = &self.capture {
                        capture.release();
                    }
                    self.active = None;
                }
            }
            target::Event::Unapproved => {
                if let Some(target) = self.targets.iter_mut().find(|t| t.node == node) {
                    target.refuse();
                }
                self.drop_live(node);
                self.save();
            }
            target::Event::Closed(why) => {
                crate::diag::info_change("share", &format!("a target is not connected: {why}"));
                live.conn = None;
                live.connected = false;
                live.state = None;
                live.due = Instant::now() + live.wait;
                live.wait = (live.wait * 2).min(LONGEST_WAIT);
                if active {
                    self.take_back();
                }
            }
        }
    }

    /// Sends the requests which are due, to the device if it is known, else to every connected one: each looks
    /// whether the node asked is its own.
    fn ask_due(&mut self) {
        if !self.link.takes_peer() {
            return;
        }
        let now = Instant::now();
        let due: Vec<Target> = self
            .targets
            .iter()
            .filter(|t| t.cert.is_none() && !t.refused)
            .filter(|t| self.live.get(&t.node).is_none_or(|live| live.ask <= now))
            .cloned()
            .collect();
        if due.is_empty() {
            return;
        }
        let Some(me) = self.identity() else {
            return;
        };
        for target in due {
            let live = self.live.entry(target.node.clone()).or_default();
            live.ask = now + live.ask_wait;
            live.ask_wait = (live.ask_wait * 2).min(LONGEST_WAIT);
            let (tunnel, link) = (self.tunnel.clone(), self.link.clone());
            let cert = BASE64.encode(&me.cert);
            tauri::async_runtime::spawn(async move {
                if let Err(why) = ask(&tunnel, &link, target, cert).await {
                    crate::diag::info_change("share", &format!("the request was not sent: {why}"));
                }
            });
        }
    }

    /// This PC's key, made at the first use.
    fn identity(&mut self) -> Option<tls::Identity> {
        let mut saved = store::share();
        let made = tls::Identity::of(&mut saved).and_then(|(identity, new)| {
            if new {
                store::set_share(&saved)?;
            }
            Ok(identity)
        });
        made.map_err(|e| crate::diag::warn("share", &e)).ok()
    }

    fn save(&self) {
        let mut saved = store::share();
        let targets = serde_json::to_value(&self.targets).unwrap_or(Value::Array(Vec::new()));
        saved.insert("targets".into(), targets);
        if let Err(e) = store::set_share(&saved) {
            crate::diag::warn("share", &e);
        }
    }

    /// The edges which lead to a device that can be controlled now.
    fn open_sides(&self) -> Vec<Side> {
        let mut sides: Vec<Side> = self
            .targets
            .iter()
            .filter(|t| self.status_of(t) == TargetStatus::Connected)
            .map(|t| t.side)
            .collect();
        sides.sort();
        sides
    }

    /// Runs the capture while some device is connected, and tells it the edges.
    fn follow_capture(&mut self, events: &mpsc::UnboundedSender<Captured>) {
        let wanted = self.open_sides();
        let any = self.live.values().any(|live| live.connected);
        if !any {
            self.capture = None;
            self.watched.clear();
            self.error.clear();
            return;
        }
        if self.capture.is_none() {
            if self.capture_after > Instant::now() {
                return;
            }
            self.serial += 1;
            let serial = self.serial;
            let (own, mut said) = mpsc::unbounded_channel();
            match Capture::start(own) {
                Ok(capture) => {
                    let events = events.clone();
                    tauri::async_runtime::spawn(async move {
                        while let Some(event) = said.recv().await {
                            let _ = events.send((serial, event));
                        }
                    });
                    self.capture = Some((serial, capture));
                    self.watched.clear();
                }
                Err(e) => {
                    self.capture_failed(e);
                    return;
                }
            }
        }
        if self.watched != wanted {
            if let Some((_, capture)) = &self.capture {
                capture.watch(&wanted);
                self.watched = wanted;
            }
        }
    }

    fn capture_failed(&mut self, why: String) {
        crate::diag::warn("share", &format!("the capture ended: {why}"));
        self.error = "マウスとキーボードの共有を開始できません".into();
        self.capture_after = Instant::now() + ASK_AGAIN;
    }

    fn captured(&mut self, event: capture::Event) {
        match event {
            capture::Event::Ready => self.error.clear(),
            capture::Event::Enter(side, ratio) => {
                let node = self
                    .targets
                    .iter()
                    .find(|t| t.side == side && self.status_of(t) == TargetStatus::Connected)
                    .map(|t| t.node.clone());
                let conn = node
                    .as_ref()
                    .and_then(|node| self.live.get(node))
                    .and_then(|live| live.conn.as_ref());
                match conn {
                    Some(conn) => {
                        conn.set_active(true);
                        // Names the way back in the target's notification
                        if cfg!(windows) {
                            conn.send("os windows".into());
                        }
                        let at = ratio.map(|r| format!(" {r:.3}")).unwrap_or_default();
                        conn.send(format!("enter {}{at}", side.opposite().name()));
                        self.active = node;
                    }
                    None => {
                        if let Some((_, capture)) = &self.capture {
                            capture.release();
                        }
                    }
                }
            }
            capture::Event::Input(line) => {
                let conn = self
                    .active
                    .as_ref()
                    .and_then(|node| self.live.get(node))
                    .and_then(|live| live.conn.as_ref());
                if let Some(conn) = conn {
                    conn.send(line);
                }
            }
            capture::Event::Leave => {
                // The capture let go by itself: nothing to release
                if let Some(node) = self.active.take() {
                    if let Some(conn) = self.live.get(&node).and_then(|live| live.conn.as_ref()) {
                        conn.send("leave".into());
                        conn.set_active(false);
                    }
                }
            }
            capture::Event::Closed(why) => {
                self.capture = None;
                self.watched.clear();
                self.take_back();
                self.capture_failed(why);
            }
        }
    }

    fn status_of(&self, target: &Target) -> TargetStatus {
        if target.refused {
            return TargetStatus::Refused;
        }
        if target.cert.is_none() {
            return TargetStatus::Waiting;
        }
        match self.live.get(&target.node) {
            Some(live) if live.connected => match live.state {
                Some(TargetState::Ok) => TargetStatus::Connected,
                Some(TargetState::Shizuku) => TargetStatus::Shizuku,
                Some(TargetState::Screen) => TargetStatus::Screen,
                None => TargetStatus::Offline,
            },
            _ => TargetStatus::Offline,
        }
    }

    fn publish(&mut self) {
        let now = Status {
            targets: self
                .targets
                .iter()
                .map(|t| Row {
                    node: t.node.clone(),
                    side: t.side,
                    name: t.name.clone(),
                    state: self.status_of(t),
                })
                .collect(),
            error: self.error.clone(),
            approve: false,
        };
        if let Ok(mut status) = self.status.lock() {
            *status = now;
        }
    }
}

const GONE: &str = "相手が tailnet にありません";

/// Where to connect to `target` now. A target which approved another node of this PC is asked again first: it
/// lets the same certificate in without a question.
async fn reach(
    tunnel: Tunnel,
    link: ServerLink,
    target: Target,
    cert: String,
) -> Result<(IpAddr, Route), String> {
    let net = devices::tailnet(&tunnel, Some(&target.node)).await?;
    let found = net.devices.iter().find(|node| node.id == target.node);
    let ip = found.ok_or(GONE)?.ip;
    if target.as_node.as_ref() != Some(&net.me) {
        if let Some(device) = &target.device {
            let request = Signal::Request {
                node: net.me,
                to: target.node,
                cert,
                add: target.add,
            };
            let _ = link.send_peer(device, &request.data());
        }
    }
    let route = tunnel.route().borrow().clone();
    Ok((ip, route))
}

/// Sends the request for `target`.
async fn ask(
    tunnel: &Tunnel,
    link: &ServerLink,
    target: Target,
    cert: String,
) -> Result<(), String> {
    let net = devices::tailnet(tunnel, Some(&target.node)).await?;
    if !net.devices.iter().any(|node| node.id == target.node) {
        return Err(GONE.into());
    }
    let data = Signal::Request {
        node: net.me,
        to: target.node,
        cert,
        add: target.add,
    }
    .data();
    let devices = match target.device {
        Some(device) => vec![device],
        None => connected_devices(&link.get_json("me").await?, link.device()),
    };
    for device in devices {
        link.send_peer(&device, &data)?;
    }
    Ok(())
}

fn new_add() -> String {
    let mut bytes = [0u8; 8];
    // A random value which failed to come is zeros: the target then only stays quiet about a refusal
    let _ = getrandom::fill(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The IDs of the other connected devices in what `GET /pinohub/api/me` answers.
fn connected_devices(me: &Value, own: &str) -> Vec<String> {
    me.get("devices")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|device| device.get("connected") == Some(&Value::Bool(true)))
        .filter_map(|device| device.get("id")?.as_str())
        .filter(|id| *id != own)
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_request_goes_to_the_other_connected_devices() {
        let me = serde_json::json!({"devices": [
            {"id": "pc", "connected": true},
            {"id": "phone", "connected": true},
            {"id": "old", "connected": false},
        ]});
        assert_eq!(connected_devices(&me, "pc"), ["phone"]);
        assert!(connected_devices(&serde_json::json!({}), "pc").is_empty());
    }

    fn waiting() -> Target {
        serde_json::from_value(
            serde_json::json!({"node": "n1", "side": "right", "name": "pixel", "add": "0f"}),
        )
        .unwrap()
    }

    fn approved(cert: &str, peer: &str) -> Signal {
        Signal::Approved {
            node: "n1".into(),
            cert: BASE64.encode(cert),
            peer: peer.into(),
        }
    }

    #[test]
    fn a_pinned_certificate_is_not_replaced() {
        let mut target = waiting();
        assert_eq!(
            answered(&mut target, "phone", approved("theirs", "pc1")),
            Some(Effect::Connect)
        );
        let pinned = target.clone();
        assert_eq!(
            answered(&mut target, "other", approved("another", "pc1")),
            None
        );
        let denied = Signal::Denied { node: "n1".into() };
        assert_eq!(answered(&mut target, "other", denied), None);
        assert_eq!(target, pinned);
        // The same target, asked from another node of this PC
        assert_eq!(
            answered(&mut target, "phone", approved("theirs", "pc2")),
            Some(Effect::Connect)
        );
        assert_eq!(target.as_node.as_deref(), Some("pc2"));
    }

    #[test]
    fn an_approval_is_taken_back_by_its_device_only() {
        let mut target = waiting();
        answered(&mut target, "phone", approved("theirs", "pc1"));
        let removed = || Signal::Removed { node: "n1".into() };
        assert_eq!(answered(&mut target, "other", removed()), None);
        assert!(!target.refused);
        assert_eq!(
            answered(&mut target, "phone", removed()),
            Some(Effect::Drop)
        );
        assert!(target.refused && target.cert.is_none());
        // Nothing but a new addition asks again
        assert_eq!(
            answered(&mut target, "phone", approved("theirs", "pc1")),
            None
        );
        assert!(target.cert.is_none());
    }

    #[test]
    fn only_a_phone_is_controlled() {
        let node = |os: &str| Node {
            id: "n".into(),
            name: "n".into(),
            ip: "100.64.0.2".parse().unwrap(),
            online: true,
            os: os.into(),
        };
        assert!(controllable(&node("android")));
        assert!(!controllable(&node("linux")) && !controllable(&node("windows")));
    }

    #[test]
    fn a_target_is_kept_as_it_was() {
        let list =
            serde_json::json!([{"node": "n1", "side": "right", "name": "pixel", "add": "0f"}]);
        let targets: Vec<Target> = serde_json::from_value(list.clone()).unwrap();
        assert_eq!(targets[0].side, Side::Right);
        assert!(!targets[0].refused && targets[0].cert.is_none());
        let written = serde_json::to_value(&targets).unwrap();
        assert_eq!(written[0]["side"], "right");
        assert!(written[0].get("cert").is_none());
    }
}
