#![doc = "the laxity telemetry viewer, as a library so that one binary can own it and its own binary can stay a shim."]

mod audit;
mod experiment;
mod measurement;
mod model;
mod profile;
mod scene;
mod wire;

// re-exported so that this crate's own telemetry:: paths keep resolving after the parser moved out.
pub use laxity_telemetry::telemetry;

mod capture;
mod cli;
mod draw;
mod format;
mod home;

pub use cli::{check_cli, opens_home, run_cli};

use capture::*;
use cli::*;
use format::*;
use home::{Choice, Home, Level};

use std::{
    collections::{BTreeMap, VecDeque},
    fs::{File, OpenOptions},
    io::{self, IsTerminal, Read, Write},
    net::{SocketAddr, UdpSocket},
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    layout::{Alignment, Constraint, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Borders, Cell, Paragraph, Row, Table, Wrap},
    DefaultTerminal, Frame,
};
use serialport::{DataBits, FlowControl, Parity, SerialPort, StopBits};
use tachyonfx::{fx, EffectManager, Interpolation};

use laxity_telemetry::find_serial_port;

use audit::AuditModel;
use experiment::{
    Activity, ExperimentState, MemoryRegionState, Mode, Penalty, PlacementStats, Relation,
};
use measurement::{MeasurementStore, SAMPLE_LIMIT};
use model::{Device, DeviceState, MemoryRegionId, Placement};
use scene::{
    transition_effects, EffectKind, EffectTarget, MemorySceneModel, RegionScene, SemanticEffect,
    ViewMetric,
};
use telemetry::{LxEvent, ParseDelta, Stats, TelemetryState};
use wire::WireAdapter;

const FG: Color = Color::Rgb(220, 223, 228);
const DIM: Color = Color::Rgb(138, 145, 158);
const FAINT: Color = Color::Rgb(88, 94, 106);
const ACCENT: Color = Color::Rgb(233, 105, 168);
const ACCENT_ALT: Color = Color::Rgb(97, 214, 214);
const SUCCESS: Color = Color::Rgb(126, 209, 131);
const WARNING: Color = Color::Rgb(232, 183, 96);
const DANGER: Color = Color::Rgb(233, 106, 106);
const BORDER: Color = Color::Rgb(72, 78, 92);

const READ_SIZE: usize = 65_536;
const MAX_READS_PER_TICK: usize = 64;
const MAX_LOG_LINES: usize = 256;
const REPLAY_BYTES_PER_TICK: usize = 320;
const DISPLAY_HOLD: Duration = Duration::from_millis(450);
const WIDE_MIN_WIDTH: u16 = 110;
const WIDE_MIN_HEIGHT: u16 = 34;
const PROFILE_SEPARATOR: &str = " · profile ";
const SIMULATED_SEPARATOR: &str = " · ";
const SIMULATED_LABEL: &str = "SIMULATED";
const SIMULATED_RECORD_SEPARATOR: &str = " · ";
const RECORD_SEPARATOR: &str = "   ·   record ";

/// the simulator streams the viewer carries, written by build/laxity-sim/laxity-sim --scenario NAME --seed 1 and compared with a fresh run by tools/laxity-sim/test.sh.
const DEMOS: [(&str, &[u8]); 3] = [
    ("baseline", include_bytes!("../demo/baseline.bin")),
    (
        "same-region-contention",
        include_bytes!("../demo/same-region-contention.bin"),
    ),
    (
        "cross-region-contention",
        include_bytes!("../demo/cross-region-contention.bin"),
    ),
];

enum Input {
    Udp {
        socket: UdpSocket,
        port: u16,
        peer: Option<SocketAddr>,
    },
    Serial {
        port: Box<dyn SerialPort>,
        path: PathBuf,
    },
    /// a capture or a built-in demo, read at the same pace either way.
    File {
        file: Box<dyn Read>,
        label: String,
        done: bool,
    },
    /// nothing to read, which is what --screen draws an empty state from.
    Idle,
    Broken {
        label: String,
        error: String,
    },
}

enum ReadResult {
    Bytes(usize),
    Empty,
    Eof,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Health {
    Waiting,
    Live,
    ReplayRunning,
    TextOnly,
    Rejecting,
    Stale,
    ReplayDone,
    ReplayInvalid,
    RecordError,
    SourceError,
}

struct RateMeter {
    window_started: Instant,
    window_bytes: u64,
    bytes_per_second: f64,
}

struct LogBuffer {
    lines: VecDeque<String>,
    partial: String,
    /// the session log beside the recording, and the instant its line prefixes count from.
    file: Option<(File, Instant)>,
}

struct App {
    source: Input,
    telemetry: TelemetryState,
    adapter: WireAdapter,
    device: DeviceState,
    measurements: MeasurementStore,
    logs: LogBuffer,
    recorder: Option<File>,
    record_path: Option<PathBuf>,
    record_label: String,
    record_error: Option<String>,
    last_byte: Option<Instant>,
    last_frame: Option<Instant>,
    last_reject: Option<Instant>,
    total_bytes: u64,
    rate: RateMeter,
    source_finished: bool,
    should_quit: bool,
    effects: EffectManager<&'static str>,
    header_area: Rect,
    memory_area: Rect,
    last_health: Option<Health>,
    display_state: Option<ExperimentState>,
    display_revision: u64,
    last_display_update: Option<Instant>,
    view: View,
    metric: ViewMetric,
    selected_region: usize,
    semantic_effects: Vec<SemanticEffect>,
    region_areas: BTreeMap<MemoryRegionId, Rect>,
    memory_scene_key: Option<(u64, Option<u64>, ViewMetric, Option<MemoryRegionId>)>,
    memory_scene: Option<MemorySceneModel>,
    /// the audit, its cursor, and which of the two lower panes is showing. nothing when the inputs were not given or the audit refused, and the screen then says which.
    audit: Option<AuditModel>,
    audit_error: Option<String>,
    selected_object: usize,
    audit_provenance: bool,
    audit_what_if: bool,
    /// whether the home screen opened this session, and whether esc asked to go back to it.
    from_home: bool,
    back_home: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    Telemetry,
    Memory,
    Audit,
}

impl Input {
    fn open(spec: Option<&SourceSpec>) -> Self {
        let Some(spec) = spec else {
            return Self::Idle;
        };
        match spec {
            SourceSpec::Udp(port) => match UdpSocket::bind(("0.0.0.0", *port)) {
                Ok(socket) => match socket.set_nonblocking(true) {
                    Ok(()) => Self::Udp {
                        socket,
                        port: *port,
                        peer: None,
                    },
                    Err(error) => Self::broken(format!("udp 0.0.0.0:{port}"), error),
                },
                Err(error) => Self::broken(format!("udp 0.0.0.0:{port}"), error),
            },
            SourceSpec::Serial(path) => {
                let path = match path.clone().map(Ok).unwrap_or_else(find_serial_port) {
                    Ok(path) => path,
                    Err(error) => {
                        return Self::Broken {
                            label: "serial auto · 921600 8N1".to_string(),
                            error,
                        }
                    }
                };
                let label = format!("serial {} · 921600 8N1", path.display());
                match serialport::new(path.to_string_lossy(), 921_600)
                    .data_bits(DataBits::Eight)
                    .parity(Parity::None)
                    .stop_bits(StopBits::One)
                    .flow_control(FlowControl::None)
                    .timeout(Duration::from_millis(2))
                    .open()
                {
                    Ok(port) => Self::Serial { port, path },
                    Err(error) => Self::Broken {
                        label,
                        error: error.to_string(),
                    },
                }
            }
            SourceSpec::File(path) => match File::open(path) {
                Ok(file) => Self::File {
                    file: Box::new(file),
                    label: format!("file {}", path.display()),
                    done: false,
                },
                Err(error) => Self::broken(format!("file {}", path.display()), error),
            },
            SourceSpec::Demo(name, bytes) => Self::File {
                file: Box::new(*bytes),
                label: format!("demo {name}"),
                done: false,
            },
        }
    }

