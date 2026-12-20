//! mtg-set-cube — build a set cube (2× each common and uncommon, 1× each rare and mythic, no
//! basics) out of the deckdumpster collection plus a buy list.
//!
//!     mtg-set-cube new SET [--name NAME] [--counts C,U,R,M] [DFCS]
//!     mtg-set-cube plan SET --cube ID [--out DIR] [--counts C,U,R,M] [--rebuild] [--reserve] [--any-printing] [DFCS]
//!     DFCS: --double-dfcs | --double-dfcs-under PRICE
//!     mtg-set-cube record DIR/buylist.json [--status ordered|owned] [--only NAME...]
//!     mtg-set-cube receive SET
//!     mtg-set-cube cart tcgplayer|ck DIR
//!     mtg-set-cube bookmarklet
//!
//! A cube is named by its id, never its name: the name is the owner's label. `new` creates a set
//! cube with its list built from the rule and prints the id.
//!
//! The loop: `plan --reserve` → `cart` → check out → `record` (the cube holds each copy as it is
//! recorded) → (mail arrives) `receive`. `cart tcgplayer` opens Mass Entry links with the list filled in; `cart ck`
//! copies the list and opens Card Kingdom's Deck Builder to paste it into. Checking out is
//! always done by hand.
//!
//! Mass Entry adds a whole list or none of it, so one line it cannot match refuses every line.
//! `bookmarklet` prints crates/mtg-set-cube/tcgplayer/mass-entry.js as a bookmark: clicked on a Mass Entry page, it
//! sends the list in batches, drops the lines TCGplayer names as bad, halves a batch whose error
//! names none, and lists what it could not add.
//!
//! `plan` reads cube ID's breakdown and writes DIR (default ./cubes/SET):
//!   buylist.json        the cube's id, and every card: need, what the cube holds, free copies,
//!                       on order, elsewhere, buy
//!   tcgplayer.txt       TCGplayer Mass Entry text (`2 Abbey Griffin [ISD]`)
//!   tcgplayer-urls.txt  the same as Mass Entry links, split so no link is too long
//!   cardkingdom.txt     Card Kingdom deck-builder text (`2 Abbey Griffin`)
//!   elsewhere.txt       cards something else holds, which you could move instead of buying
//! The cube's list is what it is meant to hold, edited by hand or not; `--rebuild` regenerates it
//! from the rule. Only the set's own printings fill a line; `--any-printing` lets a reprint fill
//! one. With --reserve the cube also takes every free copy it is short of, so no deck can take
//! them, and gives back any reprint it holds that does not count. Rerun it any time: the cube
//! keeps the copies it holds, and the buy list shrinks as copies arrive.
//!
//! `--double-dfcs` wants twice the rarity count of every double-faced card, and
//! `--double-dfcs-under PRICE` only of those at or below that TCGplayer market price. `new` and
//! `plan --rebuild` write the counts into the cube's list; any other `plan` uses them for that run.
//!
//! `record` adds the buy list's copies to the collection once the order is placed — status
//! `ordered` by default, so the next `plan` counts them and does not buy them twice — and the
//! cube the buy list names holds them at once. Recording one store's half of a split order:
//! `--only` with the names (or a file of names, `@FILE`). `receive` turns the set's ordered copies
//! to owned, and the cube keeps holding them.
//!
//! It signs in to deckdumpster as Claude Code does (the sign-in Claude Code holds, never refreshed
//! here), so make any deckdumpster call in Claude Code first if the token has expired.

use std::path::{Path, PathBuf};

use std::time::Duration;

use mtg_cube_check::mcp_client::McpClient as Mcp;
use mtg_cube_check::site::{self, SITE};
use mtg_set_cube::finish::{self, Finish, Printing, Scope, Want};
use mtg_set_cube::{self as set_cube, Counts, Doubling, Line, MAX_URL};
use serde_json::{Value, json};

/// A session with deckdumpster. A whole-collection search page or a few hundred deck lines can
/// take longer than the checker's five seconds.
fn open() -> Result<Mcp, String> {
    Ok(Mcp::new(SITE, site::claude_token()?).with_deadline(Duration::from_secs(120)))
}

fn set_name(m: &mut Mcp, set: &str) -> Result<String, String> {
    let r = m.call(
        "search_cards",
        json!({"q": format!("s:{set} is:unowned"), "limit": 1}),
    )?;
    let r = if r["results"].as_array().is_some_and(|a| !a.is_empty()) {
        r
    } else {
        m.call("search_cards", json!({"q": format!("s:{set}"), "limit": 1}))?
    };
    r["results"][0]["set_name"]
        .as_str()
        .map(String::from)
        .ok_or(format!("no cards in set {set:?}"))
}

