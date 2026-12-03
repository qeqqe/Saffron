use std::{
    io::{IsTerminal, Read, Write},
    path::PathBuf,
    process::ExitCode,
};

use crate::{
    format::Mode,
    shell::{Flow, Settings, Shell},
};

mod commands;
mod dump;
mod editor;
mod format;
mod shell;
mod split;

const USAGE: &str = "\
usage: saffron [OPTIONS] DIR

opens the database in DIR (created if missing). With no -c or -f and a
terminal on stdin, starts an interactive shell. Otherwise runs the given
SQL, or reads SQL from stdin, and exits.

options:
  -c SQL         run SQL (statements and dot commands); may be repeated
  -f FILE        run the script in FILE; may be repeated
  --bail         stop at the first error
  --mode MODE    output mode: table, list, csv or line (default table)
  --no-headers   leave out column names in list and csv mode
  -h, --help     print this message
  --version      print the version

exit status: 0 on success, 1 if any statement or command failed,
2 for a usage error.";

#[derive(Clone, PartialEq, Eq, Debug)]
enum Input {
    Sql(String),
    File(String),
}

#[derive(PartialEq, Eq, Debug)]
struct Args {
    dir: PathBuf,
    inputs: Vec<Input>,
    mode: Mode,
    headers: bool,
    bail: bool,
}

#[derive(PartialEq, Eq, Debug)]
enum Command {
    Help,
    Version,
    Run(Args),
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Command, String> {
    let mut args = args.into_iter();
    let mut dir = None;
    let mut inputs = Vec::new();
    let mut mode = Mode::Table;
    let mut headers = true;
    let mut bail = false;
    while let Some(arg) = args.next() {
        let mut value = |flag: &str| args.next().ok_or_else(|| format!("{flag} needs a value"));
        match arg.as_str() {
            "-h" | "--help" => return Ok(Command::Help),
            "--version" => return Ok(Command::Version),
            "-c" => inputs.push(Input::Sql(value("-c")?)),
            "-f" => inputs.push(Input::File(value("-f")?)),
            "--bail" => bail = true,
            "--no-headers" => headers = false,
            "--mode" => {
                let name = value("--mode")?;
                mode = Mode::parse(&name).ok_or_else(|| format!("unknown mode {name}"))?;
            }
            other if other.starts_with("--mode=") => {
                let name = &other["--mode=".len()..];
                mode = Mode::parse(name).ok_or_else(|| format!("unknown mode {name}"))?;
            }
            other if other.starts_with('-') && other != "-" => {
                return Err(format!("unknown option {other}"));
            }
            other => {
                if dir.is_some() {
                    return Err(format!("unexpected argument {other}"));
                }
                dir = Some(PathBuf::from(other));
            }
        }
    }
    let dir = dir.ok_or("missing the database directory")?;
    Ok(Command::Run(Args {
        dir,
        inputs,
        mode,
        headers,
        bail,
    }))
}

fn main() -> ExitCode {
    let args = match parse_args(std::env::args().skip(1)) {
        Ok(Command::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(Command::Version) => {
            println!("saffron {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(Command::Run(args)) => args,
        Err(message) => {
            eprintln!("saffron: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };

    let settings = Settings {
        mode: args.mode,
        headers: args.headers,
        timer: false,
        bail: args.bail,
    };
    let mut shell = match Shell::open(&args.dir, settings, std::io::stdout(), std::io::stderr()) {
        Ok(shell) => shell,
        Err(e) => {
            eprintln!("Error: cannot open {}: {e}", args.dir.display());
            return ExitCode::FAILURE;
        }
    };

    if !args.inputs.is_empty() {
        for input in &args.inputs {
            let flow = match input {
                Input::Sql(sql) => shell.run_script(sql, "-c"),
                Input::File(file) => match std::fs::read_to_string(file) {
                    Ok(text) => shell.run_script(&text, file),
                    Err(e) => shell.fail(None, &format!("cannot read {file}: {e}")),
                },
            };
            if flow != Flow::Continue {
                break;
            }
        }
    } else if !std::io::stdin().is_terminal() {
        let mut text = String::new();
        match std::io::stdin().read_to_string(&mut text) {
            Ok(_) => {
                shell.run_script(&text, "stdin");
            }
            Err(e) => {
                shell.fail(None, &format!("cannot read stdin: {e}"));
            }
        }
    } else if let Err(e) = editor::interactive(&mut shell) {
        shell.fail(None, &format!("terminal: {e}"));
    }

    let ok = shell.finish();
    let _ = std::io::stdout().flush();
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