    fn broken(label: String, error: io::Error) -> Self {
        Self::Broken {
            label,
            error: error.to_string(),
        }
    }

    fn read(&mut self, buffer: &mut [u8]) -> io::Result<ReadResult> {
        match self {
            Self::Udp { socket, peer, .. } => match socket.recv_from(buffer) {
                Ok((0, _)) => Ok(ReadResult::Empty),
                Ok((count, address)) => {
                    *peer = Some(address);
                    Ok(ReadResult::Bytes(count))
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(ReadResult::Empty),
                Err(error) => Err(error),
            },
            Self::Serial { port, .. } => match port.read(buffer) {
                Ok(0) => Ok(ReadResult::Empty),
                Ok(count) => Ok(ReadResult::Bytes(count)),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) =>
                {
                    Ok(ReadResult::Empty)
                }
                Err(error) => Err(error),
            },
            Self::File { file, done, .. } => {
                if *done {
                    return Ok(ReadResult::Empty);
                }
                match file.read(buffer)? {
                    0 => {
                        *done = true;
                        Ok(ReadResult::Eof)
                    }
                    count => Ok(ReadResult::Bytes(count)),
                }
            }
            Self::Idle | Self::Broken { .. } => Ok(ReadResult::Empty),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Udp { port, peer, .. } => match peer {
                Some(peer) => format!("udp 0.0.0.0:{port} · peer {peer}"),
                None => format!("udp 0.0.0.0:{port} · peer waiting"),
            },
            Self::Serial { path, .. } => {
                format!("serial {} · 921600 8N1", path.display())
            }
            Self::File { label, .. } => label.clone(),
            Self::Idle => "no source".to_string(),
            Self::Broken { label, .. } => label.clone(),
        }
    }

    fn concise_label(&self) -> String {
        match self {
            Self::Udp { port, .. } => format!("udp 0.0.0.0:{port}"),
            Self::Serial { path, .. } => format!("serial {}", path.display()),
            Self::File { label, .. } => label.clone(),
            Self::Idle => "no source".to_string(),
            Self::Broken { label, .. } => label.clone(),
        }
    }

    fn error(&self) -> Option<&str> {
        match self {
            Self::Broken { error, .. } => Some(error),
            _ => None,
        }
    }

    fn is_file(&self) -> bool {
        matches!(self, Self::File { .. })
    }

    fn fail(&mut self, error: io::Error) {
        let label = self.label();
        *self = Self::Broken {
            label,
            error: error.to_string(),
        };
    }
}

impl RateMeter {
    fn new(now: Instant) -> Self {
        Self {
            window_started: now,
            window_bytes: 0,
            bytes_per_second: 0.0,
        }
    }

    fn add(&mut self, bytes: usize) {
        self.window_bytes += bytes as u64;
    }

    fn update(&mut self, now: Instant) {
        let elapsed = now.duration_since(self.window_started);
        if elapsed >= Duration::from_millis(500) {
            self.bytes_per_second = self.window_bytes as f64 / elapsed.as_secs_f64();
            self.window_started = now;
            self.window_bytes = 0;
        }
    }
}

impl LogBuffer {
    fn new() -> Self {
        let mut out = Self {
            lines: VecDeque::new(),
            partial: String::new(),
            file: None,
        };
        out.push_line("waiting for source bytes".to_string());
        out
    }

    fn push_bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            match *byte {
                b'\n' => self.commit_partial(),
                b'\r' => {}
                b'\t' => self.partial.push(' '),
                0x20..=0x7e => self.partial.push(*byte as char),
                _ => self.partial.push('·'),
            }

            if self.partial.chars().count() >= 240 {
                self.commit_partial();
            }
        }
    }

    /// open the session log beside a recording and write its first line.
    fn open(&mut self, record: &Path, source: &str) {
        let path = record.with_extension("log");
        // a recording that already ends in .log would be overwritten by its own log, so it gets none.
        if path == record {
            self.push_line(format!(
                "no session log, since {} ends in .log",
                record.display()
            ));
            return;
        }
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(parent);
        }
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let first = format!(
            "source {source}, recording {}, started at unix time {}.{:03} UTC\n",
            record.display(),
            started.as_secs(),
            started.subsec_millis()
        );
        // create_new for the same reason the recorder uses it: a session never writes over an earlier one.
        let opened = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| file.write_all(first.as_bytes()).map(|()| file));
        match opened {
            Ok(file) => self.file = Some((file, Instant::now())),
            Err(error) => self.push_line(format!("session log {} failed: {error}", path.display())),
        }
    }

    /// one line into the session log alone, when there is one. a File is not buffered, so each line reaches the operating system as it is written and a crash keeps every line before it.
    fn write(&mut self, line: &str) {
        let Some((file, started)) = self.file.as_mut() else {
            return;
        };
        let stamped = format!("{:.3} {line}\n", started.elapsed().as_secs_f64());
        if let Err(error) = file.write_all(stamped.as_bytes()) {
            self.file = None;
            self.lines
                .push_back(format!("session log write failed: {error}"));
        }
    }

    fn push_line(&mut self, line: String) {
        self.write(&line);
        self.lines.push_back(line);
        while self.lines.len() > MAX_LOG_LINES {
            self.lines.pop_front();
        }
    }

    fn commit_partial(&mut self) {
        if !self.partial.is_empty() {
            let line = std::mem::take(&mut self.partial);
            self.push_line(line);
        }
    }

    fn visible(&self, height: usize) -> Vec<String> {
        let mut all: Vec<_> = self.lines.iter().cloned().collect();
        if !self.partial.is_empty() {
            all.push(self.partial.clone());
        }
        let start = all.len().saturating_sub(height);
        all.drain(..start);
        all
    }
}