fn money(v: f64) -> String {
    format!("${v:.2}")
}

const DEFAULT_COUNTS: Counts = Counts {
    common: 2,
    uncommon: 2,
    rare: 1,
    mythic: 1,
};

fn parse_counts(v: Option<&String>) -> Result<Counts, String> {
    let v: Vec<u32> = v
        .ok_or("--counts needs C,U,R,M")?
        .split(',')
        .map(|x| x.trim().parse().map_err(|_| format!("bad count {x:?}")))
        .collect::<Result<_, _>>()?;
    let [common, uncommon, rare, mythic] = v[..] else {
        return Err("--counts needs four numbers: C,U,R,M".into());
    };
    Ok(Counts {
        common,
        uncommon,
        rare,
        mythic,
    })
}

fn parse_id(v: Option<&String>, flag: &str) -> Result<i64, String> {
    let v = v.ok_or(format!("{flag} needs a cube id"))?;
    v.parse()
        .map_err(|_| format!("{flag} needs a cube id, not {v:?}"))
}

/// Which double-faced cards to keep two of: every one, or those priced at or below `cap`.
#[derive(Clone, Copy)]
struct Dfcs {
    cap: Option<f64>,
}

impl Dfcs {
    /// The option `flag` asks for, taking its price from `rest`; a cap, once given, stays.
    fn parse<'a>(
        flag: &str,
        rest: &mut impl Iterator<Item = &'a String>,
        given: Option<Dfcs>,
    ) -> Result<Dfcs, String> {
        if flag == "--double-dfcs" {
            return Ok(given.unwrap_or(Dfcs { cap: None }));
        }
        let v = rest.next().ok_or(format!("{flag} needs a price"))?;
        v.parse()
            .ok()
            .filter(|p: &f64| p.is_finite() && *p >= 0.0)
            .map(|p| Dfcs { cap: Some(p) })
            .ok_or(format!("{flag} needs a price in dollars, not {v:?}"))
    }

    fn flag(self) -> String {
        match self.cap {
            Some(cap) => format!("--double-dfcs-under {cap}"),
            None => "--double-dfcs".into(),
        }
    }

    /// Name the double-faced cards the cap kept at their rarity count.
    fn report(self, done: &Doubling) {
        let Some(cap) = self.cap else { return };
        if !done.over.is_empty() {
            let names: Vec<String> = done
                .over
                .iter()
                .map(|(n, p)| format!("{n} ({})", money(*p)))
                .collect();
            eprintln!(
                "double-faced cards over {} keep their rarity count: {}",
                money(cap),
                names.join(", ")
            );
        }
        if !done.unpriced.is_empty() {
            eprintln!(
                "double-faced cards with no TCGplayer price keep their rarity count: {}",
                done.unpriced.join(", ")
            );
        }
    }
}

/// Write the doubled counts into a list just built from the rule.
fn save_dfcs(m: &mut Mcp, id: i64, set: &str, counts: &Counts, dfcs: Dfcs) -> Result<(), String> {
    let mut lines = set_cube::lines(m, id, Some(set))?;
    let done = set_cube::double_dfcs(&mut lines, counts, dfcs.cap);
    set_cube::save_counts(m, id, &done.differ)?;
    eprintln!(
        "cube {id}: saved new counts on {} double-faced lines",
        done.differ.len()
    );
    Ok(())
}

/// `new SET [--name NAME] [--counts C,U,R,M] [DFCS]`: create a set cube with its list built from the
/// rule, and print its id. The name is only a label: every other subcommand takes the id.
fn new(args: &[String]) -> Result<(), String> {
    let mut set = None;
    let mut name = None;
    let mut counts = DEFAULT_COUNTS;
    let mut dfcs = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--name" => name = Some(it.next().ok_or("--name needs a name")?.clone()),
            "--counts" => counts = parse_counts(it.next())?,
            f @ ("--double-dfcs" | "--double-dfcs-under") => {
                dfcs = Some(Dfcs::parse(f, &mut it, dfcs)?)
            }
            s if s.starts_with("--") => return Err(format!("unknown flag {s}")),
            s => set = Some(s.to_lowercase()),
        }
    }
    let set = set.ok_or("new needs a set code, e.g. isd")?;
    let mut m = open()?;
    let set_name = set_name(&mut m, &set)?;
    let name = name.unwrap_or_else(|| format!("{set_name} Cube"));
    let description = format!(
        "Set cube: every {set_name} card, {} of each common, {} of each uncommon, {} of each rare and {} of each mythic.",
        counts.common, counts.uncommon, counts.rare, counts.mythic
    );
    let id = set_cube::create(&mut m, &name, &description, &set, &counts)?;
    if let Some(d) = dfcs {
        save_dfcs(&mut m, id, &set, &counts, d)?;
        // The cards the cap left out are named by the plan.
    }
    let flag = dfcs
        .filter(|d| d.cap.is_some())
        .map(|d| format!(" {}", d.flag()))
        .unwrap_or_default();
    println!("created cube {id} {name:?}; run `plan {set} --cube {id}{flag}`");
    Ok(())
}

