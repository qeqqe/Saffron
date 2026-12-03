use std::borrow::Cow;
use std::io::{Stderr, Stdout, Write};
use std::path::PathBuf;

use rustyline::completion::{Completer, Pair};
use rustyline::error::ReadlineError;
use rustyline::highlight::Highlighter;
use rustyline::hint::Hinter;
use rustyline::history::DefaultHistory;
use rustyline::validate::{ValidationContext, ValidationResult, Validator};
use rustyline::{Context, Editor, Helper};

use crate::commands;
use crate::shell::{Flow, Shell};
use crate::split::{self, Status};

const KEYWORDS: [&str; 72] = [
    "ADD",
    "ALL",
    "ALTER",
    "AND",
    "AS",
    "ASC",
    "BEGIN",
    "BETWEEN",
    "BOOLEAN",
    "BY",
    "CASE",
    "CAST",
    "CHECK",
    "COLUMN",
    "COMMIT",
    "CONSTRAINT",
    "COUNT",
    "CREATE",
    "CROSS",
    "DEFAULT",
    "DEFFERED",
    "DELETE",
    "DESC",
    "DESCRIBE",
    "DISTINCT",
    "DROP",
    "ELSE",
    "END",
    "EXCEPT",
    "EXCLUSIVE",
    "EXISTS",
    "EXPLAIN",
    "FALSE",
    "FLOAT",
    "FROM",
    "FULL",
    "GROUP",
    "HAVING",
    "IMMEDIATE",
    "IN",
    "INDEX",
    "INNER",
    "INSERT",
    "INTEGER",
    "INTERSECT",
    "INTO",
    "IS",
    "JOIN",
    "KEY",
    "LEFT",
    "LIKE",
    "LIMIT",
    "NOT",
    "NULL",
    "OFFSET",
    "ON",
    "OR",
    "ORDER",
    "PRIMARY",
    "RENAME",
    "RIGHT",
    "ROLLBACK",
    "SELECT",
    "SET",
    "TABLE",
    "TEXT",
    "THEN",
    "TRUE",
    "UNION",
    "UNIQUE",
    "UPDATE",
    "VALUES",
];

pub struct SqlHelper {
    pub tables: Vec<String>,
}

impl Helper for SqlHelper {}

impl Hinter for SqlHelper {
    type Hint = String;
}

impl Highlighter for SqlHelper {
    fn highlight<'l>(&self, line: &'l str, _pos: usize) -> Cow<'l, str> {
        Cow::Borrowed(line)
    }
}

impl Validator for SqlHelper {
    fn validate(&self, ctx: &mut ValidationContext) -> rustyline::Result<ValidationResult> {
        Ok(validate(ctx.input()))
    }
}

pub fn validate(input: &str) -> ValidationResult {
    if input.starts_with('.') || split::status(input) != Status::Incomplete {
        ValidationResult::Valid(None)
    } else {
        ValidationResult::Incomplete
    }
}

impl Completer for SqlHelper {
    type Candidate = Pair;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _ctx: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        Ok(complete(&self.tables, line, pos))
    }
}

pub fn complete(tables: &[String], line: &str, pos: usize) -> (usize, Vec<Pair>) {
    let before = &line[..pos];
    let start = before
        .rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.'))
        .map_or(0, |i| {
            i + before[i..].chars().next().map_or(1, char::len_utf8)
        });
    let word = &before[start..];
    let pair = |s: &str| Pair {
        display: s.to_string(),
        replacement: s.to_string(),
    };
    if word.starts_with('.') && before[..start].trim().is_empty() {
        let found = commands::names()
            .filter(|name| name.starts_with(word))
            .map(pair)
            .collect();
        return (start, found);
    }
    if word.is_empty() {
        return (start, Vec::new());
    }
    let lower = word.chars().any(|c| !c.is_uppercase());
    let upper = word.to_uppercase();
    let mut found: Vec<Pair> = tables
        .iter()
        .filter(|t| t.to_uppercase().starts_with(&upper))
        .map(|t| pair(t))
        .collect();
    found.extend(KEYWORDS.iter().filter(|k| k.starts_with(&upper)).map(|k| {
        pair(&if lower {
            k.to_lowercase()
        } else {
            k.to_string()
        })
    }));
    (start, found)
}

pub fn history_path() -> Option<PathBuf> {
    match std::env::var_os("SAFFRON_HISTORY") {
        Some(path) if path.is_empty() => None,
        Some(path) => Some(PathBuf::from(path)),
        None => std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".saffron_history")),
    }
}

