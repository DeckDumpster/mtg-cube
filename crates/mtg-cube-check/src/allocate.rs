//! `check_cube` mode `allocate`: plan the owned, unassigned copies across the cube before any
//! pack is saved. `pack` mode sees one deck at a time, so one pack's picks can use up copies
//! another counts on; this takes every pack at once, and either each pick has a copy or the printing and
//! the packs competing for it are named.
//!
//! Input is the document [`crate::fetch::allocation`] builds. The unit is the printing id. A
//! saved pack holds its printings, which are in no unassigned count, so it competes for none.
//! Every other pick, and every card `fill` chooses, takes one unassigned copy; a printing wanted
//! by more packs than it has copies is contested, and its copies are reserved to the packs with
//! the fewest reservations so far, then by name.
//!
//! Each pack's twelve spells must be able to meet the shape `pack` mode judges, apart from
//! rarity, which a `search_cards` row cannot tell. Without `fill` nothing is invented: a pack is
//! only checked to be able to meet the shape from its picks and its own pool, and its open slots
//! are placed by count, so that pools running dry are reported. With `fill` each pack is given
//! cards for its open slots, all packs at once, from the copies the picks leave.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde_json::Value;

use crate::fetch::is_land;
use crate::pack::is_creature_type;
use crate::{CREATURES, Failure, HIGH_MV, Kind, MAX_HIGH_MV, PACK_SPELLS, TWO_AND_THREE};

const SLOTS: usize = PACK_SPELLS as usize;

#[derive(Debug)]
pub struct Plan {
    /// printing id -> the packs it is reserved to, in name order. Only contested printings
    /// appear.
    pub reservations: BTreeMap<String, Vec<String>>,
    /// printing id -> (unassigned copies, packs wanting one), for every contested printing.
    pub contested: BTreeMap<String, (usize, usize)>,
    /// printing id -> (unassigned copies, the packs wanting one), for every printing two or more
    /// packs want that has a copy for each.
    pub shared: BTreeMap<String, (usize, Vec<String>)>,
    pub failures: Vec<Failure>,
    /// Names of packs that are saved decks.
    pub saved: BTreeSet<String>,
    /// One entry per pack, by pack name.
    pub summary: Vec<PackSummary>,
}

#[derive(Debug)]
pub struct PackSummary {
    pub name: String,
    /// Spells the pack has room for.
    pub slots: usize,
    /// Printings the pack picks; a saved pack's spells are its picks.
    pub picks: usize,
    /// Printings `fill` chose for the pack (0 without it); never counted as picks.
    pub filled: usize,
    /// Spells in the pack's pool and picks that have an unassigned copy.
    pub pool: usize,
    /// Whether the picks can be made up to a pack that meets the shape.
    pub shape: bool,
    /// Contested printings reserved to this pack.
    pub reserved: usize,
    /// Slots the plan could not fill.
    pub short: usize,
    /// Contested printings the pack wants that are reserved to other packs: (printing, those
    /// packs), or the saved packs holding it when there is no copy to reserve.
    pub lost: Vec<(String, Vec<String>)>,
}

/// Printings named per pack in its line; `verbose` has the full reserve lines.
const LOST_SHOWN: usize = 2;

fn copies_word(n: usize) -> &'static str {
    if n == 1 { "copy" } else { "copies" }
}

/// The exit code and text of `plan`: 0 when nothing fails, 1 when a pick is contested, a shape
/// cannot be met or a slot cannot be filled.
pub fn render(plan: &Plan, verbose: bool) -> (i32, String) {
    let mut lines = Vec::new();
    if plan.reservations.is_empty() && plan.failures.is_empty() {
        let bare = plan
            .summary
            .iter()
            .filter(|s| s.picks == 0 && s.filled == 0)
            .count();
        let mut note = if bare == 0 {
            "nothing over-subscribed: no printing is wanted by more packs than it has unassigned \
             copies"
                .to_string()
        } else {
            format!(
                "nothing over-subscribed among picks ({bare} pack(s) have no picks; contention \
                 among their pools is not measured without fill)"
            )
        };
        if !plan.shared.is_empty() {
            note.push_str(&format!(
                "; {} printing(s) are wanted by more than one pack, each with a copy for every \
                 pack (verbose lists them)",
                plan.shared.len()
            ));
        }
        lines.push(note);
    }
    for s in &plan.summary {
        let filled = if s.filled > 0 {
            format!(", {} filled", s.filled)
        } else {
            String::new()
        };
        let mut line = format!(
            "{}: {} of {} picks{filled}, eligible pool of {}, shape {}, contested reserved {}, \
             short {}, lost {}",
            s.name,
            s.picks,
            s.slots,
            s.pool,
            if s.shape { "ok" } else { "unmet" },
            s.reserved,
            s.short,
            s.lost.len()
        );
        let mut lost: Vec<String> = s
            .lost
            .iter()
            .take(LOST_SHOWN)
            .map(|(printing, to)| {
                if to.is_empty() {
                    format!("{printing} has no copy")
                } else if to.iter().all(|t| plan.saved.contains(t)) {
                    format!("{printing} held by {}", to.join("+"))
                } else {
                    format!("{printing} to {}", to.join("+"))
                }
            })
            .collect();
        if s.lost.len() > LOST_SHOWN {
            lost.push(format!("+{} more", s.lost.len() - LOST_SHOWN));
        }
        if !lost.is_empty() {
            line.push_str(&format!(" ({})", lost.join(", ")));
        }
        lines.push(line);
    }
    if verbose {
        for (printing, packs) in &plan.reservations {
            let (copies, wanting) = plan.contested[printing];
            let to = if packs.is_empty() {
                "no pack".to_string()
            } else {
                packs.join(", ")
            };
            lines.push(format!(
                "reserve {printing}: {to} (contested: {copies} {}, {wanting} packs)",
                copies_word(copies)
            ));
        }
        for (printing, (copies, packs)) in &plan.shared {
            lines.push(format!(
                "shared {printing}: {} ({copies} {} unassigned, one for each, nothing reserved)",
                packs.join(", "),
                copies_word(*copies)
            ));
        }
    }
    lines.extend(plan.failures.iter().map(Failure::line));
    let failed = plan.failures.iter().any(|f| f.kind == Kind::Fail);
    if !failed {
        lines.push("ok".to_string());
    }
    (i32::from(failed), lines.join("\n"))
}

fn fail(message: String) -> Failure {
    Failure::new(Kind::Fail, "allocation", message)
}

/// The mana value groups the curve tells apart: 0, under 2, 2, 3, between, and [`HIGH_MV`] up.
const BUCKETS: usize = 6;
const ZERO: usize = 0;
const TWO: usize = 2;
const THREE: usize = 3;
const HIGH: usize = 5;

/// What the shape needs to know of a spell.
struct Spell<'a> {
    id: &'a str,
    name: &'a str,
    oracle: &'a str,
    /// 0 for a creature, 1 for any other spell.
    class: usize,
    bucket: usize,
}