fn plan(args: &[String]) -> Result<(), String> {
    let mut set = None;
    let mut cube = None;
    let mut out = None;
    let mut counts = None;
    let mut rebuild = false;
    let mut do_reserve = false;
    let mut any_printing = false;
    let mut dfcs = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--cube" => cube = Some(parse_id(it.next(), "--cube")?),
            "--out" => out = Some(PathBuf::from(it.next().ok_or("--out needs a directory")?)),
            "--counts" => counts = Some(parse_counts(it.next())?),
            "--rebuild" => rebuild = true,
            "--reserve" => do_reserve = true,
            "--any-printing" => any_printing = true,
            f @ ("--double-dfcs" | "--double-dfcs-under") => {
                dfcs = Some(Dfcs::parse(f, &mut it, dfcs)?)
            }
            s if s.starts_with("--") => return Err(format!("unknown flag {s}")),
            s => set = Some(s.to_lowercase()),
        }
    }
    let set = set.ok_or("plan needs a set code, e.g. isd")?;
    let id = cube.ok_or(format!(
        "plan needs --cube ID: `list_cubes` gives the ids, and `new {set}` creates a cube"
    ))?;
    let out = out.unwrap_or_else(|| PathBuf::from("cubes").join(&set));

    let mut m = open()?;
    let kept = set_cube::source_rule(&mut m, id)?;
    if rebuild {
        let counts = counts.clone().unwrap_or(DEFAULT_COUNTS);
        set_cube::build_list(&mut m, id, &set, &counts)?;
        eprintln!(
            "cube {id}: rebuilt its list from the {} rule",
            set.to_uppercase()
        );
        if let Some(d) = dfcs {
            save_dfcs(&mut m, id, &set, &counts, d)?;
        }
    } else if let Some(c) = &counts
        && kept != set_cube::rule(&set, c)
    {
        eprintln!(
            "note: cube {id}'s list was built from {kept}, not from these counts; it is used as it \
             stands (--rebuild regenerates it)"
        );
    }
    let cube = format!("cube {id}");
    let only = (!any_printing).then_some(set.as_str());
    // The rarity counts the doubling starts from: those the list was built from.
    let rarity_counts = if rebuild {
        counts.clone()
    } else {
        Counts::from_rule(&kept).or_else(|| counts.clone())
    }
    .unwrap_or(DEFAULT_COUNTS);
    // The cube's lines as this plan wants them, which may be more than the saved list says.
    let read = |m: &mut Mcp| -> Result<(Vec<Line>, Doubling), String> {
        let mut lines = set_cube::lines(m, id, only)?;
        let done = dfcs
            .map(|d| set_cube::double_dfcs(&mut lines, &rarity_counts, d.cap))
            .unwrap_or_default();
        Ok((lines, done))
    };
    let (mut lines, done) = read(&mut m)?;
    if let Some(d) = dfcs {
        d.report(&done);
        if !done.differ.is_empty() {
            let names: Vec<String> = done
                .differ
                .iter()
                .map(|c| format!("{} (saved {}, planned {})", c.name, c.saved, c.wanted))
                .collect();
            let with_counts = if rarity_counts == DEFAULT_COUNTS {
                String::new()
            } else {
                let c = &rarity_counts;
                format!(
                    " --counts {},{},{},{}",
                    c.common, c.uncommon, c.rare, c.mythic
                )
            };
            eprintln!(
                "{cube}'s saved list differs on {} double-faced lines: {}. These counts are for \
                 this plan only; `--rebuild {}{with_counts}` saves them.",
                names.len(),
                names.join(", "),
                d.flag()
            );
        }
    }

    if do_reserve {
        let (back, n) = set_cube::reserve(&mut m, id, &lines)?;
        lines = read(&mut m)?.0;
        let held: usize = lines.iter().map(|l| l.held.len()).sum();
        eprintln!(
            "{cube} gave back {back} copies of other printings, took {n} copies and now holds \
             {held}"
        );
    } else {
        let off: Vec<String> = lines
            .iter()
            .filter(|l| !l.off_set.is_empty())
            .map(|l| format!("{} × {}", l.off_set.len(), l.name))
            .collect();
        if !off.is_empty() {
            eprintln!(
                "{cube} holds {} copies of other printings, which fill nothing (--reserve gives \
                 them back): {}",
                lines.iter().map(|l| l.off_set.len()).sum::<usize>(),
                off.join(", ")
            );
        }
    }

    write_outputs(&out, id, &lines)?;
    summary(&lines, &out, do_reserve);
    Ok(())
}

