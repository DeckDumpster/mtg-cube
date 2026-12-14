//! `mtg-cube-check mcp`: the `check_cube` tool over MCP stdio (newline-delimited JSON-RPC). It
//! fetches decks through a [`Source`] as the CLI's `pack --deck` and `pack --group` do and
//! answers with the text the CLI prints.

use std::io::{BufRead, Write};

use serde_json::{Value, json};

use crate::allocate;
use crate::cube::{self, Mode};
use crate::fetch::{self, Decks, Packs, Source};
use crate::{CREATURES, HIGH_MV, MAX_HIGH_MV, PACK_SPELLS, TWO_AND_THREE};

const PROTOCOL: &str = "2025-06-18";

/// Opens the site for one call.
pub type Open = dyn Fn() -> Result<Box<dyn Source>, String>;

/// What `allocate` does, with the pack shape it judges.
fn allocate_description() -> String {
    let (least, most) = (CREATURES.start(), CREATURES.end());
    let (low, high) = (TWO_AND_THREE.start(), TWO_AND_THREE.end());
    format!(
        "Mode `allocate` plans owned, unassigned copies across packs before any is saved: give \
         `group` or `cube` (saved packs, which hold their printings) and/or `plan`, not `deck_ids`. It answers one \
         line per pack (its picks of {PACK_SPELLS} spells, its eligible pool, whether the \
         {PACK_SPELLS}-spell shape can be met: {least}-{most} creatures, no MV 0, MV 2 and 3 \
         each at least 1 and {low}-{high} together, at most {MAX_HIGH_MV} at MV {HIGH_MV} or \
         more, one printing per card; rarity is left to `pack`) and a `FAIL allocation: ` line \
         for each printing wanted by more packs than it has owned, unassigned copies. `verbose` \
         adds the `reserve` and `shared` lines; `fill` chooses cards for each pack's open slots to \
         prove they can be filled."
    )
}

fn tool() -> Value {
    let mut tool = json!({
        "name": "check_cube",
        "description": "Check saved deckdumpster decks against the mtg-cube jumpstart rules. The checker fetches them itself and verifies each deck's lines_digest. Mode `pack` checks each deck as one jumpstart pack; identify the decks by exactly one of `deck_ids`, `group` and `cube`, each by id. It returns `ok`, or one `FAIL <rule>: <what is wrong>` line per broken rule; with more than one deck every line starts `deck <id> <name>: `. Modes `cube` and `copies` take `group` or `cube` and check its decks (a cube's: its packs) together. `cube` gives each deck `deck <id>: ok` or its `FAIL deck <id>: <rule>: ` lines, then the cube rules: `cube-copies` (no printing is used more times than it is owned), `cube-singleton` (a card whose min_rarity is rare or mythic is in at most one pack) and `cube-overlap` (an `overlap` line for each pair of packs sharing 3 or more nonbasic cards; a report, never a failure). `copies` runs `cube-copies` alone, for a partial or test group.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "mode": {"type": "string", "enum": ["pack", "cube", "copies", "allocate"]},
                "deck_ids": {"type": "array", "items": {"type": "integer"}, "description": "Saved deck ids."},
                "group": {"type": "integer", "description": "A deck group, by its id (as list_groups gives it, never its name): every deck in it."},
                "cube": {"type": "integer", "description": "A deckdumpster cube, by its id (as list_cubes gives it, never its name): every deck that is one of its packs."},
                "plan": {"type": "object"},
                "verbose": {"type": "boolean", "description": "allocate only: add a reserve line for each contested printing id and a shared line for each printing several packs take with a copy for each."},
                "fill": {"type": "boolean"}
            },
            "required": ["mode"],
            "additionalProperties": false
        }
    });
    let saved_modes = tool["description"].as_str().unwrap_or_default();
    tool["description"] = json!(format!("{saved_modes} {}", allocate_description()));
    let properties = &mut tool["inputSchema"]["properties"];
    properties["plan"]["description"] = json!(format!(
        "allocate only: {{\"packs\": [{{\"name\", \"queries\"?, \"deck\"?, \"picks\"?}}]}}. \
         `queries` are search_cards queries the checker runs over owned, unassigned copies to give \
         the pack its pool; `deck` loads a saved deck id as the pack; `picks` are printing ids, at \
         most {PACK_SPELLS} spells to a pack, never lands."
    ));
    properties["fill"]["description"] = json!(format!(
        "allocate only: choose cards, by printing id, for the slots a pack leaves open of its \
         {PACK_SPELLS} spells."
    ));
    tool
}