impl<'a> Spell<'a> {
    fn from_row(id: &'a str, row: &'a Value) -> Result<Spell<'a>, String> {
        let field = |key: &str| {
            row[key]
                .as_str()
                .ok_or_else(|| format!("allocate: printing {id} has no {key}"))
        };
        let cmc = row["cmc"]
            .as_f64()
            .ok_or_else(|| format!("allocate: printing {id} has no cmc"))?;
        let bucket = match cmc {
            0.0 => ZERO,
            2.0 => TWO,
            3.0 => THREE,
            mv if mv >= HIGH_MV => HIGH,
            mv if mv < 2.0 => 1,
            _ => 4,
        };
        Ok(Spell {
            id,
            name: field("name")?,
            oracle: field("oracle_id")?,
            class: usize::from(!is_creature_type(field("type_line")?)),
            bucket,
        })
    }
}

/// Every way to split a pack over the mana value buckets that meets the curve.
fn bucket_profiles() -> Vec<[usize; BUCKETS]> {
    fn go(i: usize, left: usize, cur: &mut [usize; BUCKETS], out: &mut Vec<[usize; BUCKETS]>) {
        if i == BUCKETS - 1 {
            cur[i] = left;
            let low = (cur[TWO] + cur[THREE]) as u64;
            if cur[TWO] > 0
                && cur[THREE] > 0
                && TWO_AND_THREE.contains(&low)
                && left as u64 <= MAX_HIGH_MV
            {
                out.push(*cur);
            }
            return;
        }
        for n in 0..=left {
            cur[i] = n;
            go(i + 1, left - n, cur, out);
        }
    }
    let mut out = Vec::new();
    // No spell at mana value 0.
    go(ZERO + 1, SLOTS, &mut [0; BUCKETS], &mut out);
    out
}

/// How many selections one pack offers the search that places all packs.
const CANDIDATES: usize = 8;
const SEARCH_NODES: usize = 4000;

/// Up to [`CANDIDATES`] distinct sets of cards that fill the slots `picks` leave so that the
/// pack meets the shape: cards of `pool` with a copy left, no two printings of one card, the
/// least contested (`weight`: lower is freer) first. A pack that already meets the shape with no
/// slot open has the one empty set; one that cannot meet it has none.
fn solve_pack<'a>(
    picks: &[&Spell<'a>],
    pool: &[&Spell<'a>],
    copies: &BTreeMap<&str, usize>,
    weight: &BTreeMap<&str, f64>,
) -> Vec<Vec<&'a str>> {
    let mut taken: BTreeSet<&str> = BTreeSet::new();
    if picks.len() > SLOTS || !picks.iter().all(|s| taken.insert(s.oracle)) {
        return Vec::new();
    }
    let mut picked = [[0; BUCKETS]; 2];
    for spell in picks {
        picked[spell.class][spell.bucket] += 1;
    }
    if picked[0][ZERO] + picked[1][ZERO] > 0 {
        return Vec::new();
    }
    let weigh = |id: &str| weight.get(id).copied().unwrap_or(0.0);
    let mut free: Vec<&Spell> = pool
        .iter()
        .copied()
        .filter(|s| copies.get(s.id).copied().unwrap_or(0) > 0)
        .collect();
    free.sort_by(|a, b| weigh(a.id).total_cmp(&weigh(b.id)).then(a.id.cmp(b.id)));
    // cells[class][bucket]: the freest printing of each card not already in the pack.
    let mut cells: [[Vec<&'a str>; BUCKETS]; 2] = Default::default();
    for spell in free {
        if taken.insert(spell.oracle) {
            cells[spell.class][spell.bucket].push(spell.id);
        }
    }
    let creatures: usize = picked[0].iter().sum();
    let mut found: BTreeMap<Vec<&'a str>, f64> = BTreeMap::new();
    for profile in bucket_profiles() {
        // The slots each bucket has open, and the fewest and most creatures that can take them.
        let mut open = [0; BUCKETS];
        let mut least = [0; BUCKETS];
        let mut most = [0; BUCKETS];
        let possible = (0..BUCKETS).all(|b| {
            let Some(n) = profile[b].checked_sub(picked[0][b] + picked[1][b]) else {
                return false;
            };
            open[b] = n;
            least[b] = n.saturating_sub(cells[1][b].len());
            most[b] = n.min(cells[0][b].len());
            least[b] <= most[b]
        });
        if !possible {
            continue;
        }
        for total in CREATURES {
            let Some(wanted) = (total as usize).checked_sub(creatures) else {
                continue;
            };
            if wanted < least.iter().sum() || wanted > most.iter().sum() {
                continue;
            }
            // Each bucket's cost is convex in its creatures, so taking the cheapest next
            // creature each time gives the least contested split.
            let mut take = least;
            for _ in take.iter().sum()..wanted {
                let dearer = |b: usize| {
                    weigh(cells[0][b][take[b]]) - weigh(cells[1][b][open[b] - take[b] - 1])
                };
                let cheapest = (0..BUCKETS)
                    .filter(|&b| take[b] < most[b])
                    .min_by(|&a, &b| dearer(a).total_cmp(&dearer(b)));
                if let Some(b) = cheapest {
                    take[b] += 1;
                }
            }
            let mut cards: Vec<&'a str> = (0..BUCKETS)
                .flat_map(|b| {
                    let creature = cells[0][b][..take[b]].iter();
                    creature.chain(&cells[1][b][..open[b] - take[b]]).copied()
                })
                .collect();
            cards.sort();
            let cost = cards.iter().map(|id| weigh(id)).sum();
            found.insert(cards, cost);
        }
    }
    let mut found: Vec<(Vec<&'a str>, f64)> = found.into_iter().collect();
    // A stable sort: equal costs stay in printing id order.
    found.sort_by(|a, b| a.1.total_cmp(&b.1));
    found.truncate(CANDIDATES);
    found.into_iter().map(|(cards, _)| cards).collect()
}

/// One pack as the plan reads it.
struct Pack<'a> {
    name: String,
    saved: bool,
    held: BTreeSet<&'a str>,
    /// The printings a saved deck has more than one copy of: (printing, copies).
    doubled: Vec<(&'a str, u64)>,
    picks: Vec<Spell<'a>>,
    /// The spells with an unassigned copy among its pool and picks.
    pool: Vec<Spell<'a>>,
}

impl<'a> Pack<'a> {
    fn picks(&self) -> Vec<&Spell<'a>> {
        self.picks.iter().collect()
    }

    fn pool(&self) -> Vec<&Spell<'a>> {
        self.pool.iter().collect()
    }

    fn picked(&self, id: &str) -> bool {
        self.picks.iter().any(|s| s.id == id)
    }

    fn open(&self) -> usize {
        SLOTS - self.picks.len()
    }

    /// Whether the picks can be made up to the shape from the pool, were no other pack there.
    fn can_meet_shape(&self) -> bool {
        if !self.doubled.is_empty() {
            return false;
        }
        let alone = self.pool.iter().map(|s| (s.id, 1)).collect();
        !solve_pack(&self.picks(), &self.pool(), &alone, &BTreeMap::new()).is_empty()
    }
}

struct Search<'a, 'b> {
    packs: &'b [Pack<'a>],
    weight: &'b BTreeMap<&'a str, f64>,
    nodes: usize,
}