impl App {
    fn with_device(options: &Options, device: Device) -> Self {
        let now = Instant::now();
        let source = Input::open(options.source.as_ref());
        let mut logs = LogBuffer::new();
        // a session that records keeps a log beside the recording, opened before anything can fail so that the failure is in it.
        if let Some(record) = options.record.as_deref() {
            logs.open(record, &source.concise_label());
        }
        if let Some(error) = source.error() {
            logs.push_line(format!("source open failed: {error}"));
        }

        let record_label = match options.record.as_deref() {
            Some(path) => path.display().to_string(),
            None => "replay only".to_string(),
        };

        let (audit, audit_error) =
            load_audit(options, &std::env::current_dir().unwrap_or_default());

        Self {
            source,
            telemetry: TelemetryState::default(),
            adapter: WireAdapter::default(),
            device: DeviceState::new(device),
            measurements: MeasurementStore::default(),
            logs,
            recorder: None,
            record_path: options.record.clone(),
            record_label,
            record_error: None,
            last_byte: None,
            last_frame: None,
            last_reject: None,
            total_bytes: 0,
            rate: RateMeter::new(now),
            source_finished: false,
            should_quit: false,
            effects: EffectManager::default(),
            header_area: Rect::default(),
            memory_area: Rect::default(),
            last_health: None,
            display_state: None,
            display_revision: 0,
            last_display_update: None,
            view: View::Telemetry,
            metric: ViewMetric::P50,
            audit,
            audit_error,
            selected_object: 0,
            audit_provenance: false,
            audit_what_if: false,
            from_home: false,
            back_home: false,
            selected_region: 0,
            semantic_effects: Vec::new(),
            region_areas: BTreeMap::new(),
            memory_scene_key: None,
            memory_scene: None,
        }
    }

    fn poll_source(&mut self) {
        if self.source_finished || self.source.error().is_some() {
            return;
        }

        let pace_replay = self.source.is_file();
        let mut buffer = [0u8; READ_SIZE];
        for _ in 0..MAX_READS_PER_TICK {
            let read_size = if pace_replay {
                REPLAY_BYTES_PER_TICK
            } else {
                READ_SIZE
            };
            match self.source.read(&mut buffer[..read_size]) {
                Ok(ReadResult::Bytes(count)) => {
                    self.ingest(&buffer[..count]);
                    if pace_replay {
                        break;
                    }
                }
                Ok(ReadResult::Empty) => break,
                Ok(ReadResult::Eof) => {
                    let delta = self.telemetry.finish();
                    let now = Instant::now();
                    self.accept_delta(delta, now);
                    self.update_display_record(now, true);
                    self.source_finished = true;
                    self.logs.push_line("replay complete".to_string());
                    break;
                }
                Err(error) => {
                    let message = error.to_string();
                    self.logs
                        .push_line(format!("source read failed: {message}"));
                    self.source.fail(error);
                    break;
                }
            }
        }
    }

    fn ingest(&mut self, bytes: &[u8]) {
        let now = Instant::now();
        self.open_recorder();
        if let Some(recorder) = self.recorder.as_mut() {
            if let Err(error) = recorder.write_all(bytes) {
                let message = error.to_string();
                self.record_error = Some(message.clone());
                self.recorder = None;
                self.logs
                    .push_line(format!("recorder write failed: {message}"));
            }
        }

        self.total_bytes += bytes.len() as u64;
        self.rate.add(bytes.len());
        self.last_byte = Some(now);
        let delta = self.telemetry.feed(bytes);
        self.accept_delta(delta, now);
    }

    fn update_display_record(&mut self, now: Instant, force: bool) {
        let Some(latest) = self.measurements.latest().cloned() else {
            return;
        };
        if self
            .display_state
            .as_ref()
            .map(|state| state.measurement.sequence)
            == Some(latest.sequence)
            && self.display_revision == self.device.topology_revision
        {
            return;
        }
        let ready = self
            .last_display_update
            .is_none_or(|last| now.duration_since(last) >= DISPLAY_HOLD);
        if force || ready {
            let next = ExperimentState::from_model(&self.device, &self.measurements, latest);
            self.semantic_effects
                .extend(transition_effects(self.display_state.as_ref(), &next));
            self.display_state = Some(next);
            self.display_revision = self.device.topology_revision;
            self.last_display_update = Some(now);
        }
    }