/// The saved packs a call identifies by `group` or `cube`, at most one of them. Each is an
/// integer id; a name is an owner-editable label and is refused.
fn named_packs(args: &Value) -> Result<Option<Packs>, String> {
    let id = |key: &str| {
        args.get(key)
            .filter(|v| !v.is_null())
            .map(|v| {
                v.as_i64().filter(|&id| id > 0).ok_or_else(|| {
                    format!(
                        "{key} must be a {key}'s integer id, as list_{key}s gives it, never its name"
                    )
                })
            })
            .transpose()
    };
    match (id("group")?, id("cube")?) {
        (Some(_), Some(_)) => Err("identify the packs by group or by cube, not both".to_string()),
        (Some(group), None) => Ok(Some(Packs::Group(group))),
        (None, Some(cube)) => Ok(Some(Packs::Cube(cube))),
        (None, None) => Ok(None),
    }
}

/// The decks a call names: exactly one of `deck_ids`, `group` and `cube`.
fn named_decks(args: &Value) -> Result<Decks, String> {
    let ids = args.get("deck_ids").filter(|v| !v.is_null());
    match (ids, named_packs(args)) {
        (Some(ids), Ok(None)) => ids
            .as_array()
            .and_then(|ids| ids.iter().map(Value::as_i64).collect())
            .map(Decks::Ids)
            .ok_or_else(|| "deck_ids must be an array of integers".to_string()),
        (None, Ok(Some(packs))) => Ok(Decks::Packs(packs)),
        (None, Err(e)) => Err(e),
        _ => Err("identify the decks by deck_ids, group or cube: exactly one".to_string()),
    }
}

/// The group or cube a `cube` or `copies` call names; it takes no `deck_ids`.
fn named_group(mode: &str, args: &Value) -> Result<Packs, String> {
    let ids = args.get("deck_ids").filter(|v| !v.is_null());
    match (ids, named_packs(args)?) {
        (None, Some(packs)) => Ok(packs),
        _ => Err(format!(
            "{mode} checks a group or cube: identify it by `group` or `cube`, without `deck_ids`"
        )),
    }
}

/// The exit code and text of an `allocate` call: it takes `group` or `cube`, `plan`, or both.
fn allocate(args: &Value, src: &dyn Source) -> Result<(i32, String), String> {
    let given = |key: &str| args.get(key).filter(|v| !v.is_null());
    if given("deck_ids").is_some() {
        return Err("allocate takes group or cube and/or plan, not deck_ids".to_string());
    }
    let group = named_packs(args)?;
    let plan = given("plan");
    if group.is_none() && plan.is_none() {
        return Err("allocate needs a group or cube and/or a plan".to_string());
    }
    let flag = |key: &str| {
        given(key).map_or(Ok(false), |v| {
            v.as_bool()
                .ok_or_else(|| format!("{key} must be a boolean"))
        })
    };
    let (verbose, fill) = (flag("verbose")?, flag("fill")?);
    let doc = fetch::allocation(src, group.as_ref(), plan)?;
    let plan = allocate::allocate_value(&doc, fill)?;
    Ok(allocate::render(&plan, verbose))
}

