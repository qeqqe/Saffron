use std::{io::Write, path::Path};

use saffron::executor::{
    database::Database,
    ddl::{render_create_index, render_create_table},
};

use crate::{
    dump,
    format::Mode,
    shell::{Flow, MAX_READ_DEPTH, Shell},
};

pub const COMMANDS: [(&str, &str); 16] = [
    (".bail on|off", "stop a script at its first error"),
    (".checkpoint", "flush every page and empty the WAL"),
    (".dump [TABLE]", "write the database (or one table) as SQL"),
    (".exit", "close the database and exit"),
    (".headers on|off", "print column names in list and csv mode"),
    (".help", "show this message"),
    (".indexes [TABLE]", "list indexes, or the indexes on TABLE"),
    (".mode MODE", "output mode: table, list, csv or line"),
    (".open DIR", "close this database and open the one in DIR"),
    (
        ".output [FILE]",
        "send results to FILE, or back to the screen",
    ),
    (".quit", "close the database and exit"),
    (".read FILE", "run the SQL and dot commands in FILE"),
    (".schema [TABLE]", "show CREATE statements"),
    (".show", "show the current settings"),
    (".tables", "list tables"),
    (".timer on|off", "print how long each statement took"),
];

pub fn names() -> impl Iterator<Item = &'static str> {
    COMMANDS
        .iter()
        .map(|(usage, _)| usage.split_whitespace().next().unwrap_or(usage))
}

pub fn run<O: Write, E: Write>(
    shell: &mut Shell<O, E>,
    line: &str,
    at: Option<(&str, usize)>,
) -> Flow {
    match command(shell, line) {
        Ok(flow) => flow,
        Err(message) => shell.fail(at, &message),
    }
}

fn command<O: Write, E: Write>(shell: &mut Shell<O, E>, line: &str) -> Result<Flow, String> {
    let words = words(line)?;
    let Some((name, args)) = words.split_first() else {
        return Ok(Flow::Continue);
    };
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let only = args.first().copied();
    match (name.as_str(), args.as_slice()) {
        (".quit" | ".exit", []) => return Ok(Flow::Quit),
        (".help", []) => {
            let width = COMMANDS.iter().map(|(u, _)| u.len()).max().unwrap_or(0);
            let out = shell.output();
            for (usage, about) in COMMANDS {
                writeln!(out, "{usage:<width$}  {about}").map_err(|e| e.to_string())?;
            }
        }
        (".tables", []) => with_db(shell, |db, out| {
            for name in db.catalog().table_names() {
                writeln!(out, "{name}").map_err(|e| e.to_string())?;
            }
            Ok(())
        })?,
        (".schema", [] | [_]) => with_db(shell, |db, out| schema(db, only, out))?,
        (".indexes", [] | [_]) => with_db(shell, |db, out| indexes(db, only, out))?,
        (".dump", [] | [_]) => with_db(shell, |db, out| dump::dump(db, only, out))?,
        (".checkpoint", []) => with_db(shell, |db, _| db.checkpoint().map_err(|e| e.to_string()))?,
        (".timer", [value]) => shell.settings.timer = on_off(value)?,
        (".headers", [value]) => shell.settings.headers = on_off(value)?,
        (".bail", [value]) => shell.settings.bail = on_off(value)?,
        (".mode", [value]) => {
            shell.settings.mode = Mode::parse(value).ok_or_else(|| {
                format!(
                    "unknown mode {value}; use one of {}",
                    Mode::NAMES.join(", ")
                )
            })?
        }
        (".show", []) => {
            let on = |b: bool| if b { "on" } else { "off" };
            let settings = shell.settings;
            let dir = shell.dir.display().to_string();
            let output = shell
                .out_file
                .clone()
                .unwrap_or_else(|| "stdout".to_string());
            writeln!(
                shell.output(),
                "database: {dir}\n    mode: {}\n headers: {}\n   timer: {}\n    bail: {}\n  output: {output}",
                settings.mode.name(),
                on(settings.headers),
                on(settings.timer),
                on(settings.bail),
            )
            .map_err(|e| e.to_string())?;
        }
        (".read", [file]) => return read(shell, file),
        (".open", [dir]) => open(shell, dir)?,
        (".output", []) => shell.redirect(None),
        (".output", [file]) => {
            let handle =
                std::fs::File::create(file).map_err(|e| format!("cannot write {file}: {e}"))?;
            shell.redirect(Some((file.to_string(), handle)));
        }
        _ if names().any(|known| known == name) => {
            let usage = COMMANDS
                .iter()
                .filter(|(usage, _)| usage.split_whitespace().next() == Some(name.as_str()))
                .map(|(usage, _)| *usage)
                .collect::<Vec<_>>()
                .join(" or ");
            return Err(format!("usage: {usage}"));
        }
        _ => return Err(format!("unknown command {name}; enter .help for a list")),
    }
    Ok(Flow::Continue)
}

