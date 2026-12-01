use std::ffi::OsStr;
use std::io::Read;
use std::process::ExitCode;

use mtg_cube_check::cube::{self, Mode};
use mtg_cube_check::fetch::{self, Decks, Source};
use mtg_cube_check::site::{self, SITE};

const NOT_UTF8: &str = "--group takes a group name in UTF-8";
const USAGE: &str = "usage: mtg-cube-check <command>";
const HELP: &str =
    "  pack [FILE|-]      check the pack rules over one get_deck result (stdin without FILE)
  pack --deck ID     fetch deck ID from deckdumpster and check it
  pack --group NAME  fetch and check every deck of a deck group
  cube --group NAME  check a deck group as a cube: the pack rules per deck, then cube-copies,
                     cube-singleton and the cube-overlap report
  copies --group NAME
                     run cube-copies alone over a deck group
  mcp                serve MCP over stdio";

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
        [mode, flag, id] if mode == "pack" && flag == "--deck" => {
            match id.to_str().and_then(|id| id.parse().ok()) {
                Some(id) => pack_fetched(Decks::Ids(vec![id])),
                None => report(2, "--deck takes a deck id, an integer"),
            }
        }
        [mode, flag, name] if mode == "pack" && flag == "--group" => match name.to_str() {
            Some(name) => pack_fetched(Decks::Group(name.to_string())),
            None => report(2, NOT_UTF8),
        },
        [command, flag, name] if flag == "--group" => {
            match command.to_str().and_then(Mode::from_name) {
                Some(mode) => group(mode, name),
                None => usage(),
            }
        }
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    eprintln!("{USAGE}");
    ExitCode::from(2)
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
    report(code, &text)
}

/// deckdumpster, with the token Claude Code holds now.
fn open() -> Result<Box<dyn Source>, String> {
    Ok(Box::new(fetch::Site::new(SITE, site::claude_token()?)))
}

fn pack_fetched(decks: Decks) -> ExitCode {
    match open() {
        Ok(src) => {
            let (code, text) = fetch::check_packs(src.as_ref(), decks);
            report(code, &text)
        }
        Err(e) => report(2, &e),
    }
}

fn group(mode: Mode, name: &OsStr) -> ExitCode {
    let Some(name) = name.to_str() else {
        return report(2, NOT_UTF8);
    };
    match open() {
        Ok(src) => {
            let (code, text) = cube::check_group(src.as_ref(), mode, name);
            report(code, &text)
        }
        Err(e) => report(2, &e),
    }
}

fn report(code: i32, text: &str) -> ExitCode {
    if code == 2 {
        eprintln!("{text}");
    } else {
        println!("{text}");
    }
    ExitCode::from(code as u8)
}

fn mcp() -> ExitCode {
    match mtg_cube_check::mcp::serve(std::io::stdin().lock(), std::io::stdout().lock(), &open) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mtg-cube-check mcp: {e}");
            ExitCode::FAILURE
        }
    }
}