/// Runs one `check_cube` call: the verdict text and whether it is an error (a deck the checker
/// could not fetch or judge; a rule failure is a result).
pub fn check_cube(args: &Value, src: &dyn Source) -> (String, bool) {
    let checked = match args["mode"].as_str() {
        Some("pack") => named_decks(args).map(|decks| fetch::check_packs(src, decks)),
        Some("allocate") => allocate(args, src),
        name => match name.and_then(|name| Some((name, Mode::from_name(name)?))) {
            Some((name, mode)) => {
                named_group(name, args).map(|group| cube::check_group(src, mode, &group))
            }
            None => Err("mode must be `pack`, `cube`, `copies` or `allocate`".to_string()),
        },
    };
    match checked {
        Ok((code, text)) => (text, code == 2),
        Err(e) => (e, true),
    }
}

fn reply(id: &Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

/// The reply to one message; a notification (no `id`) gets none.
fn handle(msg: &Value, open: &Open) -> Option<Value> {
    let id = msg.get("id")?;
    let params = &msg["params"];
    Some(match msg["method"].as_str() {
        Some("initialize") => reply(
            id,
            json!({
                "protocolVersion": params["protocolVersion"].as_str().unwrap_or(PROTOCOL),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "mtg-cube-check", "version": env!("CARGO_PKG_VERSION")},
            }),
        ),
        Some("ping") => reply(id, json!({})),
        Some("tools/list") => reply(id, json!({"tools": [tool()]})),
        Some("tools/call") if params["name"] == "check_cube" => {
            let (text, is_error) = match open() {
                Ok(src) => check_cube(&params["arguments"], src.as_ref()),
                Err(e) => (e, true),
            };
            reply(
                id,
                json!({"content": [{"type": "text", "text": text}], "isError": is_error}),
            )
        }
        Some("tools/call") => error(id, -32602, "unknown tool"),
        _ => error(id, -32601, "method not found"),
    })
}