    fn open_recorder(&mut self) {
        if self.recorder.is_some() || self.record_error.is_some() {
            return;
        }
        let Some(path) = self.record_path.as_deref() else {
            return;
        };

        // the default path is inside recordings/, which a fresh clone does not have, and an open that fails on it would lose the session.
        if let Some(parent) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            let _ = std::fs::create_dir_all(parent);
        }
        match OpenOptions::new().write(true).create_new(true).open(path) {
            Ok(file) => self.recorder = Some(file),
            Err(error) => {
                let message = error.to_string();
                self.record_error = Some(message.clone());
                self.logs
                    .push_line(format!("recorder open failed: {message}"));
            }
        }
    }

    fn finish_recording(&mut self) -> io::Result<()> {
        // into the log file alone, so that a screen drawn after a replay does not show it.
        self.logs.write(&format!(
            "session ended after {} bytes and {} frames",
            self.total_bytes, self.telemetry.stats.accepted_frames
        ));
        if let Some(recorder) = self.recorder.as_mut() {
            recorder.flush()?;
        }
        match self.record_error.as_deref() {
            Some(error) => Err(io::Error::other(format!("recording failed: {error}"))),
            None => Ok(()),
        }
    }

    fn accept_delta(&mut self, delta: ParseDelta, now: Instant) {
        if delta.valid_frames > 0 {
            self.last_frame = Some(now);
        }
        if delta.rejected_candidates > 0 {
            self.last_reject = Some(now);
            self.semantic_effects.push(SemanticEffect {
                target: EffectTarget::TransportHeader,
                kind: EffectKind::Warning,
            });
        }
        for event in delta.events {
            match event {
                LxEvent::Header(header) => {
                    if self.adapter.apply_header(&mut self.device, header) {
                        self.measurements
                            .begin_revision(self.device.topology_revision);
                        self.display_state = None;
                    }
                }
                LxEvent::Record(record) => {
                    let measurement = self.adapter.adapt_record(&self.device, record);
                    self.measurements.observe(measurement);
                }
            }
        }
        self.logs.push_bytes(&delta.ascii);
    }

    fn health(&self, now: Instant) -> Health {
        if self.source.error().is_some() {
            return Health::SourceError;
        }
        if self.record_error.is_some() {
            return Health::RecordError;
        }
        if self.source_finished {
            return if self.telemetry.stats.accepted_frames > 0 {
                Health::ReplayDone
            } else {
                Health::ReplayInvalid
            };
        }
        let Some(last_byte) = self.last_byte else {
            return Health::Waiting;
        };
        if now.duration_since(last_byte) > Duration::from_secs(2) {
            return Health::Stale;
        }
        if self
            .last_frame
            .is_some_and(|last| now.duration_since(last) <= Duration::from_secs(2))
        {
            return if self.source.is_file() {
                Health::ReplayRunning
            } else {
                Health::Live
            };
        }
        if self
            .last_reject
            .is_some_and(|last| now.duration_since(last) <= Duration::from_secs(2))
        {
            Health::Rejecting
        } else {
            Health::TextOnly
        }
    }

    fn prepare_health_effect(&mut self, now: Instant) {
        let health = self.health(now);
        if self.last_health == Some(health) || self.header_area.is_empty() {
            return;
        }
        if self.last_health.is_some()
            || matches!(
                health,
                Health::Live
                    | Health::ReplayRunning
                    | Health::Rejecting
                    | Health::ReplayInvalid
                    | Health::RecordError
                    | Health::SourceError
            )
        {
            let kind = match health {
                Health::SourceError | Health::RecordError | Health::ReplayInvalid => {
                    EffectKind::SourceError
                }
                Health::Rejecting | Health::Stale | Health::TextOnly => EffectKind::Warning,
                _ => EffectKind::Arrival,
            };
            self.semantic_effects.push(SemanticEffect {
                target: EffectTarget::TransportHeader,
                kind,
            });
        }
        self.last_health = Some(health);
    }

    fn prepare_semantic_effects(&mut self) {
        for request in std::mem::take(&mut self.semantic_effects) {
            let area = match &request.target {
                EffectTarget::TransportHeader => self.header_area,
                EffectTarget::MemoryRegion(region_id) => self
                    .region_areas
                    .get(region_id)
                    .copied()
                    .unwrap_or(self.memory_area),
                EffectTarget::Placement(placement_id) => self
                    .device
                    .placements
                    .get(placement_id)
                    .and_then(|placement| placement.region_id.as_ref())
                    .and_then(|region_id| self.region_areas.get(region_id))
                    .copied()
                    .unwrap_or(self.memory_area),
                EffectTarget::RequesterPath(_, region_id) => region_id
                    .as_ref()
                    .and_then(|region_id| self.region_areas.get(region_id))
                    .copied()
                    .unwrap_or(self.memory_area),
            };
            if area.is_empty() {
                continue;
            }
            let (color, duration) = match request.kind {
                EffectKind::Arrival => (ACCENT_ALT, 100),
                EffectKind::RelationChange => (WARNING, 220),
                EffectKind::Warning => (DANGER, 180),
                EffectKind::SourceError => (DANGER, 240),
            };
            self.effects.add_effect(
                fx::fade_from_fg(color, (duration, Interpolation::SineOut)).with_area(area),
            );
        }
    }

    /// one key press in a session.
    fn key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            // esc in a session the home screen opened goes back to it, and in a session a source flag opened it quits as it always did.
            KeyCode::Esc => {
                self.should_quit = true;
                self.back_home = self.from_home;
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.should_quit = true
            }
            KeyCode::Char('m') => {
                self.view = match self.view {
                    View::Telemetry => View::Memory,
                    View::Memory => View::Audit,
                    View::Audit => View::Telemetry,
                }
            }
            KeyCode::Tab if self.view == View::Memory => {
                self.metric = self.metric.next();
            }
            // Tab cycles what the view is showing, which in the memory view is the metric and here is the lower pane.
            KeyCode::Tab if self.view == View::Audit => {
                self.audit_what_if = !self.audit_what_if;
            }
            KeyCode::Char('p') if self.view == View::Audit => {
                self.audit_provenance = !self.audit_provenance;
            }
            KeyCode::Up if self.view == View::Audit => {
                self.select_object(-1);
            }
            KeyCode::Down if self.view == View::Audit => {
                self.select_object(1);
            }
            KeyCode::Up if self.view == View::Memory => {
                let count = self.device.device.memory_regions.len();
                if count > 0 {
                    self.selected_region = (self.selected_region + count - 1) % count;
                }
            }
            KeyCode::Down if self.view == View::Memory => {
                let count = self.device.device.memory_regions.len();
                if count > 0 {
                    self.selected_region = (self.selected_region + 1) % count;
                }
            }
            _ => {}
        }
    }

    /// move the cursor over the object list, wrapping the way the memory view's region cursor does.
    fn select_object(&mut self, step: isize) {
        let count = self
            .audit
            .as_ref()
            .map(|model| model.objects.len())
            .unwrap_or(0);
        if count == 0 {
            return;
        }
        let next = self.selected_object as isize + step;
        self.selected_object = next.rem_euclid(count as isize) as usize;
    }
}

fn observed_clock(adapter: &WireAdapter) -> Option<u32> {
    adapter
        .metadata()
        .map(|metadata| metadata.cyccnt_hz)
        .filter(|clock| *clock != 0)
}

impl Health {
    fn label(self) -> &'static str {
        match self {
            Self::Waiting => "waiting for bytes",
            Self::Live => "stream live",
            Self::ReplayRunning => "replay running",
            Self::TextOnly => "bytes received · no valid frame",
            Self::Rejecting => "frames arriving · validation failing",
            Self::Stale => "source stale",
            Self::ReplayDone => "replay complete",
            Self::ReplayInvalid => "replay complete · no valid frame",
            Self::RecordError => "recording failed · stream continues",
            Self::SourceError => "source error",
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Live | Self::ReplayRunning | Self::ReplayDone => SUCCESS,
            Self::Waiting | Self::TextOnly | Self::Stale => WARNING,
            Self::Rejecting | Self::ReplayInvalid | Self::RecordError | Self::SourceError => DANGER,
        }
    }
}

/// build the audit screen's model, or the reason there is none.
///
/// it needs three files the telemetry stream does not carry: the objects, the platform profile as TOML because laxity-core parses its own, and the characterisation for what a region costs. with neither --elf nor --characterisation they are what laxity audit finds from the laxity.toml at or above `here`, and with both they are the flags. a missing one is reported on the screen rather than refused at startup, since the viewer's job is the telemetry and the audit is a second screen.
fn load_audit(options: &Options, here: &Path) -> (Option<AuditModel>, Option<String>) {
    let load = |path: &std::path::Path| {
        std::fs::read_to_string(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))
    };
    let (elf, characterisation) =
        match (options.elf.as_deref(), options.characterisation.as_deref()) {
            // the same discovery and the same computation laxity audit runs, so a clone that cannot build the firmware audits the committed table here as it does there. the lines laxity audit prints about what it found are not printed, since they would land under the screen, and the header names the source instead.
            (None, None) => {
                let built = laxity_audit::discover(here).and_then(|found| {
                    let inputs = found.inputs;
                    let source = match inputs.table {
                        true => laxity_audit::Objects::Table(&inputs.source),
                        false => laxity_audit::Objects::Elf(&inputs.source),
                    };
                    let profile =
                        laxity_core::profile::Profile::from_toml(&load(&inputs.profile)?)?;
                    let characterisation =
                        laxity_core::characterisation::Characterisation::from_toml(&load(
                            &inputs.characterisation,
                        )?)?;
                    AuditModel::load(
                        source,
                        &profile,
                        &characterisation,
                        inputs.config.as_deref(),
                    )
                });
                return match built {
                    Ok(model) => (Some(model), None),
                    Err(error) => (None, Some(error)),
                };
            }
            (Some(elf), Some(characterisation)) => (elf, characterisation),
            _ => return (None, None),
        };
    let Some(profile_path) = options.profile.as_deref() else {
        return (
            None,
            Some("the audit needs --profile as well, because laxity-core reads the platform profile as TOML".to_string()),
        );
    };
    let built = load(profile_path)
        .and_then(|text| laxity_core::profile::Profile::from_toml(&text))
        .and_then(|profile| {
            load(characterisation)
                .and_then(|text| laxity_core::characterisation::Characterisation::from_toml(&text))
                .and_then(|characterisation| {
                    let app = options
                        .app_config
                        .as_deref()
                        .map(|path| path.display().to_string());
                    AuditModel::load(
                        laxity_audit::Objects::Elf(elf),
                        &profile,
                        &characterisation,
                        app.as_deref(),
                    )
                })
        });
    match built {
        Ok(model) => (Some(model), None),
        Err(error) => (None, Some(error)),
    }
}

