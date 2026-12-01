use std::io::Write;

use crate::shell::{Flow, Shell};

pub fn run<O: Write, E: Write>(
    shell: &mut Shell<O, E>,
    line: &str,
    at: Option<(&str, usize)>,
) -> Flow {
    todo!("add comamands matcher method")
}
