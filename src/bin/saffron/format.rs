use std::fmt::Write as _;

use saffron::{
    executor::result::StatementResult,
    planner::value::{Row, Value},
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Table,
    List,
    Csv,
    Line,
}

impl Mode {
    pub const NAMES: [&'static str; 4] = ["table", "list", "csv", "line"];

    pub fn parse(name: &str) -> Option<Mode> {
        match name.to_ascii_lowercase().as_str() {
            "table" => Some(Mode::Table),
            "list" => Some(Mode::List),
            "csv" => Some(Mode::Csv),
            "line" => Some(Mode::Line),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Mode::Table => "table",
            Mode::List => "list",
            Mode::Csv => "csv",
            Mode::Line => "line",
        }
    }
}

pub fn render(result: &StatementResult, mode: Mode, headers: bool) -> String {
    match (result, mode) {
        (_, Mode::Table) => format!("{result}\n"),
        (StatementResult::Rows { columns, rows }, Mode::List) => {
            delimited(columns, rows, headers, "|", |v| cell(v).to_string())
        }
        (StatementResult::Rows { columns, rows }, Mode::Csv) => {
            delimited(columns, rows, headers, ",", csv_field)
        }
        (StatementResult::Rows { columns, rows }, Mode::Line) => lines(columns, rows),
        _ => String::new(),
    }
}

fn cell(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn csv_field(value: &Value) -> String {
    let text = cell(value);
    if text.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text
    }
}

fn delimited(
    columns: &[String],
    rows: &[Row],
    headers: bool,
    separator: &str,
    field: impl Fn(&Value) -> String,
) -> String {
    let mut out = String::new();
    if headers {
        let names: Vec<String> = columns
            .iter()
            .map(|name| field(&Value::Text(name.clone())))
            .collect();
        out.push_str(&names.join(separator));
        out.push('\n');
    }
    for row in rows {
        let fields: Vec<String> = row.iter().map(&field).collect();
        out.push_str(&fields.join(separator));
        out.push('\n');
    }
    out
}

fn lines(columns: &[String], rows: &[Row]) -> String {
    let width = columns.iter().map(|c| c.chars().count()).max().unwrap_or(0);
    let mut out = String::new();
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        for (name, value) in columns.iter().zip(row) {
            let _ = writeln!(out, "{name:>width$} = {value}");
        }
    }
    out
}