/// `finish SET`: what finishing the set takes, one copy of each printing, and the buy list.
fn finish(args: &[String]) -> Result<(), String> {
    let mut set = None;
    let mut out = None;
    let mut scope = Scope::default();
    let mut finishes_given: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = Some(PathBuf::from(it.next().ok_or("--out needs a directory")?)),
            "--variants" => scope.variants = true,
            "--finish" => finishes_given.push(
                it.next()
                    .ok_or("--finish needs nonfoil, foil, etched, any or each")?
                    .clone(),
            ),
            "--no-basics" => scope.no_basics = true,
            s if s.starts_with("--") => return Err(format!("unknown flag {s}")),
            s => set = Some(s.to_lowercase()),
        }
    }
    scope.finish = Finish::parse(&finishes_given)?;
    let set = set.ok_or("finish needs a set code, e.g. dka")?;
    let out = out.unwrap_or_else(|| PathBuf::from("sets").join(&set));

    let mut m = open()?;
    let name = set_name(&mut m, &set)?;
    // The catalog comes in two halves: printings nobody owns, and the rows of copies owned or on
    // order (one per printing, finish, condition and status).
    let unowned = set_cube::search_all(&mut m, &format!("s:{set} is:unowned"))?;
    let copies = set_cube::search_all(&mut m, &format!("s:{set}"))?;
    let printings: Vec<Printing> = unowned
        .iter()
        .chain(&copies)
        .filter(|r| {
            r["set_code"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&set))
        })
        .filter_map(Printing::from_row)
        .collect();
    let copies: Vec<Value> = copies
        .into_iter()
        .filter(|r| {
            r["set_code"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(&set))
        })
        .collect();
    let wants = finish::wants(&printings, &finish::holdings(&copies), &scope);
    if wants.is_empty() {
        return Err(format!("no printings of {set} in the catalog"));
    }

    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let w = |f: &str, s: String| std::fs::write(out.join(f), s).map_err(|e| format!("{f}: {e}"));
    let all: Vec<Value> = wants.iter().map(Want::to_json).collect();
    w(
        "buylist.json",
        serde_json::to_string_pretty(&json!({"set": set, "scope": {
            "variants": scope.variants, "finish": scope.finish.describe(), "no_basics": scope.no_basics},
            "cards": all}))
        .unwrap()
            + "\n",
    )?;
    // Mass Entry sets the finish for a whole list in its Item Options, so each finish gets its
    // own list and links. Stale files from an earlier run with other options go.
    let mut finishes: Vec<&str> = wants
        .iter()
        .filter(|w| w.buy() > 0)
        .map(Want::buy_finish)
        .collect();
    finishes.sort();
    finishes.dedup();
    for f in ["nonfoil", "foil", "etched"] {
        let (txt, urls) = mass_entry_files(f);
        let _ = std::fs::remove_file(out.join(&txt));
        let _ = std::fs::remove_file(out.join(&urls));
    }
    for f in &finishes {
        let lines = finish::mass_entry_lines(&wants, f);
        let (txt, urls) = mass_entry_files(f);
        w(&txt, lines.iter().map(|l| format!("{l}\n")).collect())?;
        w(
            &urls,
            set_cube::mass_entry_urls(&lines, MAX_URL).join("\n") + "\n",
        )?;
    }

    let base = finish::base_end(&printings);
    eprintln!(
        "{name} ({}): base set {}; finishing {}, {}{}",
        set.to_uppercase(),
        base.map(|n| format!("1–{n}"))
            .unwrap_or("every numbered card".into()),
        if scope.variants {
            "every printing"
        } else {
            "the base set"
        },
        scope.finish.describe(),
        if scope.no_basics { ", no basics" } else { "" },
    );
    if let Finish::Listed(fs) = &scope.finish {
        let other: Vec<String> = wants
            .iter()
            .filter(|w| !w.finish.as_ref().is_some_and(|f| fs.contains(f)))
            .map(|w| {
                format!(
                    "{} #{} ({})",
                    w.printing.name,
                    w.printing.number,
                    w.buy_finish()
                )
            })
            .collect();
        // A handful are worth naming; a run of variants is a count, with the names in
        // buylist.json (their `finish` differs from `wanted_finish`).
        match other.len() {
            0 => {}
            n @ 1..=5 => eprintln!(
                "{n} printings come in none of {} and are wanted in the finish they come in: {}",
                fs.join(", "),
                other.join(", ")
            ),
            n => eprintln!(
                "{n} printings come in none of {} and are wanted in the finish they come in; \
                 buylist.json names them",
                fs.join(", ")
            ),
        }
    }
    finish_summary(&wants, &out, &finishes);
    Ok(())
}

