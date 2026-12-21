//! The plugin's skills against the recorded list of deckdumpster's `/mcp` tools.

use std::collections::BTreeMap;

use serde::Deserialize;

const SKILLS: [(&str, &str); 4] = [
    (
        "mtg-jumpstart-cube",
        include_str!("../../../skills/mtg-jumpstart-cube/SKILL.md"),
    ),
    (
        "mtg-order-sync",
        include_str!("../../../skills/mtg-order-sync/SKILL.md"),
    ),
    (
        "mtg-set-cube",
        include_str!("../../../skills/mtg-set-cube/SKILL.md"),
    ),
    (
        "mtg-set-finish",
        include_str!("../../../skills/mtg-set-finish/SKILL.md"),
    ),
];

/// The section whose bullets read `` - `tool` (`arg`, `arg`): purpose ``.
const SECTION: &str = "\n## The deckdumpster tools\n";

/// What a tool's name starts with: a backticked token of this form anywhere in the skill is
/// read as a deckdumpster tool.
const VERBS: [&str; 17] = [
    "add",
    "build",
    "hold",
    "remove",
    "search",
    "get",
    "list",
    "create",
    "update",
    "set",
    "release",
    "delete",
    "query",
    "collection",
    "validate",
    "import",
    "receive",
];

/// Each tool's input properties.
#[derive(Deserialize)]
struct Recorded {
    tools: BTreeMap<String, Vec<String>>,
}

fn recorded() -> Recorded {
    serde_json::from_str(include_str!("fixtures/deckdumpster-tools.json")).unwrap()
}

/// Backticked tokens of a markdown span.
fn ticks(s: &str) -> impl Iterator<Item = &str> {
    s.split('`').skip(1).step_by(2)
}

fn looks_like_a_tool(token: &str) -> bool {
    token.split_once('_').is_some_and(|(verb, rest)| {
        VERBS.contains(&verb)
            && !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_lowercase() || c == '_')
    })
}

fn bullets(skill: &str) -> Vec<&str> {
    let (_, after) = skill
        .split_once(SECTION)
        .expect("SKILL.md lacks the deckdumpster tools section");
    let section = after.split("\n## ").next().unwrap_or(after);
    section.lines().filter(|l| l.starts_with("- ")).collect()
}

/// The arguments between a bullet's parentheses: `none`, or backticked names split by commas.
fn arguments(listed: &str) -> Option<Vec<&str>> {
    if listed == "none" {
        return Some(Vec::new());
    }
    listed
        .split(", ")
        .map(|a| a.strip_prefix('`')?.strip_suffix('`'))
        .collect()
}

/// What is wrong with one bullet: its form, its tool, or an argument the tool does not take.
fn problems(bullet: &str, recorded: &Recorded) -> Vec<String> {
    let parts = bullet
        .strip_prefix("- `")
        .and_then(|rest| rest.split_once("` ("))
        .and_then(|(tool, rest)| Some((tool, arguments(rest.split_once("):")?.0)?)));
    let Some((tool, args)) = parts else {
        return vec![format!("malformed bullet: {bullet}")];
    };
    let Some(takes) = recorded.tools.get(tool) else {
        return vec![format!("deckdumpster has no tool `{tool}`")];
    };
    args.into_iter()
        .filter(|arg| !takes.iter().any(|t| t == arg))
        .map(|arg| format!("`{tool}` takes no argument `{arg}`; it takes {takes:?}"))
        .collect()
}

#[test]
fn the_skill_names_only_deckdumpster_tools_and_arguments_that_exist() {
    let recorded = recorded();

    // The check reports a tool and an argument that do not exist.
    let unknown = problems("- `get_nothing` (`id`): x", &recorded);
    assert_eq!(unknown, ["deckdumpster has no tool `get_nothing`"]);
    let wrong = problems("- `update_deck` (`id`, `group`): x", &recorded);
    assert!(
        wrong.len() == 1 && wrong[0].starts_with("`update_deck` takes no argument `group`"),
        "{wrong:?}"
    );
    for malformed in [
        "- `get_deck` takes `id`",
        "- `update_deck` (id, group): x",
        "- `update_deck` (`id`, group): x",
    ] {
        let found = problems(malformed, &recorded);
        assert!(
            found.len() == 1 && found[0].starts_with("malformed bullet"),
            "{malformed}: {found:?}"
        );
    }

    for (name, skill) in SKILLS {
        let bullets = bullets(skill);
        assert!(
            !bullets.is_empty(),
            "{name}: the tools section has no bullet"
        );
        let found: Vec<String> = bullets
            .iter()
            .flat_map(|b| problems(b, &recorded))
            .collect();
        assert!(found.is_empty(), "{name}: {found:#?}");

        let strangers: Vec<&str> = ticks(skill)
            .filter(|t| looks_like_a_tool(t) && !recorded.tools.contains_key(*t))
            .collect();
        assert!(
            strangers.is_empty(),
            "{name}: SKILL.md names tools deckdumpster lacks: {strangers:?}"
        );
    }
}