fn run(options: Options) -> Result<(), String> {
    let device = match options.profile.as_deref() {
        Some(path) => profile::load_profile(path)
            .map_err(|error| format!("cannot load device profile {}: {error}", path.display()))?,
        None => profile::stm32u585()
            .map_err(|error| format!("invalid built-in STM32U585 profile: {error}"))?,
    };
    if options.screen.is_some() {
        print!("{}", screen(&options, device)?);
        return Ok(());
    }
    if options.headless {
        return run_headless(&options, device);
    }
    // parse_args leaves the source empty only for --screen, answered above, and for the home screen.
    if options.source.is_none() {
        return ratatui::run(|terminal| run_home(terminal, &options, device))
            .map_err(|error| error.to_string());
    }
    ratatui::run(|terminal| run_tui(terminal, &options, device, None).map(|_| ()))
        .map_err(|error| error.to_string())
}

/// one session, which returns whether esc asked to go back to the home screen that opened it, given as the view to start on.
fn run_tui(
    terminal: &mut DefaultTerminal,
    options: &Options,
    device: Device,
    from_home: Option<View>,
) -> io::Result<bool> {
    let mut app = App::with_device(options, device);
    if let Some(view) = from_home {
        app.view = view;
        app.from_home = true;
    }
    let started = Instant::now();
    let mut last_draw = Instant::now();

    while !app.should_quit {
        if options
            .duration
            .is_some_and(|duration| started.elapsed() >= duration)
        {
            break;
        }
        app.poll_source();
        let now = Instant::now();
        app.update_display_record(now, false);
        app.rate.update(now);
        app.prepare_health_effect(now);
        app.prepare_semantic_effects();
        let elapsed = now.duration_since(last_draw);
        last_draw = now;
        terminal.draw(|frame| app.draw(frame, elapsed, now))?;

        if event::poll(Duration::from_millis(33))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    app.key(key);
                }
            }
        }
    }

    app.finish_recording()?;
    Ok(app.back_home)
}

/// the home screen and the sessions it opens, until q, ctrl-c or the Quit entry.
fn run_home(terminal: &mut DefaultTerminal, options: &Options, device: Device) -> io::Result<()> {
    let mut home = Home::new(std::env::current_dir().unwrap_or_default(), Level::Entries);
    loop {
        terminal.draw(|frame| home.draw(frame))?;
        if !event::poll(Duration::from_millis(33))? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Ok(());
        }
        match home.key(key.code) {
            None => {}
            Some(Choice::Quit) => return Ok(()),
            Some(Choice::Session { source, view }) => {
                let session = home::session(options, source);
                if !run_tui(terminal, &session, device.clone(), Some(view))? {
                    return Ok(());
                }
            }
        }
    }
}

/// one frame of one view, drawn by the code the terminal runs into a buffer of the given size and returned as one line per row with trailing spaces trimmed.
fn render((width, height): (u16, u16), draw: impl FnOnce(&mut Frame)) -> String {
    let mut terminal = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, height))
        .expect("a test backend cannot fail to open");
    let frame = terminal
        .draw(draw)
        .expect("a test backend cannot fail to draw");
    frame
        .buffer
        .content()
        .chunks(usize::from(width))
        .map(|row| {
            let line: String = row.iter().map(|cell| cell.symbol()).collect();
            format!("{}\n", line.trim_end())
        })
        .collect()
}

/// one frame of the screen --screen names, as text, after reading a capture or a demo to its end.
fn screen(options: &Options, device: Device) -> Result<String, String> {
    let view = match options.screen {
        Some(Screen::View(view)) => view,
        // the home screen and its help read no source and no audit, so neither is opened for them.
        Some(Screen::Home | Screen::Help) | None => {
            let level = match options.screen {
                Some(Screen::Help) => Level::Help,
                _ => Level::Entries,
            };
            let home = Home::new(std::env::current_dir().unwrap_or_default(), level);
            return Ok(render(options.size, |frame| home.draw(frame)));
        }
    };
    let mut app = App::with_device(options, device);
    if let Some(error) = app.source.error() {
        return Err(format!("source open failed: {error}"));
    }
    while options.source.is_some() && !app.source_finished {
        app.poll_source();
        if let Some(error) = app.source.error() {
            return Err(format!("source read failed: {error}"));
        }
    }
    app.finish_recording().map_err(|error| error.to_string())?;
    // the time of the last record stands in for the wall clock, so the ages on the status line read the same on every run. no effect is prepared, so no fade is drawn into the frame.
    let now = app
        .last_frame
        .or(app.last_byte)
        .unwrap_or_else(Instant::now);
    app.view = view;
    Ok(render(options.size, |frame| {
        app.draw(frame, Duration::ZERO, now)
    }))
}

fn run_headless(options: &Options, device: Device) -> Result<(), String> {
    let live = matches!(
        options.source,
        Some(SourceSpec::Udp(_) | SourceSpec::Serial(_))
    );
    if live && options.duration.is_none() {
        return Err("live --headless requires --duration".to_string());
    }

    let mut app = App::with_device(options, device);
    let started = Instant::now();
    if let Some(error) = app.source.error() {
        return Err(format!("source open failed: {error}"));
    }
    loop {
        app.poll_source();
        if let Some(error) = app.source.error() {
            return Err(format!("source read failed: {error}"));
        }
        if app.source_finished
            || options
                .duration
                .is_some_and(|duration| started.elapsed() >= duration)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }

    app.finish_recording().map_err(|error| error.to_string())?;

    print!("{}", headless_summary(&app.telemetry.stats));
    if app.telemetry.latest_header.is_none() {
        return Err("no valid header frame".to_string());
    }
    Ok(())
}

