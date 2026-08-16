use std::{path::PathBuf, process::ExitCode};

use paramparser::{ArgMatch, ParamParser};

#[derive(Debug)]
#[allow(dead_code)]
struct EverythingYouNeedFromCli {
    port: u16,
    ip: String,
    is_parameter_passed: bool,
    file_name: PathBuf,
    optional_parameter: Option<String>,
}

fn main() -> ExitCode {
    let mut parser = ParamParser::new();

    let port = match parser.parse_param(ArgMatch::either("p", "port")) {
        Some(Ok(value)) => value,
        _ => 8080,
    };
    let ip = match parser.get_param(ArgMatch::either("i", "ip")) {
        Some(value) => value.to_string(),
        _ => "127.0.0.1".to_string(),
    };

    let is_parameter_passed = parser.is_passed(ArgMatch::either("opt", "option"));

    let mut queue = parser.as_queue();
    let file_name = match queue.pop_parse() {
        Some(Ok(value)) => value,
        _ => {
            eprintln!("Not passed <file> parameter");
            return ExitCode::FAILURE;
        }
    };
    let optional_parameter = queue.pop().map(|it| it.to_string());

    if parser.is_pending() {
        eprint!("There are not parsed parameters: ");
        let mut queue = parser.as_pending_queue();
        let mut is_first = true;
        while let Some(next) = queue.pop() {
            if is_first {
                eprint!("{}", next);
                is_first = false;
            } else {
                eprint!(", {}", next);
            }
        }
        return ExitCode::FAILURE;
    }

    let result = EverythingYouNeedFromCli {
        port,
        ip,
        is_parameter_passed,
        file_name,
        optional_parameter,
    };

    dbg!(result);

    ExitCode::SUCCESS
}