/// Serves requests from `input` until it closes. `open` is called once per tool call, so a
/// token Claude Code refreshed in between is picked up.
pub fn serve(input: impl BufRead, mut out: impl Write, open: &Open) -> Result<(), String> {
    for line in input.lines() {
        let line = line.map_err(|e| e.to_string())?;
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&msg, open),
            Err(e) => Some(error(&Value::Null, -32700, &format!("parse error: {e}"))),
        };
        if let Some(r) = response {
            writeln!(out, "{r}")
                .and_then(|_| out.flush())
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site::{Mcp, NOT_SIGNED_IN};
    use std::cell::Cell;
    use std::io::Cursor;
    use std::rc::Rc;

    /// A site no call should reach into.
    struct Unreached;

    impl Source for Unreached {
        fn list_group(&self, group: i64) -> Result<Vec<i64>, String> {
            panic!("listed {group}")
        }
        fn deck(&self, id: i64) -> Result<Value, String> {
            panic!("fetched {id}")
        }
        fn owned(&self, printing: &fetch::Printing) -> Result<u64, String> {
            panic!("counted {}", printing.id)
        }
        fn search(&self, q: &str) -> Result<Vec<Value>, String> {
            panic!("searched {q}")
        }
        fn lookup(&self, ids: &[&str]) -> Result<Vec<Value>, String> {
            panic!("looked up {ids:?}")
        }
    }

    fn call(args: Value) -> String {
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "check_cube", "arguments": args}})
        .to_string()
    }

    fn replies(input: &str) -> Vec<Value> {
        replies_with(input, &|| Ok(Box::new(Unreached)))
    }

    fn replies_with(input: &str, open: &Open) -> Vec<Value> {
        let mut out = Vec::new();
        serve(Cursor::new(input), &mut out, open).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn a_session_is_initialized_and_answers_ping() {
        let r = replies(concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"ping"}"#,
            "\n",
        ));
        assert_eq!(r.len(), 2, "the notification gets no reply: {r:?}");
        assert_eq!(r[0]["id"], 1);
        assert_eq!(r[0]["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(r[0]["result"]["capabilities"], json!({"tools": {}}));
        assert_eq!(r[0]["result"]["serverInfo"]["name"], "mtg-cube-check");
        assert_eq!(
            r[0]["result"]["serverInfo"]["version"],
            env!("CARGO_PKG_VERSION")
        );
        assert_eq!(r[1]["id"], 2);
        assert_eq!(r[1]["result"], json!({}));
    }

    #[test]
    fn tools_list_offers_check_cube_and_its_modes() {
        let r = replies(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
        let tools = r[0]["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1, "{tools:?}");
        assert_eq!(tools[0]["name"], "check_cube");
        assert!(
            tools[0]["description"]
                .as_str()
                .unwrap()
                .contains("fetches them itself and verifies each deck's lines_digest")
        );
        for rule in ["cube-copies", "cube-singleton", "cube-overlap"] {
            let description = tools[0]["description"].as_str().unwrap();
            assert!(description.contains(rule), "{rule}: {description}");
        }
        let schema = &tools[0]["inputSchema"];
        let modes = json!(["pack", "cube", "copies", "allocate"]);
        assert_eq!(schema["properties"]["mode"]["enum"], modes);
        assert_eq!(schema["properties"]["deck_ids"]["items"]["type"], "integer");
        assert_eq!(schema["properties"]["group"]["type"], "integer");
        assert_eq!(schema["properties"]["cube"]["type"], "integer");
        for (flag, kind) in [
            ("plan", "object"),
            ("verbose", "boolean"),
            ("fill", "boolean"),
        ] {
            assert_eq!(schema["properties"][flag]["type"], kind, "{flag}");
        }
        for named in ["plan", "fill"] {
            let text = schema["properties"][named]["description"].as_str().unwrap();
            assert!(
                text.contains("12 spells") && text.contains("printing id"),
                "{text}"
            );
        }
        assert_eq!(schema["additionalProperties"], json!(false));
    }

    #[test]
    fn no_sign_in_is_a_tool_error() {
        let r = replies_with(&call(json!({"mode": "pack", "deck_ids": [35]})), &|| {
            Mcp::Absent.token()?;
            unreachable!("there is no token")
        });
        assert_eq!(
            r[0]["result"],
            json!({"content": [{"type": "text", "text": NOT_SIGNED_IN}], "isError": true})
        );
    }

    #[test]
    fn the_site_is_opened_once_for_each_call() {
        let opens = Rc::new(Cell::new(0));
        let counted = Rc::clone(&opens);
        let one = call(json!({"mode": "pack"}));
        replies_with(&format!("{one}\n{one}\n"), &move || {
            counted.set(counted.get() + 1);
            Ok(Box::new(Unreached))
        });
        assert_eq!(opens.get(), 2);
    }

    #[test]
    fn arguments_that_do_not_identify_decks_are_tool_errors() {
        let neither = "identify the decks by deck_ids, group or cube: exactly one";
        let integers = "deck_ids must be an array of integers";
        let modes = "mode must be `pack`, `cube`, `copies` or `allocate`";
        let unplanned = "allocate needs a group or cube and/or a plan";
        let both = "identify the packs by group or by cube, not both";
        let group_id =
            "group must be a group's integer id, as list_groups gives it, never its name";
        let cube_id = "cube must be a cube's integer id, as list_cubes gives it, never its name";
        for (args, why) in [
            (json!({"deck_ids": [1]}), modes),
            (json!({"mode": "reserve", "group": 3}), modes),
            (json!({"mode": "allocate"}), unplanned),
            (
                json!({"mode": "allocate", "deck_ids": [1]}),
                "allocate takes group or cube and/or plan, not deck_ids",
            ),
            (json!({"mode": "allocate", "group": 3, "cube": 7}), both),
            (json!({"mode": "pack", "group": 3, "cube": 7}), both),
            (json!({"mode": "pack", "cube": "Test Cube"}), cube_id),
            (json!({"mode": "pack", "cube": "7"}), cube_id),
            (json!({"mode": "pack", "cube": 7.5}), cube_id),
            (json!({"mode": "pack", "cube": 0}), cube_id),
            (json!({"mode": "cube", "cube": "Test Cube"}), cube_id),
            (json!({"mode": "pack", "deck_ids": [1], "cube": 7}), neither),
            (
                json!({"mode": "allocate", "group": "Saved Packs"}),
                group_id,
            ),
            (
                json!({"mode": "allocate", "group": 3, "fill": "yes"}),
                "fill must be a boolean",
            ),
            (json!({"mode": "pack"}), neither),
            (
                json!({"mode": "pack", "deck_ids": [1], "group": 3}),
                neither,
            ),
            (json!({"mode": "pack", "deck_ids": []}), "deck_ids is empty"),
            (json!({"mode": "pack", "deck_ids": 1}), integers),
            (json!({"mode": "pack", "deck_ids": ["1"]}), integers),
            (json!({"mode": "pack", "group": "g"}), group_id),
            (json!({"mode": "copies", "group": -2}), group_id),
        ] {
            let r = replies(&call(args.clone()));
            assert_eq!(
                r[0]["result"],
                json!({"content": [{"type": "text", "text": why}], "isError": true}),
                "{args}"
            );
        }
    }

    #[test]
    fn allocate_answers_with_the_contested_printing_and_refuses_deck_ids() {
        use crate::recorded::{GIFT, PLAN_QUERY, Shelf};
        let pack = |name: &str| json!({"name": name, "queries": [PLAN_QUERY], "picks": [GIFT]});
        let plan = json!({"packs": [pack("Alpha"), pack("Beta")]});
        let asked = call(json!({"mode": "allocate", "plan": plan}));
        let refused = call(json!({"mode": "allocate", "deck_ids": [1]}));
        let r = replies_with(&format!("{asked}\n{refused}\n"), &|| {
            Ok(Box::new(Shelf::stocked(crate::recorded::pool())))
        });
        let text = r[0]["result"]["content"][0]["text"].as_str().unwrap();
        // A contested printing fails the plan; it is a result, not a tool error.
        assert_eq!(r[0]["result"]["isError"], json!(false), "{text}");
        let contested = format!("FAIL allocation: Alchemist's Gift ({GIFT}): 1 unassigned copy");
        assert!(text.lines().any(|l| l.starts_with(&contested)), "{text}");
        assert!(
            text.lines().any(|l| l.starts_with("Alpha: 1 of 12 picks,")),
            "{text}"
        );
        assert_eq!(r[1]["result"]["isError"], json!(true), "{}", r[1]);
    }

    /// The text of one successful `allocate` call over the recorded shelf, with deck 35 saved.
    fn allocated(mut args: Value) -> String {
        args["mode"] = json!("allocate");
        let r = replies_with(&call(args), &|| {
            let mut shelf = crate::recorded::Shelf::stocked(crate::recorded::pool());
            shelf.group = vec![crate::prod::deck(35)];
            Ok(Box::new(shelf))
        });
        assert_eq!(r[0]["result"]["isError"], json!(false), "{}", r[0]);
        let text = r[0]["result"]["content"][0]["text"].as_str().unwrap();
        text.to_string()
    }

    #[test]
    fn allocate_reads_the_group_and_each_flag() {
        use crate::recorded::{GIX, GROUP, PLAN_QUERY};
        let saved = "Clerics v4 (Jumpstart): 12 of 12 picks,";
        assert!(allocated(json!({"group": GROUP})).contains(saved));

        let pack = |name: &str| json!({"name": name, "queries": [PLAN_QUERY], "picks": [GIX]});
        let plan = json!({"packs": [pack("Alpha"), pack("Beta")]});
        let plain = allocated(json!({"plan": plan}));
        assert!(
            !plain.contains("shared ") && !plain.contains("filled"),
            "{plain}"
        );
        let verbose = allocated(json!({"plan": plan, "verbose": true}));
        assert!(
            verbose.contains(&format!("shared {GIX}: Alpha, Beta")),
            "{verbose}"
        );
        assert!(!verbose.contains("filled"), "{verbose}");
        let filled = allocated(json!({"plan": plan, "fill": true}));
        assert!(
            filled.contains("Alpha: 1 of 12 picks, 11 filled,"),
            "{filled}"
        );
        assert!(!filled.contains("shared "), "{filled}");
    }

    #[test]
    fn another_tool_is_unknown() {
        let r =
            replies(r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"nope"}}"#);
        assert_eq!(r[0]["error"]["code"], -32602);
    }

    #[test]
    fn initialize_without_a_version_gets_the_default() {
        let r = replies(r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#);
        assert_eq!(r[0]["result"]["protocolVersion"], PROTOCOL);
    }

    #[test]
    fn an_unknown_method_is_method_not_found() {
        let r = replies(r#"{"jsonrpc":"2.0","id":"a","method":"resources/list"}"#);
        assert_eq!(r[0]["id"], "a");
        assert_eq!(r[0]["error"]["code"], -32601);
    }

    #[test]
    fn a_line_that_is_not_json_is_a_parse_error_and_serving_continues() {
        let r = replies("nonsense\n\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"tools/list\"}\n");
        assert_eq!(r.len(), 2, "{r:?}");
        assert_eq!(r[0]["error"]["code"], -32700);
        assert_eq!(r[1]["id"], 2);
    }

    /// Backticked tokens of a markdown span.
    fn ticks(s: &str) -> Vec<&str> {
        s.split('`').skip(1).step_by(2).collect()
    }

    #[test]
    fn the_skill_names_only_arguments_and_modes_the_schema_offers() {
        let skill = include_str!("../../../skills/mtg-jumpstart-cube/SKILL.md");
        let schema = &tool()["inputSchema"];
        let props: Vec<&str> = schema["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let modes: Vec<&str> = schema["properties"]["mode"]["enum"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m.as_str().unwrap())
            .collect();

        // Every `mode: X` the skill writes is an enum value.
        for chunk in skill.split("`mode: ").skip(1) {
            let m = chunk.split('`').next().unwrap();
            assert!(
                modes.contains(&m),
                "SKILL.md names mode `{m}`; schema offers {modes:?}"
            );
        }
        // Every `key: ` argument written as `key: value` in a check_cube call is a property.
        for t in ticks(skill).into_iter().filter(|t| t.contains(": ")) {
            let key = t.split(": ").next().unwrap();
            if [
                "mode", "group", "deck_ids", "verbose", "fill", "site", "plan", "packs",
            ]
            .contains(&key)
            {
                assert!(props.contains(&key), "SKILL.md names argument `{key}`");
            }
        }
        // `picks` is a plan-pack field the skill documents; the plan schema describes it.
        assert!(skill.contains("`picks`"), "SKILL.md omits the picks field");
        assert!(
            schema["properties"]["plan"]["description"]
                .as_str()
                .unwrap()
                .contains("`picks`"),
            "the plan schema omits `picks`"
        );
        // The arguments paragraph lists exactly the schema's properties and modes.
        let start = skill
            .find("\n`check_cube` is a tool of this plugin's")
            .expect("SKILL.md lacks the checker paragraph");
        let args: Vec<&str> = ticks(&skill[start..])
            .into_iter()
            .take_while(|t| *t != "ok")
            .collect();
        for p in &props {
            assert!(
                args.contains(p),
                "SKILL.md's checker section omits argument `{p}`"
            );
        }
        for m in &modes {
            assert!(
                args.contains(m),
                "SKILL.md's checker section omits mode `{m}`"
            );
        }
        for a in &args {
            let known = props.contains(a)
                || modes.contains(a)
                || ["check_cube", "mtg-cube-check"].contains(a);
            assert!(
                known,
                "SKILL.md's checker section names `{a}`, not in the schema"
            );
        }
    }
}