/// The Mass Entry list and links for one finish: `tcgplayer.txt` for non-foil, as `plan` writes,
/// and `tcgplayer-foil.txt` and the like for the others.
fn mass_entry_files(finish: &str) -> (String, String) {
    if finish == "nonfoil" {
        ("tcgplayer.txt".into(), "tcgplayer-urls.txt".into())
    } else {
        (
            format!("tcgplayer-{finish}.txt"),
            format!("tcgplayer-{finish}-urls.txt"),
        )
    }
}

fn finish_summary(wants: &[Want], out: &Path, finishes: &[&str]) {
    println!(
        "{:<9} {:>5} {:>5} {:>8} {:>5} {:>10}",
        "rarity", "want", "own", "ordered", "buy", "TCG mkt"
    );
    let mut t = (0, 0, 0, 0, 0.0);
    for r in ["common", "uncommon", "rare", "mythic", "special", "bonus"] {
        let ws: Vec<&Want> = wants.iter().filter(|w| w.printing.rarity == r).collect();
        if ws.is_empty() {
            continue;
        }
        let own = ws.iter().filter(|w| w.owned > 0).count() as u32;
        let ord = ws.iter().filter(|w| w.owned == 0 && w.ordered > 0).count() as u32;
        let buy: u32 = ws.iter().map(|w| w.buy()).sum();
        let tcg: f64 = ws
            .iter()
            .map(|w| w.buy() as f64 * w.printing.tcg_price.unwrap_or(0.0))
            .sum();
        let n = ws.len() as u32;
        println!(
            "{r:<9} {n:>5} {own:>5} {ord:>8} {buy:>5} {:>10}",
            money(tcg)
        );
        t = (t.0 + n, t.1 + own, t.2 + ord, t.3 + buy, t.4 + tcg);
    }
    println!(
        "{:<9} {:>5} {:>5} {:>8} {:>5} {:>10}",
        "total",
        t.0,
        t.1,
        t.2,
        t.3,
        money(t.4)
    );
    let unpriced = wants
        .iter()
        .filter(|w| w.buy() > 0 && w.printing.tcg_price.is_none())
        .count();
    if unpriced > 0 {
        println!("{unpriced} cards to buy have no TCGplayer price; the total leaves them out");
    }
    let mut dear: Vec<&Want> = wants.iter().filter(|w| w.buy() > 0).collect();
    dear.sort_by(|a, b| {
        b.printing
            .tcg_price
            .unwrap_or(0.0)
            .total_cmp(&a.printing.tcg_price.unwrap_or(0.0))
    });
    println!("dearest to buy:");
    for w in dear.iter().take(8) {
        println!(
            "  {} #{} ({}, {}) {}",
            w.printing.name,
            w.printing.number,
            w.printing.rarity,
            w.buy_finish(),
            w.printing.tcg_price.map(money).unwrap_or("—".into())
        );
    }
    for f in finishes {
        let n = wants
            .iter()
            .filter(|w| w.buy() > 0 && w.buy_finish() == *f)
            .count();
        println!("{n} to buy in {f}: {}", mass_entry_files(f).0);
    }
    println!("→ {}", out.display());
}

