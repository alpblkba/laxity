//! the screen laxity tui opens with no source on a terminal: five entries, the sources a new session can read, and the captures a replay can play.

use super::*;
use ratatui::widgets::{List, ListState};
use std::fs;

/// the port the firmware sends telemetry to: LAXITY_TELEMETRY_PORT in firmware/stm32u585/Inc/wifi_credentials.h, which tools/laxity wifi writes with this value unless the header already names another.
const TELEMETRY_PORT: u16 = 50505;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    NewSession,
    LoadCapture,
    Audit,
    Help,
    Quit,
}

/// the five entries, each with the line that says what it does. the first letter of each name chooses it.
const ENTRIES: [(Entry, &str, &str); 5] = [
    (
        Entry::NewSession,
        "New session",
        "read a board over serial or UDP, recording under recordings/ as a live source always does",
    ),
    (
        Entry::LoadCapture,
        "Load capture",
        "replay a built-in demo, a recording or a campaign capture, recording nothing",
    ),
    (
        Entry::Audit,
        "Audit",
        "the placement audit of the laxity.toml found from here",
    ),
    (
        Entry::Help,
        "Help",
        "the keys of every screen and the source flags",
    ),
    (Entry::Quit, "Quit", "leave the viewer"),
];

/// which list the home screen is showing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Level {
    Entries,
    Sources,
    Captures,
    Help,
}

/// one row of the capture list.
pub(crate) struct Capture {
    pub(crate) name: String,
    pub(crate) size: String,
    pub(crate) detail: String,
    pub(crate) source: SourceSpec,
}

/// what a key on the home screen asks for.
#[derive(Debug)]
pub(crate) enum Choice {
    Quit,
    Session {
        source: Option<SourceSpec>,
        view: View,
    },
}

pub(crate) struct Home {
    level: Level,
    cursor: usize,
    launch: PathBuf,
    captures: Vec<Capture>,
}

/// the sources a new session can read, with the line that says what each does.
fn new_session() -> [(&'static str, String, SourceSpec); 2] {
    [
        (
            "Serial",
            "auto-detect one ST-LINK, 921600 8N1".to_string(),
            SourceSpec::Serial(None),
        ),
        (
            "UDP",
            format!("listen on 0.0.0.0:{TELEMETRY_PORT}, the port the firmware sends telemetry to"),
            SourceSpec::Udp(TELEMETRY_PORT),
        ),
    ]
}

/// the capture list: the demos, then the recordings under the launch directory, then the campaign captures under the configuration's directory, each group newest first by name.
pub(crate) fn captures(launch: &Path, root: Option<&Path>) -> Vec<Capture> {
    let newest_first = |mut paths: Vec<PathBuf>| {
        paths.sort();
        paths.reverse();
        paths
    };
    // a session log sits beside its recording, so only the .bin files are captures.
    let recordings = newest_first(
        fs::read_dir(launch.join(RECORDINGS))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "bin"))
            .collect(),
    );
    let campaign = newest_first(
        root.and_then(|root| fs::read_dir(root.join("results/raw")).ok())
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path().join("telemetry.bin"))
            .filter(|path| path.is_file())
            .collect(),
    );
    let mut rows: Vec<Capture> = DEMOS
        .iter()
        .map(|(name, bytes)| Capture {
            name: format!("demo {name}"),
            size: format_bytes(bytes.len() as u64),
            detail: String::new(),
            source: SourceSpec::Demo(name, bytes),
        })
        .collect();
    let groups = [(launch, recordings), (root.unwrap_or(launch), campaign)];
    for (base, paths) in groups {
        rows.extend(paths.into_iter().map(|path| {
            let stress = fs::read_to_string(path.with_file_name("stress.txt")).unwrap_or_default();
            let detail: Vec<String> = ["sweep", "campaign"]
                .into_iter()
                .filter_map(|key| {
                    let value = stress
                        .lines()
                        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))?;
                    Some(format!("{key} {value}"))
                })
                .collect();
            Capture {
                name: path
                    .strip_prefix(base)
                    .unwrap_or(&path)
                    .display()
                    .to_string(),
                size: fs::metadata(&path)
                    .map(|meta| format_bytes(meta.len()))
                    .unwrap_or_default(),
                detail: detail.join(" · "),
                source: SourceSpec::File(path),
            }
        }));
    }
    rows
}

