use std::io::Read;
use std::process::ExitCode;

const USAGE: &str = "usage: mtg-cube-check <command>";
const HELP: &str =
    "  pack [FILE|-]  check the pack rules over one get_deck result (stdin without FILE)
  mcp            serve MCP over stdio";

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [help] if help == "--help" => {
            println!("{USAGE}\n{HELP}");
            ExitCode::SUCCESS
        }
        [mode] if mode == "mcp" => mcp(),
        [mode] if mode == "pack" => pack("-".as_ref()),
        [mode, path] if mode == "pack" => pack(path.as_ref()),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn pack(path: &std::path::Path) -> ExitCode {
    let text = if path.as_os_str() == "-" {
        let mut text = String::new();
        std::io::stdin().read_to_string(&mut text).map(|_| text)
    } else {
        std::fs::read_to_string(path)
    };
    let result = text
        .map_err(|e| format!("cannot read {}: {e}", path.display()))
        .and_then(|t| serde_json::from_str(&t).map_err(|e| format!("not JSON: {e}")))
        .and_then(|doc| mtg_cube_check::pack::check_pack_value(&doc));
    let (code, text) = mtg_cube_check::render(result);
    if code == 2 {
        eprintln!("{text}");
    } else {
        println!("{text}");
    }
    ExitCode::from(code as u8)
}

fn mcp() -> ExitCode {
    match mtg_cube_check::mcp::serve(std::io::stdin().lock(), std::io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mtg-cube-check mcp: {e}");
            ExitCode::FAILURE
        }
    }
}