fn write_outputs(out: &Path, cube_id: i64, lines: &[Line]) -> Result<(), String> {
    std::fs::create_dir_all(out).map_err(|e| e.to_string())?;
    let w = |f: &str, s: String| std::fs::write(out.join(f), s).map_err(|e| format!("{f}: {e}"));
    let all: Vec<Value> = lines.iter().map(Line::to_json).collect();
    w(
        "buylist.json",
        serde_json::to_string_pretty(&json!({"cube_id": cube_id, "cards": all})).unwrap() + "\n",
    )?;
    w("tcgplayer.txt", set_cube::tcgplayer_text(lines))?;
    w(
        "tcgplayer-urls.txt",
        set_cube::tcgplayer_urls(lines, MAX_URL).join("\n") + "\n",
    )?;
    w("cardkingdom.txt", set_cube::ck_text(lines))?;
    let mut else_txt = String::new();
    for l in lines
        .iter()
        .filter(|l| l.buy() > 0 && !l.elsewhere.is_empty())
    {
        else_txt.push_str(&format!(
            "{} — buying {}; held by {}\n",
            l.name,
            l.buy(),
            l.elsewhere.join(", ")
        ));
    }
    w("elsewhere.txt", else_txt)
}

fn summary(lines: &[Line], out: &Path, reserved: bool) {
    // Only the TCGplayer market price is totalled. deckdumpster's ck_price is not Card Kingdom's
    // retail price (commons read $0.01, which CK never sells at); it looks like a buylist price
    // where one exists. The Card Kingdom cart is the real CK total.
    let mut by: Vec<(&str, u32, u32, u32, u32, f64)> = Vec::new();
    for r in ["common", "uncommon", "rare", "mythic"] {
        let ls: Vec<&Line> = lines.iter().filter(|l| l.rarity == r).collect();
        if ls.is_empty() {
            continue;
        }
        let need = ls.iter().map(|l| l.need).sum();
        let have = ls.iter().map(|l| l.reservable()).sum();
        let ord = ls.iter().map(|l| l.ordered()).sum();
        let buy = ls.iter().map(|l| l.buy()).sum();
        let tcg = ls
            .iter()
            .map(|l| l.buy() as f64 * l.tcg_price.unwrap_or(0.0))
            .sum();
        by.push((r, need, have, ord, buy, tcg));
    }
    println!(
        "{:<9} {:>5} {:>5} {:>8} {:>5} {:>10}",
        "rarity", "need", "have", "ordered", "buy", "TCG mkt"
    );
    let mut t = (0, 0, 0, 0, 0.0);
    for (r, n, h, o, b, tc) in &by {
        println!("{r:<9} {n:>5} {h:>5} {o:>8} {b:>5} {:>10}", money(*tc));
        t = (t.0 + n, t.1 + h, t.2 + o, t.3 + b, t.4 + tc);
    }
    println!(
        "{:<9} {:>5} {:>5} {:>8} {:>5} {:>10}",
        "total",
        t.0,
        t.1,
        t.2,
        t.3,
        money(t.4)
    );
    let unpriced = lines
        .iter()
        .filter(|l| l.buy() > 0 && l.tcg_price.is_none())
        .count();
    if unpriced > 0 {
        println!("{unpriced} cards to buy have no TCGplayer price; the total leaves them out");
    }
    let elsewhere: u32 = lines
        .iter()
        .filter(|l| l.buy() > 0)
        .map(|l| (l.elsewhere.len() as u32).min(l.buy()))
        .sum();
    if elsewhere > 0 {
        println!(
            "{elsewhere} of the copies to buy are held by other decks, cubes or binders (elsewhere.txt)"
        );
    }
    let mut dear: Vec<&Line> = lines.iter().filter(|l| l.buy() > 0).collect();
    dear.sort_by(|a, b| {
        b.tcg_price
            .unwrap_or(0.0)
            .total_cmp(&a.tcg_price.unwrap_or(0.0))
    });
    println!("dearest to buy:");
    for l in dear.iter().take(8) {
        println!(
            "  {} × {} ({}) {}",
            l.buy(),
            l.name,
            l.rarity,
            l.tcg_price.map(money).unwrap_or("—".into())
        );
    }
    if !reserved {
        println!(
            "(not reserved: rerun with --reserve to have the cube take the free copies it lacks)"
        );
    }
    println!("→ {}", out.display());
}

fn read_names(args: &[String]) -> Result<Vec<String>, String> {
    let mut v = Vec::new();
    for a in args {
        if let Some(f) = a.strip_prefix('@') {
            let t = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
            for l in t.lines().map(str::trim).filter(|l| !l.is_empty()) {
                // Accept the export formats back: "2 Abbey Griffin [ISD]".
                let l = l
                    .split_once(' ')
                    .filter(|(q, _)| q.parse::<u32>().is_ok())
                    .map_or(l, |(_, r)| r);
                let l = l.split(" [").next().unwrap_or(l);
                v.push(l.to_lowercase());
            }
        } else {
            v.push(a.to_lowercase());
        }
    }
    Ok(v)
}