fn headless_summary(stats: &Stats) -> String {
    format!(
        "accepted_frames={}\nbatch_frames={}\ncrc_rejections={}\ndropped={}\nfalse_sync={}\nframes={}\ngaps={}\nheader_frames={}\nrecords={}\nrecords_before_header={}\nskipped_bytes={}\nwrapped={}\n",
        stats.accepted_frames,
        stats.batch_frames,
        stats.crc_rejections,
        stats.dropped,
        stats.false_sync,
        stats.frames,
        stats.gaps,
        stats.header_frames,
        stats.records,
        stats.records_before_header,
        stats.skipped_bytes,
        stats.wrapped,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{backend::TestBackend, buffer::Buffer, Terminal};
    use std::{env, fs};
    use telemetry::{
        LxHeader, LxPlacement, LxRecord, Metadata, PLACEMENT_ALT_ADDR, PLACEMENT_CONTROL,
    };

    pub(crate) fn temp_path(label: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        env::temp_dir().join(format!("laxity-tui-{label}-{}-{nonce}", std::process::id()))
    }

    pub(crate) fn test_record(
        seq: u32,
        placement_id: u8,
        aggressor_idx: u16,
        exec_cyc: u32,
    ) -> LxRecord {
        LxRecord {
            seq,
            release_cyc: 0,
            exec_cyc,
            cpu_cyc: 0,
            stall_cyc: 0,
            model_id: 0,
            placement_id,
            flags: 0,
            aggressor_idx,
            audio_halves: 0,
            aggr_progress: seq,
        }
    }

    pub(crate) fn test_options(source: SourceSpec, record: Option<PathBuf>) -> Options {
        Options {
            source: Some(source),
            record,
            profile: None,
            elf: None,
            characterisation: None,
            app_config: None,
            headless: false,
            duration: None,
            screen: None,
            size: SCREEN_SIZE,
        }
    }

    pub(crate) fn test_app(options: &Options) -> App {
        App::with_device(options, profile::stm32u585().unwrap())
    }

    pub(crate) fn install_placements(app: &mut App, placements: Vec<LxPlacement>) {
        let changed = app.adapter.apply_header(
            &mut app.device,
            LxHeader {
                metadata: Metadata {
                    version: 2,
                    clock_hz: 160_000_000,
                    cyccnt_hz: 159_999_900,
                    n_placements: placements.len() as u8,
                    record_size: 32,
                    ..Metadata::default()
                },
                placements,
            },
        );
        assert!(changed);
        app.measurements
            .begin_revision(app.device.topology_revision);
    }

    pub(crate) fn install_origin(app: &mut App, simulated: bool) {
        app.adapter.apply_header(
            &mut app.device,
            LxHeader {
                metadata: Metadata {
                    version: 2,
                    simulated,
                    record_size: 32,
                    ..Metadata::default()
                },
                placements: Vec::new(),
            },
        );
    }

    pub(crate) fn raw_placement(id: u8, flags: u8, name: &str, address: u32) -> LxPlacement {
        LxPlacement {
            id,
            flags,
            name: name.to_string(),
            rel_cost: 1000,
            arena_addr: address,
            arena_size: 2944,
        }
    }

    pub(crate) fn observe_record(app: &mut App, record: LxRecord) -> model::Measurement {
        let measurement = app.adapter.adapt_record(&app.device, record);
        app.measurements.observe(measurement.clone());
        measurement
    }

    pub(crate) fn assert_centered(buffer: &Buffer, area: Rect, needle: &str) {
        let inner_width = area.width.saturating_sub(2) as usize;
        for y in area.y + 1..area.bottom().saturating_sub(1) {
            let row: String = (area.x + 1..area.right().saturating_sub(1))
                .filter_map(|x| buffer.cell((x, y)))
                .map(|cell| cell.symbol())
                .collect();
            if let Some(left) = row.find(needle) {
                let right = inner_width.saturating_sub(left + needle.len());
                assert!(left.abs_diff(right) <= 1, "not centered: {needle:?}");
                return;
            }
        }
        panic!("missing centered text: {needle:?}");
    }

    pub(crate) fn audit_model_fixture() -> audit::AuditModel {
        audit::AuditModel {
            source: "ELF build/target/laxity-u585.elf".to_string(),
            window_cycles: 320_320,
            objects: vec![
                audit::Object {
                    name: "arena".to_string(),
                    bytes: 348_160,
                    regions: "sram1,sram2,sram3".to_string(),
                    run_time: false,
                    overlaps: vec![audit::Overlap {
                        endpoint: "gpdma1.data".to_string(),
                        region: "sram3".to_string(),
                        coefficient: "0.138..0.163".to_string(),
                        xacts: "25626".to_string(),
                        estimate: "+3536..+4177".to_string(),
                        basis: "mean",
                        provenance: Some(
                            "arena-or-stack-2026-09-16, note.md, image 1d8018d5, 2026-09-16, 36 captures"
                                .to_string(),
                        ),
                    }],
                },
                audit::Object {
                    name: "runtime.state".to_string(),
                    bytes: 88,
                    regions: "sram3".to_string(),
                    run_time: false,
                    overlaps: Vec::new(),
                },
            ],
            total_low: 6816.0,
            unpriced: 1,
            candidates: vec![
                vec![
                    audit::WhatIf {
                        region: "sram1".to_string(),
                        verdict: "no requester in this region, nothing to load".to_string(),
                        terms: Vec::new(),
                    },
                    audit::WhatIf {
                        region: "sram3".to_string(),
                        verdict: "+3741 cyc, 1 of 1 endpoint priced".to_string(),
                        terms: Vec::new(),
                    },
                ],
                Vec::new(),
            ],
        }
    }

    pub(crate) fn audit_app() -> App {
        let mut app = test_app(&test_options(SourceSpec::Udp(50505), None));
        app.view = View::Audit;
        app.audit = Some(audit_model_fixture());
        app
    }

    pub(crate) fn audit_screen(app: &mut App) -> String {
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let now = Instant::now();
        terminal
            .draw(|frame| app.draw(frame, Duration::ZERO, now))
            .unwrap()
            .buffer
            .content()
            .iter()
            .map(|cell| cell.symbol())
            .collect()
    }

    pub(crate) fn populated_app() -> App {
        let options = test_options(SourceSpec::File(PathBuf::from("/missing")), None);
        let mut app = test_app(&options);
        install_placements(
            &mut app,
            vec![
                raw_placement(1, 0, "SRAM1", 0x2000_2000),
                raw_placement(2, 0, "SRAM2", 0x2003_0000),
                raw_placement(3, 0, "SRAM3", 0x2004_0000),
                raw_placement(5, PLACEMENT_CONTROL, "SRAM1c", 0x2000_2000),
                raw_placement(6, PLACEMENT_ALT_ADDR, "SRAM2b", 0x2003_9000),
            ],
        );
        for (seq, region, cycles) in [(1, 1, 320_898), (2, 2, 320_901), (3, 3, 320_899)] {
            observe_record(&mut app, test_record(seq, region, 0, cycles));
        }
        let mut current = None;
        for (seq, region, cycles) in [(10, 1, 338_414), (11, 2, 321_414), (12, 3, 321_535)] {
            let measurement = observe_record(&mut app, test_record(seq, region, 0x0001, cycles));
            if seq == 10 {
                current = Some(measurement);
            }
        }
        app.display_state = Some(ExperimentState::from_model(
            &app.device,
            &app.measurements,
            current.unwrap(),
        ));
        app.display_revision = app.device.topology_revision;
        app
    }

    /// a laxity.toml copied into a directory of its own, naming the committed table, profile and characterisation by absolute path, with the ELF it declares not a file there, which is the state of a clone that cannot build the firmware.
    fn clone_without_firmware(slug: &str) -> PathBuf {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let declared = std::fs::read_to_string(root.join("laxity.toml")).unwrap();
        let table = "object_table = \"profiles/stm32u585.objects.toml\"";
        assert_eq!(declared.matches(table).count(), 1);
        let dir = temp_path(slug);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("laxity.toml"),
            declared.replacen(
                table,
                &format!(
                    "object_table = \"{0}/profiles/stm32u585.objects.toml\"\nprofile = \"{0}/profiles/stm32u585.toml\"\ncharacterisation = \"{0}/profiles/stm32u585.characterisation.toml\"",
                    root.display()
                ),
                1,
            ),
        )
        .unwrap();
        dir
    }

    #[test]
    fn with_no_audit_flags_the_audit_is_discovered_from_the_object_table() {
        let dir = clone_without_firmware("audit-discovered");
        let (model, error) = load_audit(&test_options(SourceSpec::Udp(0), None), &dir);
        std::fs::remove_dir_all(&dir).unwrap();
        let model = model.unwrap_or_else(|| panic!("no audit model: {error:?}"));
        assert!(
            model.source.starts_with("object table "),
            "{}",
            model.source
        );
        for name in ["arena", "stack"] {
            let object = model
                .objects
                .iter()
                .find(|object| object.name == name)
                .unwrap_or_else(|| panic!("no {name}"));
            assert_eq!(object.regions, "chosen at run time");
        }
    }

    #[test]
    fn explicit_audit_flags_keep_their_meaning_and_win_over_discovery() {
        let mut options = test_options(SourceSpec::Udp(0), None);
        options.elf = Some(PathBuf::from("no-such-firmware.elf"));
        options.characterisation = Some(PathBuf::from("no-such-characterisation.toml"));
        // the crate directory sits under the repository's laxity.toml, so discovery would succeed here if it ran.
        let (model, error) = load_audit(&options, Path::new(env!("CARGO_MANIFEST_DIR")));
        assert!(model.is_none());
        assert_eq!(
            error.as_deref(),
            Some("the audit needs --profile as well, because laxity-core reads the platform profile as TOML")
        );
    }

    #[test]
    fn outside_any_tree_with_a_laxity_toml_the_audit_error_names_what_was_looked_for() {
        let dir = temp_path("audit-nowhere");
        std::fs::create_dir_all(&dir).unwrap();
        let (model, error) = load_audit(&test_options(SourceSpec::Udp(0), None), &dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(model.is_none());
        let error = error.unwrap_or_default();
        assert!(error.contains("no laxity.toml at or above"), "{error}");
        assert!(error.contains(&dir.display().to_string()), "{error}");
    }

    #[test]
    fn esc_goes_back_to_the_home_screen_that_opened_a_session_and_quits_any_other() {
        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let options = test_options(SourceSpec::File(PathBuf::from("/missing")), None);
        let mut flagged = test_app(&options);
        flagged.key(esc);
        assert!(flagged.should_quit && !flagged.back_home);
        let mut opened = test_app(&options);
        opened.from_home = true;
        opened.key(esc);
        assert!(opened.should_quit && opened.back_home);
        // q quits the viewer from either, rather than going back.
        let mut quit = test_app(&options);
        quit.from_home = true;
        quit.key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE));
        assert!(quit.should_quit && !quit.back_home);
    }

    #[test]
    fn two_renderings_of_the_same_input_are_identical() {
        let (name, bytes) = DEMOS[1];
        let mut options = test_options(SourceSpec::Demo(name, bytes), None);
        for view in [View::Telemetry, View::Memory] {
            options.screen = Some(Screen::View(view));
            let first = screen(&options, profile::stm32u585().unwrap()).unwrap();
            let second = screen(&options, profile::stm32u585().unwrap()).unwrap();
            assert_eq!(first, second, "{view:?}");
        }
    }

    /// home and help, telemetry and memory after the same-region-contention demo, and the audit from the committed object table, so that no golden depends on whether a firmware build sits in the tree.
    #[test]
    fn every_screen_matches_its_golden() {
        let (name, bytes) = DEMOS[1];
        let mut options = test_options(SourceSpec::Demo(name, bytes), None);
        let mut screens = Vec::new();
        for (name, which) in [
            ("home", Screen::Home),
            ("help", Screen::Help),
            ("telemetry", Screen::View(View::Telemetry)),
            ("memory", Screen::View(View::Memory)),
        ] {
            options.screen = Some(which);
            screens.push((
                name,
                screen(&options, profile::stm32u585().unwrap()).unwrap(),
            ));
        }
        // cargo runs a crate's unit tests from the crate's directory, and the relative path is what the audit screen's header then shows.
        let root = Path::new("../..");
        let read = |path: &str| fs::read_to_string(root.join(path)).unwrap();
        let profile =
            laxity_core::profile::Profile::from_toml(&read("profiles/stm32u585.toml")).unwrap();
        let characterisation = laxity_core::characterisation::Characterisation::from_toml(&read(
            "profiles/stm32u585.characterisation.toml",
        ))
        .unwrap();
        let mut app = test_app(&options);
        app.audit = Some(
            AuditModel::load(
                laxity_audit::Objects::Table(&root.join("profiles/stm32u585.objects.toml")),
                &profile,
                &characterisation,
                root.join("laxity.toml").to_str(),
            )
            .unwrap(),
        );
        app.audit_error = None;
        app.view = View::Audit;
        screens.push((
            "audit",
            render(SCREEN_SIZE, |frame| {
                app.draw(frame, Duration::ZERO, Instant::now())
            }),
        ));

        let update = env::var("LAXITY_UPDATE_SCREENS").as_deref() == Ok("1");
        for (name, text) in screens {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/screens")
                .join(format!("{name}.txt"));
            if update {
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(&path, &text).unwrap();
                continue;
            }
            let golden = fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            assert_eq!(
                text,
                golden,
                "the {name} screen differs from {}",
                path.display()
            );
        }
        // an update fails on purpose, so that a golden is only ever accepted by a second run that compares it.
        assert!(
            !update,
            "wrote the screen goldens; run again without LAXITY_UPDATE_SCREENS=1 to compare them"
        );
    }

    #[test]
    fn pending_record_becomes_visible_after_the_display_hold() {
        let mut app = populated_app();
        let before = app.display_state.as_ref().unwrap().measurement.sequence;
        let now = Instant::now();
        app.last_display_update = Some(now);
        observe_record(&mut app, test_record(99, 2, 0x0103, 330_000));

        app.update_display_record(now + DISPLAY_HOLD - Duration::from_millis(1), false);
        assert_eq!(
            app.display_state.as_ref().unwrap().measurement.sequence,
            before
        );

        app.update_display_record(now + DISPLAY_HOLD, false);
        assert_eq!(app.display_state.as_ref().unwrap().measurement.sequence, 99);
    }

    #[test]
    fn placement_metadata_change_starts_a_fresh_measurement_revision() {
        let mut app = populated_app();
        let old_revision = app.device.topology_revision;
        let changed = LxHeader {
            metadata: Metadata {
                version: 2,
                n_placements: 1,
                record_size: 32,
                ..Metadata::default()
            },
            placements: vec![raw_placement(2, 0, "moved", 0x2003_1000)],
        };

        app.accept_delta(
            ParseDelta {
                events: vec![LxEvent::Header(changed)],
                valid_frames: 1,
                ..ParseDelta::default()
            },
            Instant::now(),
        );

        assert!(app.device.topology_revision > old_revision);
        assert!(app.measurements.latest().is_none());
        assert!(app.display_state.is_none());
    }

    #[test]
    fn crc_rejection_requests_a_local_transport_warning() {
        let options = test_options(SourceSpec::File(PathBuf::from("/missing")), None);
        let mut app = test_app(&options);

        app.accept_delta(
            ParseDelta {
                rejected_candidates: 1,
                ..ParseDelta::default()
            },
            Instant::now(),
        );

        assert_eq!(
            app.semantic_effects.last(),
            Some(&SemanticEffect {
                target: EffectTarget::TransportHeader,
                kind: EffectKind::Warning,
            })
        );
    }

    #[test]
    fn active_file_source_is_labeled_as_replay() {
        let path = temp_path("replay-health");
        fs::write(&path, b"").unwrap();
        let options = test_options(SourceSpec::File(path.clone()), None);
        let mut app = test_app(&options);
        let now = Instant::now();
        app.last_byte = Some(now);
        app.last_frame = Some(now);

        assert_eq!(app.health(now), Health::ReplayRunning);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn recorder_writes_received_bytes_exactly_once() {
        let path = temp_path("record-exact");
        let options = test_options(
            SourceSpec::File(PathBuf::from("/missing")),
            Some(path.clone()),
        );
        let bytes = b"boot\r\nLX\x02\x01\x00\x00\xff\xff\x00";
        let mut app = test_app(&options);

        app.ingest(bytes);
        app.finish_recording().unwrap();
        drop(app);

        assert_eq!(fs::read(&path).unwrap(), bytes);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn recorder_creates_the_directory_it_records_into() {
        let dir = temp_path("record-dir");
        let path = dir.join("telemetry.bin");
        let options = test_options(
            SourceSpec::File(PathBuf::from("/missing")),
            Some(path.clone()),
        );
        let mut app = test_app(&options);

        app.ingest(b"bytes");
        app.finish_recording().unwrap();
        drop(app);

        assert_eq!(fs::read(&path).unwrap(), b"bytes");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recorder_refuses_to_merge_with_an_existing_capture() {
        let path = temp_path("record-existing");
        fs::write(&path, b"existing capture").unwrap();
        let options = test_options(
            SourceSpec::File(PathBuf::from("/missing")),
            Some(path.clone()),
        );
        let mut app = test_app(&options);

        app.ingest(b"new bytes");

        assert!(app.finish_recording().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"existing capture");
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn headless_summary_exposes_every_parser_counter() {
        let stats = Stats {
            frames: 6,
            accepted_frames: 1,
            header_frames: 8,
            batch_frames: 2,
            records: 9,
            dropped: 4,
            gaps: 7,
            false_sync: 5,
            crc_rejections: 3,
            skipped_bytes: 11,
            records_before_header: 10,
            wrapped: 12,
        };

        assert_eq!(
            headless_summary(&stats),
            "accepted_frames=1\nbatch_frames=2\ncrc_rejections=3\ndropped=4\nfalse_sync=5\nframes=6\ngaps=7\nheader_frames=8\nrecords=9\nrecords_before_header=10\nskipped_bytes=11\nwrapped=12\n"
        );
    }

    #[test]
    fn known_real_capture_keeps_golden_accounting_and_experiment_state() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../results/raw/20260909T175908Z-contention-sweep/telemetry.bin");
        if !path.exists() {
            writeln!(
                io::stderr().lock(),
                "skipping real capture regression; expected {}",
                path.display()
            )
            .unwrap();
            return;
        }
        let bytes = fs::read(&path).unwrap();
        let options = test_options(SourceSpec::File(path), None);
        let mut app = test_app(&options);
        for chunk in bytes.chunks(997) {
            app.ingest(chunk);
        }
        let delta = app.telemetry.finish();
        app.accept_delta(delta, Instant::now());

        assert_eq!(bytes.len(), 1_769_499);
        assert_eq!(app.telemetry.stats.frames, 18_124);
        assert_eq!(app.telemetry.stats.accepted_frames, 18_124);
        assert_eq!(app.telemetry.stats.header_frames, 9_062);
        assert_eq!(app.telemetry.stats.batch_frames, 9_062);
        assert_eq!(app.telemetry.stats.records, 9_062);
        assert_eq!(app.telemetry.stats.skipped_bytes, 65_843);
        assert_eq!(app.telemetry.stats.wrapped, 1);
        assert_eq!(app.telemetry.stats.gaps, 0);
        assert_eq!(app.telemetry.stats.dropped, 0);
        assert_eq!(app.telemetry.stats.false_sync, 0);
        assert_eq!(app.telemetry.stats.crc_rejections, 0);
        assert!(!app.adapter.metadata().unwrap().simulated);

        let latest = app.measurements.latest().cloned().unwrap();
        let experiment = ExperimentState::from_model(&app.device, &app.measurements, latest);
        assert_eq!(experiment.mode, Mode::Contention);
        assert_eq!(experiment.relation, Relation::CrossRegion);
        assert_eq!(
            experiment.inference.as_ref().unwrap().label.as_deref(),
            Some("SRAM2")
        );
        assert_eq!(
            experiment
                .requester_target
                .as_ref()
                .unwrap()
                .label
                .as_deref(),
            Some("SRAM1")
        );
        assert_eq!(experiment.aggressor_index, Some(0));
        assert_eq!(experiment.current.unwrap().p50, 321_414);
        assert_eq!(experiment.baseline.unwrap().p50, 320_901);
        assert_eq!(experiment.penalty.unwrap().cycles, 513);
        assert_eq!(experiment.observed_spread, Some(17_000));
        assert_eq!(
            experiment
                .comparisons
                .iter()
                .find(|stats| stats.observed_best)
                .unwrap()
                .placement
                .label
                .as_deref(),
            Some("SRAM2")
        );
    }

    #[test]
    fn live_headless_mode_requires_a_duration() {
        let options = Options {
            source: Some(SourceSpec::Udp(50505)),
            record: None,
            profile: None,
            elf: None,
            characterisation: None,
            app_config: None,
            headless: true,
            duration: None,
            screen: None,
            size: SCREEN_SIZE,
        };

        assert_eq!(
            run_headless(&options, profile::stm32u585().unwrap()).unwrap_err(),
            "live --headless requires --duration"
        );
    }

    #[test]
    fn udp_adapter_preserves_one_datagram() {
        let socket = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        socket.set_nonblocking(true).unwrap();
        let address = socket.local_addr().unwrap();
        let sender = UdpSocket::bind(("127.0.0.1", 0)).unwrap();
        let bytes = b"status\r\nLX\x02\x01\x00\x00\xff\xff";
        sender.send_to(bytes, address).unwrap();

        let mut input = Input::Udp {
            socket,
            port: address.port(),
            peer: None,
        };
        let mut buffer = [0; 128];
        let mut received = None;
        for _ in 0..100 {
            match input.read(&mut buffer).unwrap() {
                ReadResult::Bytes(count) => {
                    received = Some(count);
                    break;
                }
                ReadResult::Empty => std::thread::sleep(Duration::from_millis(1)),
                ReadResult::Eof => unreachable!(),
            }
        }

        let count = received.expect("loopback datagram did not arrive");
        assert_eq!(&buffer[..count], bytes);
        assert!(matches!(input, Input::Udp { peer: Some(_), .. }));
    }
}
