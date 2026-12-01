use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

use saffron::executor::database::Database;
use saffron::executor::error::DbResult;

use crate::commands;
use crate::format::{self, Mode};
use crate::split::{self, Status};

pub const MAX_READ_DEPTH: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Continue,
    Stop,
    Quit,
}

#[derive(Debug, Copy, Clone)]
pub struct Settings {
    pub mode: Mode,
    pub headers: bool,
    pub timer: bool,
    pub bail: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: Mode::Table,
            headers: true,
            timer: false,
            bail: false,
        }
    }
}

pub struct Shell<O: Write, E: Write> {
    pub db: Option<Database>,
    pub dir: PathBuf,
    pub settings: Settings,
    pub out: O,
    pub err: E,
    pub failed: bool,
    pub out_file: Option<String>,
    redirect: Option<File>,
    pub(crate) depth: usize,
}

impl<O: Write, E: Write> Shell<O, E> {
    pub fn open(dir: &Path, settings: Settings, out: O, err: E) -> DbResult<Self> {
        let db = Database::open(dir)?;
        Ok(Self {
            db: Some(db),
            dir: dir.to_path_buf(),
            settings,
            out,
            err,
            failed: false,
            out_file: None,
            redirect: None,
            depth: 0,
        })
    }

    pub fn output(&mut self) -> &mut dyn Write {
        match self.redirect.as_mut() {
            Some(file) => file,
            None => &mut self.out,
        }
    }

    pub fn parts(&mut self) -> (Option<&mut Database>, &mut dyn Write) {
        let out: &mut dyn Write = match self.redirect.as_mut() {
            Some(file) => file,
            None => &mut self.out,
        };
        (self.db.as_mut(), out)
    }

    pub fn redirect(&mut self, target: Option<(String, File)>) {
        let _ = self.output().flush();
        match target {
            Some((name, file)) => {
                self.out_file = Some(name);
                self.redirect = Some(file);
            }
            None => {
                self.out_file = None;
                self.redirect = None;
            }
        }
    }

    pub fn in_transaction(&self) -> bool {
        self.db.as_ref().is_some_and(Database::in_transaction)
    }

    pub fn run_script(&mut self, text: &str, source: &str) -> Flow {
        let mut buffer = String::new();
        let mut buffer_line = 0;
        for (number, line) in text.lines().enumerate() {
            let number = number + 1;
            if buffer.trim().is_empty() {
                buffer.clear();
                if line.trim_start().starts_with('.') {
                    let flow = commands::run(self, line.trim(), Some((source, number)));
                    if flow != Flow::Continue {
                        return flow;
                    }
                    continue;
                }
                buffer_line = number;
            }
            buffer.push_str(line);
            buffer.push('\n');
            if split::status(&buffer) == Status::Complete {
                let flow = self.run_sql(&buffer, Some((source, buffer_line)));
                buffer.clear();
                if flow != Flow::Continue {
                    return flow;
                }
            }
        }
        if split::status(&buffer) == Status::Empty {
            return Flow::Continue;
        }
        self.run_sql(&buffer, Some((source, buffer_line)))
    }

    pub fn run_sql(&mut self, text: &str, origin: Option<(&str, usize)>) -> Flow {
        let chunks = match split::split(text) {
            Ok(chunks) => chunks,
            Err(e) => {
                let line = origin.map(|(source, first)| (source, first + e.line - 1));
                return self.fail(line, &e.message);
            }
        };
        for chunk in chunks {
            let line = origin.map(|(source, first)| (source, first + chunk.line - 1));
            let Some(db) = self.db.as_mut() else {
                return self.fail(line, "no database is open; use .open DIR");
            };
            let started = Instant::now();
            let result = db.execute(&chunk.sql);
            let elapsed = started.elapsed();
            match result {
                Ok(result) => {
                    let text = format::render(&result, self.settings.mode, self.settings.headers);
                    let _ = self.output().write_all(text.as_bytes());
                }
                Err(e) => {
                    let flow = self.fail(line, &e.to_string());
                    if flow != Flow::Continue {
                        return flow;
                    }
                }
            }
            if self.settings.timer {
                let ms = elapsed.as_secs_f64() * 1000.0;
                let _ = writeln!(self.output(), "Time: {ms:.3} ms");
            }
        }
        let _ = self.output().flush();
        Flow::Continue
    }

    pub fn fail(&mut self, line: Option<(&str, usize)>, message: &str) -> Flow {
        self.failed = true;
        let _ = self.output().flush();
        let _ = match line {
            Some((source, line)) => writeln!(self.err, "Error: {source}:{line}: {message}"),
            None => writeln!(self.err, "Error: {message}"),
        };
        if self.settings.bail {
            Flow::Stop
        } else {
            Flow::Continue
        }
    }

    pub fn close_db(&mut self) {
        let Some(db) = self.db.take() else {
            return;
        };
        if db.in_transaction() {
            let _ = writeln!(self.err, "Warning: rolling back the open transaction");
        }
        if let Err(e) = db.close() {
            self.failed = true;
            let _ = writeln!(self.err, "Error: closing {}: {e}", self.dir.display());
        }
    }

    pub fn finish(mut self) -> bool {
        self.close_db();
        self.redirect(None);
        let _ = self.out.flush();
        !self.failed
    }
}
