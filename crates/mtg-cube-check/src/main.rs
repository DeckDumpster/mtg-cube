use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::process::ExitCode;

use mtg_cube_check::allocate;
use mtg_cube_check::cube::{self, Mode};
use mtg_cube_check::fetch::{self, Decks, Packs, Source};
use mtg_cube_check::site::{self, SITE};
use serde_json::Value;

const NOT_AN_ID: &str = "--group and --cube take an id, a positive integer (from list_groups or list_cubes), never a name";
const USAGE: &str = "usage: mtg-cube-check <command>";
const HELP: &str =
    "  pack [FILE|-]      check the pack rules over one get_deck result (stdin without FILE)
  pack --deck ID     fetch deck ID from deckdumpster and check it
  pack --group ID    fetch and check every deck of the deck group whose id is ID
  pack --cube ID     fetch and check every pack of the deckdumpster cube whose id is ID
  cube --group ID | --cube ID
                     check a group's decks, or a cube's packs, as a cube: the pack rules per
                     deck, then cube-copies, cube-singleton and the cube-overlap report
  copies --group ID | --cube ID
                     run cube-copies alone over a group's decks or a cube's packs
  allocate [--group ID | --cube ID] [--plan FILE] [--verbose] [--fill]
                     plan owned, unassigned copies across saved and planned packs
  mcp                serve MCP over stdio
A group or cube is given by its id, as list_groups or list_cubes gives it, never by its name.";

/// `--group ID` or `--cube ID` as the packs they identify.
fn packs(flag: &OsStr, id: &OsStr) -> Option<Result<Packs, ExitCode>> {
    let make = match flag.to_str()? {
        "--group" => Packs::Group,
        "--cube" => Packs::Cube,
        _ => return None,
    };
    Some(
        id.to_str()
            .and_then(|id| id.parse::<i64>().ok())
            .filter(|&id| id > 0)
            .map(make)
            .ok_or_else(|| report(2, NOT_AN_ID)),
    )
}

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
        [command, options @ ..] if command == "allocate" => allocate(options),
        [command, flag, id] => match (packs(flag, id), command.to_str()) {
            (Some(Err(code)), _) => code,
            (Some(Ok(packs)), Some("pack")) => pack_fetched(Decks::Packs(packs)),
            (Some(Ok(packs)), Some(command)) => match Mode::from_name(command) {
                Some(mode) => group(mode, &packs),
                None => usage(),
            },
            _ => usage(),
        },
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

fn group(mode: Mode, packs: &Packs) -> ExitCode {
    match open() {
        Ok(src) => {
            let (code, text) = cube::check_group(src.as_ref(), mode, packs);
            report(code, &text)
        }
        Err(e) => report(2, &e),
    }
}

fn allocate(options: &[OsString]) -> ExitCode {
    let (mut group, mut plan, mut verbose, mut fill) = (None, None, false, false);
    let mut options = options.iter();
    while let Some(option) = options.next() {
        match option.to_str() {
            Some("--verbose") => verbose = true,
            Some("--fill") => fill = true,
            Some("--group" | "--cube") if group.is_none() => match options.next() {
                Some(id) => match packs(option, id) {
                    Some(Ok(packs)) => group = Some(packs),
                    Some(Err(code)) => return code,
                    None => return usage(),
                },
                None => return usage(),
            },
            Some("--plan") if plan.is_none() => match options.next() {
                Some(path) => plan = Some(std::path::Path::new(path)),
                None => return usage(),
            },
            _ => return usage(),
        }
    }
    if group.is_none() && plan.is_none() {
        return usage();
    }
    let plan = plan.map(|path| {
        std::fs::read_to_string(path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))
            .and_then(|t| {
                serde_json::from_str::<Value>(&t)
                    .map_err(|e| format!("{} is not JSON: {e}", path.display()))
            })
    });
    let result = plan.transpose().and_then(|plan| {
        let doc = fetch::allocation(open()?.as_ref(), group.as_ref(), plan.as_ref())?;
        let plan = allocate::allocate_value(&doc, fill)?;
        Ok(allocate::render(&plan, verbose))
    });
    match result {
        Ok((code, text)) => report(code, &text),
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