/// the options of a session the home screen opens: a live source records the way it does from the command line, and a replay records nothing.
pub(crate) fn session(base: &Options, source: Option<SourceSpec>) -> Options {
    let live = matches!(source, Some(SourceSpec::Udp(_) | SourceSpec::Serial(_)));
    Options {
        record: live.then(|| base.record.clone().unwrap_or_else(next_record_path)),
        source,
        ..base.clone()
    }
}

impl Home {
    pub(crate) fn new(launch: PathBuf, level: Level) -> Self {
        Self {
            level,
            cursor: 0,
            launch,
            captures: Vec::new(),
        }
    }

    /// one key press, and what it asks for when it leaves the home screen.
    pub(crate) fn key(&mut self, code: KeyCode) -> Option<Choice> {
        let rows = match self.level {
            Level::Entries => ENTRIES.len(),
            Level::Sources => new_session().len(),
            Level::Captures => self.captures.len(),
            Level::Help => 0,
        };
        match code {
            KeyCode::Char('q') => return Some(Choice::Quit),
            KeyCode::Esc if self.level != Level::Entries => {
                self.level = Level::Entries;
                self.cursor = 0;
            }
            KeyCode::Up if rows > 0 => self.cursor = (self.cursor + rows - 1) % rows,
            KeyCode::Down if rows > 0 => self.cursor = (self.cursor + 1) % rows,
            KeyCode::Enter => return self.choose(self.cursor),
            KeyCode::Char(letter) if self.level == Level::Entries => {
                let index = ENTRIES
                    .iter()
                    .position(|(_, name, _)| name.starts_with(letter.to_ascii_uppercase()))?;
                return self.choose(index);
            }
            _ => {}
        }
        None
    }

    /// the row at `index` of the list showing, which either opens the next list or leaves the home screen.
    fn choose(&mut self, index: usize) -> Option<Choice> {
        let session = |source, view| Some(Choice::Session { source, view });
        let level = match self.level {
            Level::Entries => match ENTRIES.get(index)?.0 {
                Entry::NewSession => Level::Sources,
                Entry::LoadCapture => {
                    // listed when chosen rather than when the home screen opens, so a recording a session has just made is on the list.
                    let config = laxity_core::application::discover(&self.launch).ok();
                    self.captures =
                        captures(&self.launch, config.as_deref().and_then(Path::parent));
                    Level::Captures
                }
                Entry::Audit => return session(None, View::Audit),
                Entry::Help => Level::Help,
                Entry::Quit => return Some(Choice::Quit),
            },
            Level::Sources => {
                let (_, _, source) = new_session().into_iter().nth(index)?;
                return session(Some(source), View::Telemetry);
            }
            Level::Captures => {
                let source = self.captures.get(index)?.source.clone();
                return session(Some(source), View::Telemetry);
            }
            Level::Help => return None,
        };
        self.level = level;
        self.cursor = 0;
        None
    }