impl<'a> Search<'a, '_> {
    fn solve(&self, p: usize, left: &BTreeMap<&str, usize>) -> Vec<Vec<&'a str>> {
        let pack = &self.packs[p];
        solve_pack(&pack.picks(), &pack.pool(), left, self.weight)
    }

    /// Depth-first over each pack's candidate selections, within a node budget.
    fn place(
        &mut self,
        order: &[usize],
        left: &mut BTreeMap<&'a str, usize>,
        filled: &mut BTreeMap<usize, Vec<&'a str>>,
    ) -> bool {
        let Some((&p, rest)) = order.split_first() else {
            return true;
        };
        for cards in self.solve(p, left) {
            if self.nodes == 0 {
                return false;
            }
            self.nodes -= 1;
            take(left, &cards);
            filled.insert(p, cards.clone());
            if self.place(rest, left, filled) {
                return true;
            }
            filled.remove(&p);
            for card in &cards {
                *left.entry(card).or_default() += 1;
            }
        }
        false
    }
}

fn take<'a>(left: &mut BTreeMap<&'a str, usize>, cards: &[&'a str]) {
    for card in cards {
        let n = left.entry(card).or_default();
        *n = n.saturating_sub(1);
    }
}

/// Fills the open slots of the packs `order_of` from the copies `left`. Packs are placed
/// tightest pool first, each taking its least contested selection; when that strands a pack the
/// search backs up and tries the packs' other selections. Returns each placed pack's cards and
/// the packs no search could place.
fn plan_skeletons<'a>(
    order_of: &[usize],
    packs: &[Pack<'a>],
    left: &BTreeMap<&'a str, usize>,
) -> (BTreeMap<usize, Vec<&'a str>>, Vec<usize>) {
    // Contested printings are those many packs' pools hold relative to the copies left.
    let mut weight: BTreeMap<&str, f64> = BTreeMap::new();
    for &p in order_of {
        for spell in &packs[p].pool {
            *weight.entry(spell.id).or_default() += 1.0;
        }
    }
    for (id, w) in weight.iter_mut() {
        *w /= left.get(id).copied().unwrap_or(0).max(1) as f64;
    }
    let mut tight = order_of.to_vec();
    tight.sort_by_key(|&p| (packs[p].pool.len(), p));

    let mut search = Search {
        packs,
        weight: &weight,
        nodes: SEARCH_NODES,
    };
    let mut filled = BTreeMap::new();
    if search.place(&tight, &mut left.clone(), &mut filled) {
        return (filled, Vec::new());
    }
    // No complete placement: report the packs a plain greedy pass cannot place.
    let mut left = left.clone();
    let mut filled = BTreeMap::new();
    let mut unsolved = Vec::new();
    for &p in &tight {
        match search.solve(p, &left).into_iter().next() {
            Some(cards) => {
                take(&mut left, &cards);
                filled.insert(p, cards);
            }
            None => unsolved.push(p),
        }
    }
    unsolved.sort();
    (filled, unsolved)
}

/// Why no cards from its pool make the pack meet the shape.
fn skeleton_shortfall(pack: &Pack) -> String {
    let at = |spells: &[Spell], wanted: fn(usize) -> bool| {
        spells.iter().filter(|s| wanted(s.bucket)).count()
    };
    let mut gaps = Vec::new();
    for (id, n) in &pack.doubled {
        let card = pack.picks.iter().find(|s| s.id == *id);
        let card = card.map_or(*id, |s| s.name);
        gaps.push(format!("has {n} copies of {card}"));
    }
    let mut seen: BTreeMap<&str, &str> = BTreeMap::new();
    for spell in &pack.picks {
        if seen.insert(spell.oracle, spell.name).is_some() {
            gaps.push(format!("picks two printings of {}", spell.name));
        }
    }
    let zero = at(&pack.picks, |b| b == ZERO);
    if zero > 0 {
        gaps.push(format!("{zero} picks at MV 0 (want none)"));
    }
    let high = at(&pack.picks, |b| b == HIGH);
    if high as u64 > MAX_HIGH_MV {
        gaps.push(format!(
            "{high} picks at MV {HIGH_MV} or more (want at most {MAX_HIGH_MV})"
        ));
    }
    let creature_picks = pack.picks.iter().filter(|s| s.class == 0).count();
    if creature_picks as u64 > *CREATURES.end() {
        gaps.push(format!(
            "{creature_picks} creature picks (want at most {})",
            CREATURES.end()
        ));
    }
    // What the picks and the pool hold between them, one of each card.
    let mut cards: BTreeMap<&str, &Spell> = BTreeMap::new();
    for spell in pack.pool.iter().chain(&pack.picks) {
        if spell.bucket != ZERO {
            cards.insert(spell.oracle, spell);
        }
    }
    let count = |wanted: &dyn Fn(&Spell) -> bool| cards.values().filter(|s| wanted(s)).count();
    let creatures = count(&|s| s.class == 0);
    if (creatures as u64) < *CREATURES.start() {
        gaps.push(format!(
            "needs at least {} creatures, has {creatures}",
            CREATURES.start()
        ));
    }
    let others = count(&|s| s.class == 1);
    let fewest_others = SLOTS - *CREATURES.end() as usize;
    if others < fewest_others {
        gaps.push(format!(
            "needs at least {fewest_others} noncreature spells, has {others}"
        ));
    }
    let two = count(&|s| s.bucket == TWO);
    let three = count(&|s| s.bucket == THREE);
    if two == 0 || three == 0 || ((two + three) as u64) < *TWO_AND_THREE.start() {
        gaps.push(format!(
            "needs MV 2 and MV 3, at least {} together, has {two} and {three}",
            TWO_AND_THREE.start()
        ));
    }
    if cards.len() < SLOTS {
        gaps.push(format!("needs {SLOTS} cards, has {}", cards.len()));
    }
    if gaps.is_empty() {
        gaps.push("no combination meets the creature count and the curve together".to_string());
    }
    format!(
        "{} cannot meet the pack shape from its picks and the cards it is eligible for: {}",
        pack.name,
        gaps.join("; ")
    )
}