pub fn interactive(shell: &mut Shell<Stdout, Stderr>) -> Result<(), ReadlineError> {
    let mut editor: Editor<SqlHelper, DefaultHistory> = Editor::new()?;
    editor.set_helper(Some(SqlHelper { tables: Vec::new() }));
    let history = history_path();
    if let Some(path) = &history
        && path.exists()
        && let Err(e) = editor.load_history(path)
    {
        let _ = writeln!(
            shell.err,
            "Warning: cannot load history {}: {e}",
            path.display()
        );
    }

    let dir = shell.dir.display().to_string();
    let _ = writeln!(
        shell.output(),
        "saffron {}, database at {dir}\nEnter .help for commands. End SQL with ';'.",
        env!("CARGO_PKG_VERSION"),
    );
    loop {
        if let (Some(helper), Some(db)) = (editor.helper_mut(), shell.db.as_ref())
            && !shell.in_transaction()
        {
            helper.tables = db
                .catalog()
                .table_names()
                .into_iter()
                .map(str::to_string)
                .collect();
        }
        let prompt = if shell.in_transaction() {
            "saffron*> "
        } else {
            "saffron> "
        };
        let input = match editor.readline(prompt) {
            Ok(input) => input,
            Err(ReadlineError::Interrupted) => continue,
            Err(ReadlineError::Eof) => break,
            Err(e) => return Err(e),
        };
        if input.trim().is_empty() {
            continue;
        }
        let _ = editor.add_history_entry(input.as_str());
        let flow = if input.trim_start().starts_with('.') {
            commands::run(shell, input.trim(), None)
        } else {
            shell.run_sql(&input, None)
        };
        if flow == Flow::Quit {
            break;
        }
    }

    if let Some(path) = &history
        && let Err(e) = editor.save_history(path)
    {
        let _ = writeln!(
            shell.err,
            "Warning: cannot save history {}: {e}",
            path.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn replacements(tables: &[&str], line: &str) -> (usize, Vec<String>) {
        let tables: Vec<String> = tables.iter().map(|t| t.to_string()).collect();
        let (start, pairs) = complete(&tables, line, line.len());
        (start, pairs.into_iter().map(|p| p.replacement).collect())
    }

    #[test]
    fn completes_dot_commands_only_at_the_start() {
        assert_eq!(replacements(&[], ".ta"), (0, vec![".tables".to_string()]));
        assert_eq!(
            replacements(&[], "  .s"),
            (2, vec![".schema".to_string(), ".show".to_string()])
        );
        assert!(replacements(&[], "SELECT .ta").1.is_empty());
    }

    #[test]
    fn completes_tables_and_keywords_in_the_case_typed() {
        assert_eq!(
            replacements(&["users", "Orders"], "SELECT * FROM us"),
            (14, vec!["users".to_string()])
        );
        assert_eq!(
            replacements(&["users", "Orders"], "sel"),
            (0, vec!["select".to_string()])
        );
        assert_eq!(
            replacements(&["users", "Orders"], "SELECT * FROM t JOIN OR"),
            (
                21,
                vec!["Orders".to_string(), "OR".to_string(), "ORDER".to_string()]
            )
        );
        assert!(replacements(&["users"], "SELECT ").1.is_empty());
    }

    #[test]
    fn completion_handles_multibyte_text() {
        let (start, found) = replacements(&["tbl"], "SELECT '↑' FROM tb");
        assert_eq!(start, "SELECT '↑' FROM ".len());
        assert_eq!(start, 17);
        assert_eq!(found, vec!["tbl".to_string()]);
    }

    #[test]
    fn validator_waits_for_a_terminated_statement() {
        assert!(matches!(validate("SELECT 1"), ValidationResult::Incomplete));
        assert!(matches!(
            validate("SELECT 'a;\n"),
            ValidationResult::Incomplete
        ));
        assert!(matches!(
            validate("SELECT 1;"),
            ValidationResult::Valid(None)
        ));
        assert!(matches!(validate(".tables"), ValidationResult::Valid(None)));
        assert!(matches!(validate(""), ValidationResult::Valid(None)));
    }

    #[test]
    fn keywords_are_sorted_and_upper_case() {
        assert!(KEYWORDS.windows(2).all(|w| w[0] < w[1]));
        assert!(
            KEYWORDS
                .iter()
                .all(|k| k.chars().all(|c| c.is_ascii_uppercase()))
        );
    }
}