fn with_db<O: Write, E: Write>(
    shell: &mut Shell<O, E>,
    action: impl FnOnce(&mut Database, &mut dyn Write) -> Result<(), String>,
) -> Result<(), String> {
    match shell.parts() {
        (Some(db), out) => {
            let result = action(db, out);
            let _ = out.flush();
            result
        }
        (None, _) => Err("no database is open; use .open DIR".to_string()),
    }
}

fn on_off(value: &str) -> Result<bool, String> {
    match value.to_ascii_lowercase().as_str() {
        "on" | "yes" | "true" | "1" => Ok(true),
        "off" | "no" | "false" | "0" => Ok(false),
        _ => Err(format!("expected on or off, got {value}")),
    }
}

fn schema(db: &Database, only: Option<&str>, out: &mut dyn Write) -> Result<(), String> {
    let catalog = db.catalog();
    let tables = match only {
        Some(name) => vec![catalog.get_table(name).map_err(|e| e.to_string())?],
        None => catalog
            .table_names()
            .into_iter()
            .filter_map(|name| catalog.get_table(name).ok())
            .collect(),
    };
    for table in tables {
        writeln!(out, "{};", render_create_table(table)).map_err(|e| e.to_string())?;
        for index in catalog.indexes_on(&table.name) {
            if !index.is_automatic() {
                writeln!(out, "{};", render_create_index(index, table))
                    .map_err(|e| e.to_string())?;
            }
        }
    }
    Ok(())
}

fn indexes(db: &Database, only: Option<&str>, out: &mut dyn Write) -> Result<(), String> {
    let catalog = db.catalog();
    let tables: Vec<&str> = match only {
        Some(name) => vec![
            catalog
                .get_table(name)
                .map_err(|e| e.to_string())?
                .name
                .as_str(),
        ],
        None => catalog.table_names(),
    };
    for table in tables {
        for index in catalog.indexes_on(table) {
            writeln!(out, "{}", index.name).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn read<O: Write, E: Write>(shell: &mut Shell<O, E>, file: &str) -> Result<Flow, String> {
    if shell.depth >= MAX_READ_DEPTH {
        return Err(format!(".read is nested more than {MAX_READ_DEPTH} deep"));
    }
    let text = std::fs::read_to_string(file).map_err(|e| format!("cannot read {file}: {e}"))?;
    shell.depth += 1;
    let flow = shell.run_script(&text, file);
    shell.depth -= 1;
    Ok(flow)
}

fn open<O: Write, E: Write>(shell: &mut Shell<O, E>, dir: &str) -> Result<(), String> {
    shell.close_db();
    shell.dir = Path::new(dir).to_path_buf();
    let db = Database::open(dir).map_err(|e| format!("cannot open {dir}: {e}"))?;
    shell.db = Some(db);
    Ok(())
}

fn words(line: &str) -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        let mut word = String::new();
        if c == '\'' || c == '"' {
            chars.next();
            loop {
                match chars.next() {
                    Some(q) if q == c => break,
                    Some(other) => word.push(other),
                    None => return Err(format!("unterminated {c} in command")),
                }
            }
        } else {
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                word.push(c);
                chars.next();
            }
        }
        words.push(word);
    }
    Ok(words)
}