/// Give pack `start` one more card, moving other packs' cards to alternatives where needed.
fn augment<'a>(
    start: usize,
    eligible: &[Vec<&'a str>],
    copies: &BTreeMap<&str, usize>,
    held: &mut [BTreeSet<&'a str>],
    users: &mut BTreeMap<&'a str, BTreeSet<usize>>,
) -> bool {
    // BFS over packs; edge p -> q when p wants a card (not held) that q holds and p cannot get free.
    let mut prev: BTreeMap<usize, (usize, &'a str)> = BTreeMap::new(); // pack -> (from pack, card taken from it)
    let mut seen = BTreeSet::from([start]);
    let mut queue = VecDeque::from([start]);
    while let Some(p) = queue.pop_front() {
        for &c in &eligible[p] {
            if held[p].contains(c) {
                continue;
            }
            let used = users.get(c).map_or(0, BTreeSet::len);
            if used < copies[c] {
                // Free copy: p takes it; each pack on the path back hands over what its
                // predecessor wanted and takes the next link in turn.
                let (mut cur, mut card) = (p, c);
                loop {
                    held[cur].insert(card);
                    users.entry(card).or_default().insert(cur);
                    match prev.get(&cur) {
                        Some(&(from, taken)) => {
                            held[cur].remove(taken);
                            if let Some(holders) = users.get_mut(taken) {
                                holders.remove(&cur);
                            }
                            cur = from;
                            card = taken;
                        }
                        None => return true,
                    }
                }
            }
            for &q in users.get(c).into_iter().flatten() {
                if seen.insert(q) {
                    prev.insert(q, (p, c));
                    queue.push_back(q);
                }
            }
        }
    }
    false
}

/// Places each pack's open slots by count, one copy to a slot, from the copies `left`; a pack
/// that cannot fill them is a failure naming what it could use and who else uses it. Returns
/// each pack's slots left short.
fn place_open_slots(
    packs: &[Pack],
    placeable: &[bool],
    left: &BTreeMap<&str, usize>,
    failures: &mut Vec<Failure>,
) -> Vec<usize> {
    let eligible: Vec<Vec<&str>> = packs
        .iter()
        .zip(placeable)
        .map(|(pack, &placeable)| {
            let oracles: BTreeSet<&str> = pack.picks.iter().map(|s| s.oracle).collect();
            pack.pool
                .iter()
                .filter(|s| placeable && !pack.picked(s.id) && !oracles.contains(s.oracle))
                .map(|s| s.id)
                .filter(|id| left[id] > 0)
                .collect()
        })
        .collect();
    let mut held: Vec<BTreeSet<&str>> = vec![BTreeSet::new(); packs.len()];
    let mut users: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    // Scarcest pool first; ties by name (the pack index is its name's rank).
    let mut scarcest: Vec<usize> = (0..packs.len()).collect();
    scarcest.sort_by_key(|&p| (eligible[p].len(), p));
    for p in scarcest {
        while placeable[p] && held[p].len() < packs[p].open() {
            if !augment(p, &eligible, left, &mut held, &mut users) {
                break;
            }
        }
    }
    let short: Vec<usize> = (0..packs.len())
        .map(|p| packs[p].open() - held[p].len())
        .collect();
    for p in 0..packs.len() {
        if !placeable[p] || short[p] == 0 {
            continue;
        }
        // Everything the stuck pack could displace: walk cards it wants and the packs holding
        // them.
        let mut seen_packs = BTreeSet::from([p]);
        let mut spoken_for: BTreeSet<&str> = BTreeSet::new();
        let mut queue = VecDeque::from([p]);
        while let Some(q) = queue.pop_front() {
            for &c in &eligible[q] {
                if held[q].contains(c) {
                    continue;
                }
                spoken_for.insert(c);
                for &r in users.get(c).into_iter().flatten() {
                    if seen_packs.insert(r) {
                        queue.push_back(r);
                    }
                }
            }
        }
        let cards: Vec<String> = spoken_for
            .iter()
            .map(|c| format!("{c} ({} unpicked)", left[c]))
            .collect();
        let competing: Vec<&str> = seen_packs
            .iter()
            .filter(|&&q| q != p)
            .map(|&q| packs[q].name.as_str())
            .collect();
        let why = if cards.is_empty() {
            "it has no other card to take".to_string()
        } else if competing.is_empty() {
            format!(
                "the cards it can use are all spoken for: {}; no other pack competes for them",
                cards.join(", ")
            )
        } else {
            format!(
                "the cards it can use are all spoken for: {}; competing packs: {}",
                cards.join(", "),
                competing.join(", ")
            )
        };
        failures.push(fail(format!(
            "{} is {} card(s) short of {SLOTS} even with every copy reassigned; {why}",
            packs[p].name, short[p]
        )));
    }
    short
}

/// The strings of a pack's `key` in the allocation document.
fn listed<'a>(pack: &'a Value, key: &str) -> Result<BTreeSet<&'a str>, String> {
    match &pack[key] {
        Value::Null => Ok(BTreeSet::new()),
        list => list
            .as_array()
            .and_then(|list| list.iter().map(Value::as_str).collect())
            .ok_or_else(|| format!("allocate: `{key}` must be an array of printing ids")),
    }
}

fn read_pack<'a>(
    name: String,
    pack: &'a Value,
    copies: &BTreeMap<&str, usize>,
) -> Result<Pack<'a>, String> {
    let mut rows: BTreeMap<&str, &Value> = BTreeMap::new();
    for row in pack["eligible"]
        .as_array()
        .ok_or("allocate: a pack lacks `eligible`")?
    {
        let id = row["printing_id"]
            .as_str()
            .ok_or("allocate: an eligible row has no printing_id")?;
        rows.entry(id).or_insert(row);
    }
    let picked = listed(pack, "picks")?;
    let mut picks = Vec::new();
    for &id in &picked {
        let row = rows.get(id).ok_or_else(|| {
            format!("allocate: {name} picks {id}, which is not a printing deckdumpster knows")
        })?;
        if is_land(row) {
            return Err(format!(
                "allocate: {name} picks {id}, a land; picks are the {SLOTS} spells only, never \
                 lands"
            ));
        }
        picks.push(Spell::from_row(id, row)?);
    }
    if picks.len() > SLOTS {
        return Err(format!(
            "allocate: {name} has {} picks for {SLOTS} slots; picks are the {SLOTS} spells only, \
             never lands",
            picks.len()
        ));
    }
    let pool = rows
        .iter()
        .filter(|(id, row)| !is_land(row) && copies.get(*id).copied().unwrap_or(0) > 0)
        .map(|(id, row)| Spell::from_row(id, row))
        .collect::<Result<_, _>>()?;
    let doubled = pack["doubled"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, n)| {
            let n = n.as_u64().ok_or("allocate: `doubled` counts copies")?;
            Ok((id.as_str(), n))
        })
        .collect::<Result<_, String>>()?;
    Ok(Pack {
        doubled,
        saved: pack["saved"].as_bool().unwrap_or(false),
        held: listed(pack, "held")?,
        name,
        picks,
        pool,
    })
}

