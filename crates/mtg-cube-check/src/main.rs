use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args != ["mcp"] {
        eprintln!("usage: mtg-cube-check <command>");
        return ExitCode::from(2);
    }
    match mtg_cube_check::mcp::serve(std::io::stdin().lock(), std::io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mtg-cube-check mcp: {e}");
            ExitCode::FAILURE
        }
    }
}