fn record(args: &[String]) -> Result<(), String> {
    let mut file = None;
    let mut status = "ordered".to_string();
    let mut only: Vec<String> = Vec::new();
    let mut dry = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--status" => status = it.next().ok_or("--status needs ordered or owned")?.clone(),
            "--only" => only.extend(it.by_ref().cloned()),
            "--dry-run" => dry = true,
            s if s.starts_with("--") => return Err(format!("unknown flag {s}")),
            s => file = Some(s.to_string()),
        }
    }
    if status != "ordered" && status != "owned" {
        return Err("--status is ordered or owned".into());
    }
    let only = read_names(&only)?;
    let file = file.ok_or("record needs the buylist.json plan wrote")?;
    let v: Value =
        serde_json::from_str(&std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?)
            .map_err(|e| format!("{file}: {e}"))?;
    let rows: Vec<&Value> = v["cards"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["buy"].as_u64().unwrap_or(0) > 0)
        .filter(|c| {
            let n = c["name"].as_str().unwrap_or_default().to_lowercase();
            let front = n.split(" // ").next().unwrap_or(&n).to_string();
            only.is_empty() || only.contains(&n) || only.contains(&front)
        })
        .collect();
    if !only.is_empty() && rows.len() < only.len() {
        eprintln!(
            "note: {} names given, {} match a card still to buy",
            only.len(),
            rows.len()
        );
    }
    // A set cube's buy list names its cube, which holds each copy from the moment it is recorded,
    // ordered or owned. A finished set's names none.
    let cube_id = v["cube_id"].as_i64();
    let total: u64 = rows.iter().map(|c| c["buy"].as_u64().unwrap()).sum();
    println!(
        "{} {total} copies of {} cards{}",
        if dry { "would record" } else { "recording" },
        rows.len(),
        cube_id
            .map(|id| format!(", held by cube {id}"))
            .unwrap_or_default()
    );
    if dry {
        for c in &rows {
            println!("  {} {}", c["buy"], c["name"].as_str().unwrap_or_default());
        }
        return Ok(());
    }
    let mut m = open()?;
    for c in rows {
        let name = c["name"].as_str().unwrap_or_default();
        let added = m.call(
            "add_copy",
            // A set cube buys non-foil; a finished set buys the finish its row names.
            json!({"printing_id": c["printing_id"], "qty": c["buy"],
                   "finish": c["finish"].as_str().unwrap_or("nonfoil")}),
        )?;
        let ids: Vec<i64> = added["copy_ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect();
        if status == "ordered" {
            for id in &ids {
                m.call(
                    "set_copy_status",
                    json!({"copy_id": id, "status": "ordered"}),
                )?;
            }
        }
        if let Some(cube) = cube_id
            && !ids.is_empty()
        {
            m.call("hold_cube_copies", json!({"id": cube, "copy_ids": ids}))?;
        }
        println!("  {} {name} → {status} {ids:?}", c["buy"]);
    }
    Ok(())
}

fn receive(args: &[String]) -> Result<(), String> {
    let [set] = args else {
        return Err("receive needs a set code".into());
    };
    let mut m = open()?;
    let rows = set_cube::search_all(&mut m, &format!("s:{set} status:ordered"))?;
    let mut ids: Vec<String> = rows
        .iter()
        .filter_map(|r| r["printing_id"].as_str().map(String::from))
        .collect();
    ids.sort();
    ids.dedup();
    let mut n = 0;
    for pid in ids {
        let card = m.call("get_card", json!({"printing_id": pid}))?;
        let name = card["name"]
            .as_str()
            .or(card["card"]["name"].as_str())
            .unwrap_or("?")
            .to_string();
        let copies = card["copies"]
            .as_array()
            .or(card["card"]["copies"].as_array())
            .cloned()
            .unwrap_or_default();
        for c in copies
            .iter()
            .filter(|c| c["status"].as_str() == Some("ordered"))
        {
            let id = c["copy_id"].as_i64().ok_or("copy without copy_id")?;
            m.call("set_copy_status", json!({"copy_id": id, "status": "owned"}))?;
            println!("  {name} copy {id} → owned");
            n += 1;
        }
    }
    println!(
        "{n} copies received; a cube that held them on order still holds them, and `plan {set} \
         --cube ID --reserve` has a cube take any it lacks"
    );
    Ok(())
}

