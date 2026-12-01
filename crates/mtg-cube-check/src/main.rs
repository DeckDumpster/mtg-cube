use std::process::ExitCode;

fn main() -> ExitCode {
    eprintln!("usage: mtg-cube-check <command>");
    ExitCode::from(2)
}