    pub(crate) fn draw(&self, frame: &mut Frame) {
        let areas =
            Layout::vertical([Constraint::Min(3), Constraint::Length(3)]).split(frame.area());
        let block = |title: &'static str| {
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(BORDER))
                .title(title)
        };
        let (title, rows): (&str, Vec<String>) = match self.level {
            Level::Entries => (
                " laxity ",
                ENTRIES
                    .iter()
                    .map(|(_, name, what)| format!("{name:<14}{what}"))
                    .collect(),
            ),
            Level::Sources => (
                " new session ",
                new_session()
                    .iter()
                    .map(|(name, what, _)| format!("{name:<14}{what}"))
                    .collect(),
            ),
            Level::Captures => (
                " load capture ",
                self.captures
                    .iter()
                    .map(|row| format!("{:<58} {:>10}   {}", row.name, row.size, row.detail))
                    .collect(),
            ),
            Level::Help => (
                " help ",
                format!(
                    "keys on the home screen:\n{HOME_KEYS}\n\nkeys in a session:\n  m                next view: telemetry, memory, audit\n  esc              back to the home screen when it opened the session, otherwise quit\n  q, ctrl-c        quit\n\nkeys in the memory view:\n  up, down         select a logical memory region\n  tab              change the metric\n\nkeys in the audit view:\n  up, down         select an object\n  tab              switch between the overlaps and what the object would cost in each region\n  p                show or hide the provenance of each overlap\n\nsources:\n{SOURCE_FLAGS}\n\nfor the commands, run laxity --help"
                )
                .lines()
                .map(str::to_string)
                .collect(),
            ),
        };
        if self.level == Level::Help {
            let text: Vec<Line> = rows.into_iter().map(Line::from).collect();
            frame.render_widget(
                Paragraph::new(text)
                    .style(Style::default().fg(FG))
                    .block(block(title)),
                areas[0],
            );
        } else {
            let list = List::new(rows)
                .style(Style::default().fg(FG))
                .highlight_symbol("> ")
                .highlight_style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD))
                .block(block(title));
            let mut state = ListState::default().with_selected(Some(self.cursor));
            frame.render_stateful_widget(list, areas[0], &mut state);
        }
        let keys = match self.level {
            Level::Entries => "up, down and enter choose   ·   n, l, a, h or q chooses directly",
            Level::Help => "esc back   ·   q quit",
            _ => "up, down and enter choose   ·   esc back   ·   q quit",
        };
        frame.render_widget(
            Paragraph::new(keys)
                .style(Style::default().fg(DIM))
                .alignment(Alignment::Center)
                .block(block(" keys ")),
            areas[1],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{temp_path, test_app, test_options};

    #[test]
    fn the_load_list_puts_the_demos_first_and_the_rest_newest_first_by_name() {
        let launch = temp_path("home-launch");
        let root = temp_path("home-root");
        for path in [
            launch.join("recordings/telemetry-100.bin"),
            launch.join("recordings/telemetry-200.bin"),
            launch.join("recordings/telemetry-200.log"),
            root.join("results/raw/20260101T000000Z-first/telemetry.bin"),
            root.join("results/raw/20260202T000000Z-second/telemetry.bin"),
        ] {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"lx").unwrap();
        }
        fs::write(
            root.join("results/raw/20260101T000000Z-first/stress.txt"),
            "campaign=cell-campaign\nsweep=bw\n",
        )
        .unwrap();
        let rows = captures(&launch, Some(&root));
        fs::remove_dir_all(&launch).unwrap();
        fs::remove_dir_all(&root).unwrap();

        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        let demos: Vec<String> = DEMOS
            .iter()
            .map(|(name, _)| format!("demo {name}"))
            .collect();
        assert_eq!(names[..DEMOS.len()], demos);
        assert_eq!(
            names[DEMOS.len()..],
            [
                "recordings/telemetry-200.bin",
                "recordings/telemetry-100.bin",
                "results/raw/20260202T000000Z-second/telemetry.bin",
                "results/raw/20260101T000000Z-first/telemetry.bin",
            ]
        );
        assert_eq!(
            rows.last().unwrap().detail,
            "sweep bw · campaign cell-campaign"
        );
    }

    #[test]
    fn choosing_a_demo_replays_it_without_recording() {
        let mut home = Home::new(temp_path("home-demo"), Level::Entries);
        assert!(home.key(KeyCode::Char('l')).is_none());
        let Some(Choice::Session { source, view }) = home.key(KeyCode::Enter) else {
            panic!("enter on the first capture opened no session");
        };
        assert!(matches!(source, Some(SourceSpec::Demo(name, _)) if name == DEMOS[0].0));
        assert_eq!(view, View::Telemetry);
        // a --record on the command line is for live sessions, and a replay the home screen opens still writes nothing.
        let base = test_options(SourceSpec::Udp(0), Some(PathBuf::from("kept.bin")));
        let options = session(&base, source);
        assert!(options.record.is_none());
        let app = test_app(&options);
        assert!(app.source.is_file());
        assert!(app.record_path.is_none());
    }
}