/// The plan for one allocation document; with `fill`, cards are chosen for open slots. An `Err`
/// is a document no plan can be made of, such as a land among the picks.
pub fn allocate_value(doc: &Value, fill: bool) -> Result<Plan, String> {
    let mut copies: BTreeMap<&str, usize> = BTreeMap::new();
    for (id, n) in doc["unassigned"]
        .as_object()
        .ok_or("allocate: `unassigned` must be an object of printing id -> copies")?
    {
        let n = n
            .as_u64()
            .ok_or_else(|| format!("allocate: copies of {id} is not a number"))?;
        copies.insert(id, n as usize);
    }
    // Packs are taken in name order, so the result does not depend on their order in the input.
    let mut named: Vec<(String, &Value)> = doc["packs"]
        .as_array()
        .ok_or("allocate: `packs` must be an array")?
        .iter()
        .map(|p| {
            let name = p["name"].as_str().ok_or("allocate: a pack lacks `name`")?;
            Ok((name.to_string(), p))
        })
        .collect::<Result<_, String>>()?;
    named.sort_by(|a, b| a.0.cmp(&b.0));
    if let Some(w) = named.windows(2).find(|w| w[0].0 == w[1].0) {
        return Err(format!("allocate: two packs are named {}", w[0].0));
    }
    let packs: Vec<Pack> = named
        .into_iter()
        .map(|(name, p)| read_pack(name, p, &copies))
        .collect::<Result<_, _>>()?;

    // The copies the picks leave, and a zero for each printing with none.
    let mut left: BTreeMap<&str, usize> = copies.clone();
    for pack in &packs {
        for spell in &pack.picks {
            let n = left.entry(spell.id).or_default();
            if !pack.held.contains(spell.id) {
                *n = n.saturating_sub(1);
            }
        }
    }

    let mut failures = Vec::new();
    let mut shape: Vec<bool> = packs.iter().map(Pack::can_meet_shape).collect();
    for (pack, _) in packs.iter().zip(&shape).filter(|(_, ok)| !**ok) {
        failures.push(fail(skeleton_shortfall(pack)));
    }
    let mut filled: Vec<Vec<&str>> = vec![Vec::new(); packs.len()];
    let short = if fill {
        let order: Vec<usize> = (0..packs.len()).filter(|&p| shape[p]).collect();
        let (placed, unsolved) = plan_skeletons(&order, &packs, &left);
        for (p, cards) in placed {
            filled[p] = cards;
        }
        for p in unsolved {
            shape[p] = false;
            failures.push(fail(format!(
                "{} can meet the pack shape alone but not with the copies left once the picks \
                 and the other packs are placed",
                packs[p].name
            )));
        }
        (0..packs.len())
            .map(|p| if shape[p] { 0 } else { packs[p].open() })
            .collect()
    } else {
        let mut short = place_open_slots(&packs, &shape, &left, &mut failures);
        for p in (0..packs.len()).filter(|&p| !shape[p]) {
            short[p] = packs[p].open();
        }
        short
    };

    // A printing is contested when more packs picked it or were filled with it than it has
    // unassigned copies. Eligibility alone never counts, and a held printing takes none.
    let mut demand: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (p, pack) in packs.iter().enumerate() {
        let planned = pack.picks.iter().map(|s| s.id);
        let planned = planned.filter(|id| !pack.held.contains(id));
        for id in planned.chain(filled[p].iter().copied()) {
            demand.entry(id).or_default().push(p);
        }
    }
    let names =
        |ps: &[usize]| -> Vec<String> { ps.iter().map(|&p| packs[p].name.clone()).collect() };
    let owned = |id: &str| copies.get(id).copied().unwrap_or(0);
    let shared = demand
        .iter()
        .filter(|(id, ps)| ps.len() >= 2 && ps.len() <= owned(id))
        .map(|(id, ps)| (id.to_string(), (owned(id), names(ps))))
        .collect();
    demand.retain(|id, ps| ps.len() > owned(id));

    let mut summary: Vec<PackSummary> = packs
        .iter()
        .enumerate()
        .map(|(p, pack)| PackSummary {
            name: pack.name.clone(),
            slots: SLOTS,
            picks: pack.picks.len(),
            filled: filled[p].len(),
            pool: pack.pool.len(),
            shape: shape[p],
            reserved: 0,
            short: short[p],
            lost: Vec::new(),
        })
        .collect();
    let mut reservations = BTreeMap::new();
    let mut contested = BTreeMap::new();
    for (&id, wanting) in &demand {
        // Each copy goes to the wanting pack with the fewest reservations so far, then by name,
        // so no pack is favoured by where it sits.
        let mut to: Vec<usize> = wanting.clone();
        to.sort_by_key(|&p| (summary[p].reserved, p));
        to.truncate(owned(id));
        to.sort();
        for &p in &to {
            summary[p].reserved += 1;
        }
        let holders: Vec<&str> = packs
            .iter()
            .filter(|pack| pack.held.contains(id))
            .map(|pack| pack.name.as_str())
            .collect();
        for &p in wanting.iter().filter(|p| !to.contains(p)) {
            let instead = if to.is_empty() {
                holders.iter().map(|h| h.to_string()).collect()
            } else {
                names(&to)
            };
            summary[p].lost.push((id.to_string(), instead));
        }
        let card = packs[wanting[0]]
            .picks
            .iter()
            .chain(&packs[wanting[0]].pool)
            .find(|s| s.id == id)
            .map_or(id, |s| s.name);
        let reserved_to = if to.is_empty() {
            "no pack".to_string()
        } else {
            names(&to).join(", ")
        };
        let held: String = holders.iter().map(|h| format!("; held by {h}")).collect();
        failures.push(fail(format!(
            "{card} ({id}): {} unassigned {} for {} planned pack(s) ({}); reserved to \
             {reserved_to}{held}",
            owned(id),
            copies_word(owned(id)),
            wanting.len(),
            names(wanting).join(", ")
        )));
        contested.insert(id.to_string(), (owned(id), wanting.len()));
        reservations.insert(id.to_string(), names(&to));
    }
    Ok(Plan {
        reservations,
        contested,
        shared,
        failures,
        saved: packs
            .iter()
            .filter(|p| p.saved)
            .map(|p| p.name.clone())
            .collect(),
        summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fetch::allocation;
    use crate::prod;
    use crate::recorded::{self, GIFT, GIX, GROUP, MOOR, PLAN_QUERY, Shelf, id_of};
    use serde_json::Value;
    use serde_json::json;

    /// A plan pack that searches the whole pool and picks `picks`.
    fn pack(name: &str, picks: &[&str]) -> Value {
        json!({"name": name, "queries": [PLAN_QUERY], "picks": picks})
    }

    fn solve(
        shelf: &Shelf,
        group: Option<&str>,
        packs: &[Value],
        fill: bool,
    ) -> Result<Plan, String> {
        let plan = json!({"packs": packs});
        let group = group.map(|g| crate::fetch::Packs::Group(g.into()));
        let doc = allocation(shelf, group.as_ref(), Some(&plan))?;
        allocate_value(&doc, fill)
    }

    fn planned(shelf: &Shelf, packs: &[Value]) -> Plan {
        solve(shelf, None, packs, false).unwrap()
    }

    fn fail_lines(text: &str) -> Vec<&str> {
        text.lines()
            .filter(|l| l.starts_with("FAIL allocation: "))
            .collect()
    }

    fn messages(plan: &Plan) -> Vec<&str> {
        plan.failures.iter().map(|f| f.message.as_str()).collect()
    }

    fn with_qty(printing: &str, qty: u64) -> Vec<Value> {
        let mut rows = recorded::pool();
        for row in rows.iter_mut().filter(|r| r["printing_id"] == printing) {
            row["qty"] = json!(qty);
        }
        rows
    }

    #[test]
    fn two_planned_packs_picking_one_unassigned_copy_report_it_contested() {
        let shelf = Shelf::stocked(recorded::pool());
        let plan = planned(&shelf, &[pack("Alpha", &[GIFT]), pack("Beta", &[GIFT])]);
        assert_eq!(plan.contested[GIFT], (1, 2));
        assert_eq!(plan.reservations[GIFT].len(), 1, "{:?}", plan.reservations);
        let (code, text) = render(&plan, false);
        assert_eq!(code, 1, "{text}");
        let lines = fail_lines(&text);
        assert_eq!(lines.len(), 1, "{text}");
        for part in [
            GIFT,
            "Alchemist's Gift",
            "1 unassigned copy",
            "Alpha",
            "Beta",
        ] {
            assert!(lines[0].contains(part), "{part}: {text}");
        }
        assert!(!text.lines().any(|l| l == "ok"), "{text}");
    }

    #[test]
    fn an_ordered_copy_is_not_planned() {
        let mut shelf = Shelf::stocked(recorded::pool());
        let mut ordered = shelf
            .stock
            .iter()
            .find(|r| r["printing_id"] == GIFT)
            .unwrap()
            .clone();
        ordered["status"] = json!("ordered");
        ordered["qty"] = json!(1);
        shelf.stock.push(ordered);
        let plan = planned(&shelf, &[pack("Alpha", &[GIFT]), pack("Beta", &[GIFT])]);
        assert_eq!(
            plan.contested.get(GIFT),
            Some(&(1, 2)),
            "shared: {:?}",
            plan.shared.get(GIFT)
        );
    }

    #[test]
    fn a_printing_with_a_copy_for_each_pack_is_shared_not_contested() {
        let shelf = Shelf::stocked(with_qty(GIFT, 2));
        let plan = planned(&shelf, &[pack("Alpha", &[GIFT]), pack("Beta", &[GIFT])]);
        assert!(plan.failures.is_empty(), "{:?}", messages(&plan));
        assert!(plan.contested.is_empty() && plan.reservations.is_empty());
        let (code, text) = render(&plan, true);
        assert_eq!(code, 0, "{text}");
        let shared = format!("shared {GIFT}: Alpha, Beta (2 copies unassigned");
        assert!(text.lines().any(|l| l.starts_with(&shared)), "{text}");
        assert!(!text.lines().any(|l| l.starts_with("reserve ")), "{text}");
        assert!(!render(&plan, false).1.contains("shared "));
    }

    /// A shelf where the query `is:foil` sees only the foil row of Priest of Gix.
    fn narrow_shelf() -> Shelf {
        let mut shelf = Shelf::stocked(recorded::pool());
        let foil = recorded::pool()
            .into_iter()
            .filter(|r| r["printing_id"] == GIX && r["finish"] == "foil");
        shelf.queries.insert(
            "(is:foil) is:unassigned status:owned".to_string(),
            foil.collect(),
        );
        shelf
    }

    #[test]
    fn copies_sum_over_finish_rows() {
        let rows = recorded::pool();
        let finishes: Vec<(&Value, &Value)> = rows
            .iter()
            .filter(|r| r["printing_id"] == GIX)
            .map(|r| (&r["finish"], &r["qty"]))
            .collect();
        assert_eq!(finishes.len(), 2, "{finishes:?}");
        let shelf = Shelf::stocked(rows);
        let plan = planned(&shelf, &[pack("Alpha", &[GIX]), pack("Beta", &[GIX])]);
        assert!(plan.failures.is_empty(), "{:?}", messages(&plan));
        assert!(plan.contested.is_empty());
        assert_eq!(plan.shared[GIX].0, 2);
    }

    #[test]
    fn a_narrower_query_never_undercounts_whenever_it_runs() {
        for queries in [[PLAN_QUERY, "is:foil"], ["is:foil", PLAN_QUERY]] {
            let plan = json!({"packs": [{"queries": queries}]});
            let doc = allocation(&narrow_shelf(), None, Some(&plan)).unwrap();
            assert_eq!(doc["unassigned"][GIX], 2, "{queries:?}");
        }
    }

    #[test]
    fn a_pick_only_a_narrow_query_returned_has_all_its_copies_counted() {
        let narrow = |name: &str| json!({"name": name, "queries": ["is:foil"], "picks": [GIX]});
        let plan = planned(&narrow_shelf(), &[narrow("Alpha"), narrow("Beta")]);
        assert!(plan.contested.is_empty(), "{:?}", plan.contested);
        assert_eq!(plan.shared[GIX].0, 2);
    }

    #[test]
    fn a_saved_deck_with_two_copies_of_a_spell_does_not_meet_the_shape() {
        let mut deck = prod::deck(35);
        let lines = deck["lines"].as_array_mut().unwrap();
        let gift = lines.iter_mut().find(|l| l["printing_id"] == GIFT).unwrap();
        gift["qty"] = json!(2);
        let mut shelf = holding_shelf();
        shelf.group = vec![deck];
        let plan = solve(&shelf, Some(GROUP), &[], true).unwrap();
        let s = &plan.summary[0];
        assert_eq!((s.shape, s.filled), (false, 0));
        let found = messages(&plan);
        assert!(
            found[0].contains("has 2 copies of Alchemist's Gift"),
            "{found:?}"
        );
    }

    #[test]
    fn a_land_pick_is_refused() {
        let mut shelf = Shelf::stocked(recorded::pool());
        let mut moor = recorded::lands()[MOOR].clone();
        moor["qty"] = json!(1);
        shelf.queries.insert(
            "(t:land) is:unassigned status:owned".to_string(),
            vec![moor],
        );
        let lands = json!({"name": "Alpha", "queries": ["t:land"], "picks": [MOOR]});
        let err = solve(&shelf, None, &[lands], false).err().unwrap();
        assert_eq!(
            err,
            format!(
                "allocate: Alpha picks {MOOR}, a land; picks are the 12 spells only, never lands"
            )
        );
    }

    #[test]
    fn a_spell_with_a_back_land_face_is_a_pick() {
        let mut rows = recorded::pool();
        for row in rows.iter_mut().filter(|r| r["printing_id"] == GIFT) {
            row["type_line"] = json!("Sorcery // Land");
        }
        let shelf = Shelf::stocked(rows);
        let plan = planned(&shelf, &[pack("Alpha", &[GIFT])]);
        assert_eq!(plan.summary[0].picks, 1);
        assert!(plan.failures.is_empty(), "{:?}", messages(&plan));
    }

    #[test]
    fn a_back_face_creature_is_not_a_creature_pick() {
        let picks = twelve();
        let mut rows = recorded::pool();
        let creatures: BTreeSet<String> = rows
            .iter()
            .filter(|r| r["type_line"].as_str().unwrap().contains("Creature"))
            .filter_map(|r| r["printing_id"].as_str())
            .filter(|id| picks.iter().any(|p| p == id))
            .map(str::to_string)
            .collect();
        // Turning 4 of the 8 leaves 4 front-face creatures, one short of the 5 a pack needs.
        assert_eq!(creatures.len(), 8);
        let turned: BTreeSet<&String> = creatures.iter().take(4).collect();
        for row in &mut rows {
            if turned.iter().any(|id| row["printing_id"] == id.as_str()) {
                row["type_line"] = json!("Instant // Creature — Zombie");
            }
        }
        let shelf = Shelf::stocked(rows);
        let plan = planned(&shelf, &[picking("Alpha", &picks)]);
        assert!(!plan.summary[0].shape, "{:?}", messages(&plan));
    }

    /// Twelve pool printings that meet the shape: 8 creatures; by mana value 1..5+: 2, 4, 3, 2, 1.
    fn twelve() -> Vec<String> {
        [
            "Alchemist's Gift",
            "Shambling Ghast",
            "Priest of Forgotten Gods",
            "Dark Confidant",
            "Deadly Dispute",
            "Thieves' Tools",
            "Priest of Gix",
            "Taborax, Hope's Demise",
            "Isareth the Awakener",
            "Sangromancer",
            "Grim Bounty",
            "Serpent Assassin",
        ]
        .map(id_of)
        .to_vec()
    }

    fn picking(name: &str, picks: &[String]) -> Value {
        let picks: Vec<&str> = picks.iter().map(String::as_str).collect();
        pack(name, &picks)
    }

    #[test]
    fn twelve_picks_are_a_whole_pack() {
        let shelf = Shelf::stocked(recorded::pool());
        let plan = planned(&shelf, &[picking("Alpha", &twelve())]);
        assert!(plan.failures.is_empty(), "{:?}", messages(&plan));
        let s = &plan.summary[0];
        assert_eq!(
            (s.picks, s.slots, s.filled, s.short, s.shape),
            (12, 12, 0, 0, true)
        );
    }

    #[test]
    fn thirteen_picks_are_refused() {
        let shelf = Shelf::stocked(recorded::pool());
        let mut picks = twelve();
        picks.push(id_of("Eaten Alive"));
        let err = solve(&shelf, None, &[picking("Alpha", &picks)], false)
            .err()
            .unwrap();
        assert_eq!(
            err,
            "allocate: Alpha has 13 picks for 12 slots; picks are the 12 spells only, never lands"
        );
    }

    #[test]
    fn a_printing_picked_twice_by_one_pack_is_one_pick() {
        let shelf = Shelf::stocked(recorded::pool());
        let plan = planned(&shelf, &[pack("Alpha", &[GIFT, GIFT])]);
        assert_eq!(plan.summary[0].picks, 1);
        assert!(plan.failures.is_empty(), "{:?}", messages(&plan));
    }

    #[test]
    fn a_pick_that_is_no_printing_is_refused() {
        let shelf = Shelf::stocked(recorded::pool());
        let err = solve(&shelf, None, &[pack("Alpha", &["no-such-id"])], false)
            .err()
            .unwrap();
        assert!(err.contains("Alpha") && err.contains("no-such-id"), "{err}");
    }

    #[test]
    fn a_pick_no_query_fetched_is_counted_by_its_own_search() {
        let shelf = Shelf::stocked(recorded::pool());
        let unqueried = |name: &str| json!({"name": name, "picks": [GIFT]});
        let plan = planned(&shelf, &[unqueried("Alpha")]);
        assert!(plan.contested.is_empty(), "{:?}", messages(&plan));
        let asked = shelf.asked.take();
        assert_eq!(
            asked,
            [
                format!("lookup {GIFT}"),
                "s:j25 cn:397 is:unassigned status:owned".to_string()
            ]
        );
        let plan = planned(&shelf, &[unqueried("Alpha"), unqueried("Beta")]);
        assert_eq!(plan.contested[GIFT], (1, 2));
    }

    /// A shelf with deck 35 saved in the group, and no unassigned copy of Alchemist's Gift.
    fn holding_shelf() -> Shelf {
        let mut rows = recorded::pool();
        rows.retain(|r| r["printing_id"] != GIFT);
        Shelf {
            group: vec![prod::deck(35)],
            ..Shelf::stocked(rows)
        }
    }

    const HOLDER: &str = "Clerics v4 (Jumpstart)";

    #[test]
    fn a_pick_held_by_a_saved_pack_names_the_holder() {
        let shelf = holding_shelf();
        let plan = solve(&shelf, Some(GROUP), &[pack("Alpha", &[GIFT])], false).unwrap();
        assert_eq!(plan.contested[GIFT], (0, 1));
        assert!(plan.reservations[GIFT].is_empty());
        let found = messages(&plan);
        assert_eq!(found.len(), 1, "{found:?}");
        let held = format!("held by {HOLDER}");
        assert!(
            found[0].contains(&held) && found[0].contains("Alpha"),
            "{found:?}"
        );
        let (_, text) = render(&plan, false);
        assert!(text.contains(&format!("{GIFT} held by {HOLDER}")), "{text}");
    }

    #[test]
    fn a_saved_pack_holds_its_spells_and_takes_no_unassigned_copy() {
        let shelf = holding_shelf();
        let plan = solve(&shelf, Some(GROUP), &[], false).unwrap();
        assert!(plan.failures.is_empty(), "{:?}", messages(&plan));
        assert!(plan.saved.contains(HOLDER));
        let s = &plan.summary[0];
        assert_eq!((s.name.as_str(), s.picks, s.shape), (HOLDER, 12, true));
        assert_eq!(shelf.asked.take(), [recorded::BLACK_POOL]);
    }

    #[test]
    fn a_pick_added_to_a_saved_deck_competes_for_an_unassigned_copy() {
        let mut shelf = holding_shelf();
        let mut deck = prod::deck(35);
        // Without Alchemist's Gift the deck has eleven spells and room for one more pick.
        deck["lines"]
            .as_array_mut()
            .unwrap()
            .retain(|l| l["printing_id"] != GIFT);
        shelf.group = vec![deck];
        let extra = json!({"deck": 35, "name": "Rework", "picks": [GIFT]});
        let plan = solve(&shelf, None, &[extra], false).unwrap();
        assert_eq!(plan.contested[GIFT], (0, 1));
        assert_eq!(plan.summary[0].picks, 12);
        assert!(plan.saved.contains("Rework"));
    }

    #[test]
    fn two_packs_of_one_name_are_refused() {
        let shelf = Shelf::stocked(recorded::pool());
        let packs = [pack("Alpha", &[]), pack("Alpha", &[])];
        let err = solve(&shelf, None, &packs, false).err().unwrap();
        assert_eq!(err, "allocate: two packs are named Alpha");
    }

    /// The pool with only the creatures named, and every other spell.
    fn creatures_only(names: &[&str]) -> Vec<Value> {
        let mut rows = recorded::pool();
        rows.retain(|r| {
            !r["type_line"].as_str().unwrap().contains("Creature")
                || names.iter().any(|n| r["name"] == *n)
        });
        rows
    }

    #[test]
    fn a_pool_that_cannot_meet_the_shape_is_a_named_shortfall() {
        let shelf = Shelf::stocked(creatures_only(&[
            "Shambling Ghast",
            "Dark Confidant",
            "Priest of Gix",
            "Taborax, Hope's Demise",
        ]));
        let plan = planned(&shelf, &[pack("Alpha", &[])]);
        assert!(!plan.summary[0].shape);
        let (code, text) = render(&plan, false);
        assert_eq!(code, 1, "{text}");
        assert!(text.contains("shape unmet"), "{text}");
        let lines = fail_lines(&text);
        assert_eq!(lines.len(), 1, "{text}");
        assert!(
            lines[0].contains("Alpha") && lines[0].contains("needs at least 5 creatures, has 4"),
            "{text}"
        );
    }

    #[test]
    fn picks_that_break_the_shape_are_named() {
        let mut rows = recorded::pool();
        let first = rows
            .iter()
            .find(|r| r["printing_id"] == GIFT)
            .unwrap()
            .clone();
        let mut reprint = first.clone();
        reprint["printing_id"] = json!("another-printing");
        rows.push(reprint);
        let shelf = Shelf::stocked(rows);
        let plan = planned(&shelf, &[pack("Alpha", &[GIFT, "another-printing"])]);
        assert!(!plan.summary[0].shape);
        let found = messages(&plan);
        assert!(
            found[0].contains("two printings of Alchemist's Gift"),
            "{found:?}"
        );

        let big: Vec<String> = [
            "Army of the Damned",
            "Gorex, the Tombshell",
            "Vilis, Broker of Blood",
            "Revoke Demise",
            "Serpent Assassin",
        ]
        .map(id_of)
        .to_vec();
        let plan = planned(&Shelf::stocked(recorded::pool()), &[picking("Alpha", &big)]);
        let found = messages(&plan);
        assert!(found[0].contains("5 picks at MV 5 or more"), "{found:?}");
    }

    #[test]
    fn one_card_in_two_printings_fills_one_slot() {
        // Eleven spells and a second printing of one of them: twelve printings, eleven cards.
        let eleven = &twelve()[..11];
        let mut rows = recorded::pool();
        rows.retain(|r| eleven.iter().any(|id| r["printing_id"] == *id));
        let mut reprint = rows
            .iter()
            .find(|r| r["printing_id"] == GIFT)
            .unwrap()
            .clone();
        reprint["printing_id"] = json!("another-printing");
        rows.push(reprint);
        let plan = planned(&Shelf::stocked(rows), &[pack("Alpha", &[])]);
        assert_eq!(plan.summary[0].pool, 12);
        assert!(!plan.summary[0].shape, "{:?}", messages(&plan));
    }

    #[test]
    fn fill_proves_open_slots_can_be_filled() {
        let shelf = Shelf::stocked(recorded::pool());
        let six = &twelve()[..6];
        let packs = [picking("Alpha", six)];
        let filled = solve(&shelf, None, &packs, true).unwrap();
        assert!(filled.failures.is_empty(), "{:?}", messages(&filled));
        let (code, text) = render(&filled, false);
        assert_eq!(code, 0, "{text}");
        assert!(text.contains("Alpha: 6 of 12 picks, 6 filled,"), "{text}");
        assert!(
            text.contains("shape ok") && text.contains("short 0"),
            "{text}"
        );

        let open = planned(&shelf, &packs);
        assert_eq!((open.summary[0].filled, open.summary[0].shape), (0, true));
        assert!(open.reservations.is_empty() && open.shared.is_empty());
        assert!(!render(&open, false).1.contains("filled,"));
    }

    #[test]
    fn filled_cards_are_shared_like_picks_and_never_take_a_picked_copy() {
        let shelf = Shelf::stocked(recorded::pool());
        let twelve = twelve();
        let packs = [pack("Alpha", &[]), picking("Beta", &twelve)];
        let plan = solve(&shelf, None, &packs, true).unwrap();
        assert!(plan.failures.is_empty(), "{:?}", messages(&plan));
        assert_eq!(plan.summary[0].filled, 12);
        // Alpha may share only the printings with a second copy.
        let two = [GIX.to_string(), id_of("Dark Bargain")];
        for printing in plan.shared.keys() {
            assert!(two.contains(printing), "{printing}");
        }
        assert!(plan.contested.is_empty());
    }

    #[test]
    fn fill_names_the_pack_the_other_packs_leave_no_copies_for() {
        let five = [
            "Shambling Ghast",
            "Dark Confidant",
            "Eternal Taskmaster",
            "Taborax, Hope's Demise",
            "Sangromancer",
        ];
        let shelf = Shelf::stocked(creatures_only(&five));
        let packs = [pack("Alpha", &[]), pack("Beta", &[])];
        let plan = solve(&shelf, None, &packs, true).unwrap();
        let unmet: Vec<bool> = plan.summary.iter().map(|s| s.shape).collect();
        assert_eq!(unmet.iter().filter(|ok| **ok).count(), 1, "{unmet:?}");
        let found = messages(&plan);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("can meet the pack shape alone"),
            "{found:?}"
        );
    }

    #[test]
    fn pools_that_run_dry_without_fill_are_short_and_name_the_competitor() {
        let mut rows = recorded::pool();
        let twelve = twelve();
        rows.retain(|r| twelve.iter().any(|id| r["printing_id"] == *id));
        for row in &mut rows {
            row["qty"] = json!(1);
        }
        // Priest of Gix has two rows, so two copies.
        let shelf = Shelf::stocked(rows);
        let plan = planned(&shelf, &[pack("Alpha", &[]), pack("Beta", &[])]);
        assert_eq!(plan.summary.iter().map(|s| s.short).sum::<usize>(), 11);
        let found = messages(&plan);
        assert!(
            found
                .iter()
                .any(|m| m.contains("short of 12") && m.contains("competing packs: ")),
            "{found:?}"
        );
    }

    #[test]
    fn reversing_the_packs_gives_the_same_reservations() {
        let shelf = Shelf::stocked(recorded::pool());
        let confidant = id_of("Dark Confidant");
        let packs = |order: [&str; 2]| order.map(|n| pack(n, &[GIFT, &confidant]));
        let a = planned(&shelf, &packs(["Alpha", "Beta"]));
        let b = planned(&shelf, &packs(["Beta", "Alpha"]));
        assert_eq!(a.reservations.len(), 2);
        assert_eq!(a.reservations, b.reservations);
        let lost = |p: &Plan| {
            p.summary
                .iter()
                .map(|s| (s.name.clone(), s.reserved, s.short, s.lost.clone()))
                .collect::<Vec<_>>()
        };
        assert_eq!(lost(&a), lost(&b));
        // Neither pack takes both.
        assert_eq!(
            a.summary.iter().map(|s| s.reserved).collect::<Vec<_>>(),
            [1, 1]
        );
        let (_, text) = render(&a, true);
        // Printings are reserved in id order, each to the pack with the fewest so far.
        for reserve in [
            format!("reserve {confidant}: Alpha (contested: 1 copy, 2 packs)"),
            format!("reserve {GIFT}: Beta (contested: 1 copy, 2 packs)"),
        ] {
            assert!(text.lines().any(|l| l == reserve), "{text}");
        }
    }
}
