//! Logs tab + status bar + daily log file (doc 01 "Logging", doc 08 "Logs").
//! File: `%LOCALAPPDATA%\BSTweakerReborn\Logs\<yyyy-MM-dd>.txt`, line `<yyyy-MM-dd HH:mm:ss.ffff> <LEVEL> <message>`.

use std::collections::VecDeque;
use std::io::Write;
use std::path::PathBuf;

pub const MAX_LINES: usize = 1000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Info,
    Warn,
    Fatal,
}

impl Level {
    /// NLog `LogLevel.ToString()` as shown in the Logs list.
    pub fn name(self) -> &'static str {
        match self {
            Self::Info => "Info",
            Self::Warn => "Warn",
            Self::Fatal => "Fatal",
        }
    }

    fn tag(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Fatal => "FATAL",
        }
    }
}

pub struct Line {
    /// List text, 6.9.2 `LogExendControl`: `<date>:<Level>:<message>`.
    pub display: String,
    /// Sequence number (selection survives new lines being inserted at the top).
    pub id: u64,
}

#[derive(Default)]
pub struct LogBuf {
    /// Newest first (6.9.2 inserts at index 0).
    pub lines: VecDeque<Line>,
    pub last_info: String,
    next_id: u64,
}

pub fn log_dir() -> PathBuf {
    crate::settings::app_dir().join("Logs")
}

pub fn today_file() -> PathBuf {
    log_dir().join(format!("{}.txt", chrono::Local::now().format("%Y-%m-%d")))
}

impl LogBuf {
    pub fn push(&mut self, level: Level, text: impl Into<String>) {
        let text = text.into();
        let now = chrono::Local::now();
        let _ = std::fs::create_dir_all(log_dir()).and_then(|_| {
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(today_file())?;
            // NLog `${longdate}`: 4 fractional digits
            let frac = chrono::Timelike::nanosecond(&now) / 100_000;
            writeln!(f, "{}.{frac:04} {} {}", now.format("%Y-%m-%d %H:%M:%S"), level.tag(), text)
        });
        if level == Level::Info {
            self.last_info = text.clone();
        }
        let display = format!("{}:{}:{}", now.format("%Y-%m-%d %H:%M:%S"), level.name(), text);
        self.next_id += 1;
        self.lines.push_front(Line { display, id: self.next_id });
        self.lines.truncate(MAX_LINES);
    }

    /// 6.9.2 filter: plain substring match on the list text.
    pub fn filtered<'a>(&'a self, filter: &'a str) -> impl Iterator<Item = &'a Line> + 'a {
        self.lines.iter().filter(move |l| filter.is_empty() || l.display.contains(filter))
    }
}