/// Fill a store's cart from what `plan` wrote. Neither store takes an order from a link: this
/// gets the list onto the page, and the checkout stays the buyer's.
fn cart(args: &[String]) -> Result<(), String> {
    let [store, dir] = args else {
        return Err("cart needs a store (tcgplayer or ck) and the plan's directory".into());
    };
    let dir = PathBuf::from(dir);
    let read = |f: &str| std::fs::read_to_string(dir.join(f)).map_err(|e| format!("{f}: {e}"));
    let open = |url: &str| -> Result<(), String> {
        let ok = std::process::Command::new(if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        })
        .arg(url)
        .status()
        .map_err(|e| e.to_string())?
        .success();
        if ok {
            Ok(())
        } else {
            Err(format!("could not open {url}"))
        }
    };
    match store.as_str() {
        "tcgplayer" => {
            // Each link opens Mass Entry with its share of the list filled in; "Add to Cart" on
            // each page adds it. Several links because one link has a length limit.
            let urls: Vec<String> = read("tcgplayer-urls.txt")?
                .lines()
                .filter(|l| !l.is_empty())
                .map(String::from)
                .collect();
            for (i, u) in urls.iter().enumerate() {
                open(u)?;
                println!("opened Mass Entry {}/{}", i + 1, urls.len());
            }
            println!(
                "on each page: click the Batched Mass Entry bookmarklet (`mtg-set-cube bookmarklet`),"
            );
            println!("then Add to Cart. Without it one bad line refuses the whole list.");
            println!(
                "then run the cart's Cart Optimizer: Mass Entry picks listings, not the cheapest order."
            );
        }
        "ck" | "cardkingdom" => {
            let text = read("cardkingdom.txt")?;
            let mut pb = std::process::Command::new("pbcopy")
                .stdin(std::process::Stdio::piped())
                .spawn()
                .map_err(|e| format!("pbcopy: {e}"))?;
            std::io::Write::write_all(pb.stdin.as_mut().unwrap(), text.as_bytes())
                .map_err(|e| e.to_string())?;
            pb.wait().map_err(|e| e.to_string())?;
            open("https://www.cardkingdom.com/builder")?;
            println!(
                "{} lines copied; paste them into Deck Builder, search, then Add Items to Cart",
                text.lines().count()
            );
        }
        s => return Err(format!("unknown store {s:?}: tcgplayer or ck")),
    }
    Ok(())
}

/// `tcgplayer/mass-entry.js` as a `javascript:` URL, to save as a bookmark.
fn bookmarklet() -> Result<(), String> {
    const JS: &str = include_str!("../tcgplayer/mass-entry.js");
    // Comments go: in a javascript: URL a `//` comment would swallow the rest of the line,
    // and percent-encoding keeps the newlines that end them.
    let code: String = JS
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let mut url = String::from("javascript:");
    for b in code.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'('
            | b')'
            | b'*'
            | b'!' => url.push(b as char),
            _ => url.push_str(&format!("%{b:02X}")),
        }
    }
    println!("{url}");
    eprintln!("make a bookmark named \"Batched Mass Entry\" with the line above as its URL");
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let r = match args.split_first() {
        Some((c, _)) if c == "bookmarklet" => bookmarklet(),
        Some((c, rest)) if c == "new" => new(rest),
        Some((c, rest)) if c == "plan" => plan(rest),
        Some((c, rest)) if c == "finish" => finish(rest),
        Some((c, rest)) if c == "cart" => cart(rest),
        Some((c, rest)) if c == "record" => record(rest),
        Some((c, rest)) if c == "receive" => receive(rest),
        _ => Err("usage: mtg-set-cube new SET [--name NAME] [--counts C,U,R,M] [--double-dfcs | --double-dfcs-under PRICE]\n       \
                  mtg-set-cube plan SET --cube ID [--out DIR] [--counts C,U,R,M] [--rebuild] [--reserve] [--any-printing] [--double-dfcs | --double-dfcs-under PRICE]\n       \
                  mtg-set-cube finish SET [--out DIR] [--variants] [--finish nonfoil|foil|etched|any|each ...] [--no-basics]\n       \
                  mtg-set-cube record DIR/buylist.json [--status ordered|owned] [--only NAME... | @FILE] [--dry-run]\n       \
                  mtg-set-cube receive SET\n       \
                  mtg-set-cube cart tcgplayer|ck DIR\n       \
                  mtg-set-cube bookmarklet"
            .into()),
    };
    if let Err(e) = r {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
