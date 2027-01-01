use crate::categories::ModCategory;
use crate::community_rules::CommunityDatabase;
use crate::models::{is_protected_package_id, ModInfo};
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

pub trait CommunityRulesExt {
    fn apply_community_rules(&mut self, db: &CommunityDatabase);
}

impl CommunityRulesExt for ModInfo {
    fn apply_community_rules(&mut self, db: &CommunityDatabase) {
        let id = self.package_id.to_lowercase();
        if let Some(rule) = db.rules.get(&id).or_else(|| db.rules.get(base_id(&id))) {
            self.load_before.extend(rule.load_before.clone());
            self.load_after.extend(rule.load_after.clone());
            self.force_load_before.extend(rule.force_load_before.clone());
            self.force_load_after.extend(rule.force_load_after.clone());
        }
    }
}

/// The mod's own ID (lowercase): `_steam` is what the game adds for the Steam copy of a mod
/// that is also in the Mods folder.
fn base_id(id_lower: &str) -> &str {
    id_lower.strip_suffix("_steam").unwrap_or(id_lower)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u8)]
pub enum ModTier {
    Tier0Prepatcher = 0,
    Tier1CoreOfficial = 1,
    Tier2Frameworks = 2,
    Tier3Overhauls = 3,
    Tier4FactionsRaces = 4,
    Tier5ContentItems = 5,
    Tier6BiomesAnimals = 6,
    Tier7UiCamera = 7,
    Tier8QolBehaviors = 8,
    Tier9Patches = 9,
    Tier10Translations = 10,
    Tier11Optimizers = 11,
}

impl ModTier {
    pub fn from_u8(val: u8) -> Option<Self> {
        match val {
            0 => Some(Self::Tier0Prepatcher),
            1 => Some(Self::Tier1CoreOfficial),
            2 => Some(Self::Tier2Frameworks),
            3 => Some(Self::Tier3Overhauls),
            4 => Some(Self::Tier4FactionsRaces),
            5 => Some(Self::Tier5ContentItems),
            6 => Some(Self::Tier6BiomesAnimals),
            7 => Some(Self::Tier7UiCamera),
            8 => Some(Self::Tier8QolBehaviors),
            9 => Some(Self::Tier9Patches),
            10 => Some(Self::Tier10Translations),
            11 => Some(Self::Tier11Optimizers),
            _ => None,
        }
    }
}

/// Tier from the content-based categories (strongest category first). None if there are none.
pub fn tier_from_categories(categories: &[ModCategory], name_lower: &str) -> Option<ModTier> {
    let first = categories.first()?;
    Some(match first {
        ModCategory::Translation => ModTier::Tier10Translations,
        ModCategory::Framework => ModTier::Tier2Frameworks,
        ModCategory::Race | ModCategory::Faction => ModTier::Tier4FactionsRaces,
        ModCategory::Animal | ModCategory::Biome => ModTier::Tier6BiomesAnimals,
        ModCategory::Patch | ModCategory::Retexture => ModTier::Tier9Patches,
        ModCategory::QoL => {
            // A code-only mod named "...patch" / "...compatibility" is a patch, not a QoL mod.
            let words: Vec<&str> = name_lower
                .split(|c: char| !c.is_alphanumeric())
                .filter(|w| !w.is_empty())
                .collect();
            if words
                .iter()
                .any(|w| matches!(*w, "patch" | "patches" | "compatibility" | "compat" | "fix" | "hotfix"))
            {
                ModTier::Tier9Patches
            } else {
                ModTier::Tier8QolBehaviors
            }
        }
        ModCategory::Building | ModCategory::Weapon | ModCategory::Apparel | ModCategory::Storyteller => {
            ModTier::Tier5ContentItems
        }
    })
}

pub fn classify_mod_tier_with_db(
    package_id: &str,
    name: &str,
    is_translation: bool,
    categories: &[ModCategory],
    db: Option<&CommunityDatabase>,
) -> ModTier {
    let full_id = package_id.to_lowercase();
    let id = base_id(&full_id);
    let n = name.to_lowercase();

    // 1. The community rules database, if loaded.
    if let Some(database) = db {
        if let Some(rule) = database.rules.get(&full_id).or_else(|| database.rules.get(id)) {
            if let Some(tier_num) = rule.tier {
                if let Some(tier) = ModTier::from_u8(tier_num) {
                    return tier;
                }
            }
        }
    }

    // 2. Core and the official DLCs.
    if is_protected_package_id(id) || id.starts_with("ludeon.rimworld") || id == "brrainz.harmony" {
        return ModTier::Tier1CoreOfficial;
    }

    // 3. Prepatcher / Fishery.
    if id.contains("prepatcher") || n.contains("prepatcher") || id.contains("fishery") {
        return ModTier::Tier0Prepatcher;
    }

    // 4. Optimizers and profilers.
    if id.contains("rocketman")
        || n.contains("rocketman")
        || id.contains("performancefish")
        || n.contains("performance analyzer")
        || id.contains("performanceanalyzer")
        || id.contains("runtimegc")
        || n.contains("runtimegc")
    {
        return ModTier::Tier11Optimizers;
    }

    // 4b. Categories from the mod's content (Defs, DLL, Patches...) are more reliable than guessing by name.
    //     The substring heuristics below only cover mods without categories.
    if let Some(tier) = tier_from_categories(categories, &n) {
        return tier;
    }

    // 5. Translations.
    if crate::models::is_translation_indicator(id, &n, is_translation) {
        return ModTier::Tier10Translations;
    }

    // 6. Patches and compatibility.
    if id.contains("patch")
        || n.contains("patch")
        || id.contains("compatibility")
        || n.contains("compatibility")
        || id.contains("rebalance")
        || n.contains("rebalance")
        || id.contains("hotfix")
        || n.contains("hotfix")
        || id.contains("fix")
        || n.contains("fix")
        || id.contains("tweak")
        || n.contains("tweak")
    {
        return ModTier::Tier9Patches;
    }

    // 7. Frameworks and libraries.
    if id.contains("hugslib")
        || id.contains("jecstools")
        || id.contains("humanoidalienraces")
        || n.contains("humanoid alien races")
        || id.contains("vehicleframework")
        || id.contains("xmlextensions")
        || id.contains("library")
        || n.contains("library")
        || id.ends_with(".framework")
        || n.contains("framework")
        || id.ends_with(".core")
        || n.ends_with(" core")
    {
        return ModTier::Tier2Frameworks;
    }

    // 8. Overhauls.
    if id.contains("combatextended")
        || n.contains("combat extended")
        || id.contains("saveourship")
        || n.contains("save our ship")
        || id.contains("rimwar")
        || n.contains("rimwar")
    {
        return ModTier::Tier3Overhauls;
    }

    // 9. Races and factions.
    if id.starts_with("vanillafactionsexpanded.")
        || id.starts_with("vanillaracesexpanded.")
        || id.contains("alienrace")
        || id.contains("xenotype")
        || id.contains("ratkin")
        || n.contains("ratkin")
        || id.contains("wolfein")
        || n.contains("wolfein")
        || id.contains("milira")
        || n.contains("milira")
        || id.contains("dragonian")
        || n.contains("dragonian")
        || id.contains("kiiro")
        || n.contains("kiiro")
        || id.contains("maru")
        || n.contains("maru")
        || id.contains("axolotl")
        || n.contains("moelotl")
        || id.contains("moyo")
        || n.contains("revia")
        || id.contains("kurin")
        || n.contains("faction")
        || id.contains("faction")
        // A whole word in the name: "Terraces", "Bracelets" and "Grace" aren't races.
        || crate::models::has_word(&n, &["race", "races"])
        || id.contains("race")
    {
        return ModTier::Tier4FactionsRaces;
    }

    // 10. Biomes, animals and plants.
    if id.starts_with("biomes.")
        || id.starts_with("vanillaanimalsexpanded.")
        || id.starts_with("vanillaplantssexpanded.")
        || id.contains("regrowth")
        || n.contains("animal")
        || id.contains("animal")
        || n.contains("plant")
        || id.contains("plant")
        || n.contains("biome")
        || id.contains("biome")
    {
        return ModTier::Tier6BiomesAnimals;
    }

    // 11. UI and camera.
    if id.contains("rimhud")
        || n.contains("rimhud")
        || id.contains("dubsmintmenus")
        || id.contains("dubsmintminimap")
        || id.contains("cameraplus")
        || id.contains("numbers")
        || id.contains("allowtool")
        || n.contains("allow tool")
        || id.contains("levelup")
        || n.contains("hud")
        || id.contains("hud")
        || n.contains("camera")
        || id.contains("camera")
        || id.ends_with(".ui")
        // A whole word: "Quick Build", "Guide" and "Power Suits" aren't UI mods.
        || crate::models::has_word(&n, &["ui"])
        || id.contains("worktab")
        || n.contains("work tab")
    {
        return ModTier::Tier7UiCamera;
    }

    // 12. QoL and colonist behaviour.
    if id.contains("pickupandhaul")
        || id.contains("commonsense")
        || id.contains("smartspeed")
        || id.contains("downforme")
        || id.contains("justputitoverthere")
        || id.contains("snapout")
        || id.contains("replacestuff")
        || id.contains("bubbles")
        || n.contains("haul")
        || n.contains("qol")
    {
        return ModTier::Tier8QolBehaviors;
    }

    ModTier::Tier5ContentItems
}

/// The load order graph: which mod comes before which. Rules are added from the strongest to
/// the weakest, and one that would close a circle with those already there is left out. So a
/// weak rule never costs a strong one: a circle has no order, and taking it apart later would
/// break any rule in it.
struct LoadGraph {
    /// The mods after each mod, with the rule that put them there.
    next: Vec<HashMap<usize, OrderWhy>>,
}

/// Which rule put one mod above another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OrderWhy {
    /// The lower mod's About.xml asks to load after the upper one.
    LowerAsks,
    /// The upper mod's About.xml asks to load before the lower one.
    UpperAsks,
    /// The lower mod needs the upper one.
    Needs,
    /// The lower mod's code is built on the upper one's, though its About.xml doesn't say so.
    Code,
    /// Core and the DLCs have their own place, and other mods go below them.
    Official,
    /// The player's own rule.
    Own,
    /// A translation goes below its mod.
    Translation,
    /// The community's database of rules.
    Community,
    /// A framework nearly everything is built on goes above the other mods.
    Framework,
}

impl LoadGraph {
    fn new(mods: usize) -> Self {
        Self {
            next: vec![HashMap::new(); mods],
        }
    }

    /// Whether `to` comes after `from` by the rules so far.
    fn reaches(&self, from: usize, to: usize) -> bool {
        let mut seen = vec![false; self.next.len()];
        let mut stack = vec![from];
        while let Some(at) = stack.pop() {
            if at == to {
                return true;
            }
            for &n in self.next[at].keys() {
                if !std::mem::replace(&mut seen[n], true) {
                    stack.push(n);
                }
            }
        }
        false
    }

    fn add(&mut self, before: usize, after: usize, why: OrderWhy) {
        if before != after && !self.next[before].contains_key(&after) && !self.reaches(after, before) {
            self.next[before].insert(after, why);
        }
    }
}

#[derive(Debug, Clone, Eq, PartialEq)]
struct SortCandidate {
    package_id: String,
    tier: ModTier,
    orig_idx: usize,
}

impl Ord for SortCandidate {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .tier
            .cmp(&self.tier)
            .then_with(|| other.orig_idx.cmp(&self.orig_idx))
    }
}

impl PartialOrd for SortCandidate {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

pub const CANON_OFFICIAL_ORDER: &[&str] = &[
    "zetrith.prepatcher",
    "fishery.world",
    "brrainz.harmony",
    "ludeon.rimworld",
    "ludeon.rimworld.royalty",
    "ludeon.rimworld.ideology",
    "ludeon.rimworld.biotech",
    "ludeon.rimworld.anomaly",
    "ludeon.rimworld.odyssey",
];

/// The place in `CANON_OFFICIAL_ORDER`, also of a Steam copy (`brrainz.harmony_steam`).
fn canon_place(id: &str) -> Option<usize> {
    let lower = id.to_lowercase();
    CANON_OFFICIAL_ORDER.iter().position(|&c| c == base_id(&lower))
}

pub fn is_canon_official(id: &str) -> bool {
    canon_place(id).is_some()
}

/// The mods of a list with the rules between them: what the sort and its explanation work on.
struct Plan {
    /// Each mod once, as `(lower-case ID, ID as given)`, in the order of the list.
    mods: Vec<(String, String)>,
    graph: LoadGraph,
    tiers: HashMap<String, ModTier>,
    /// Translation -> its mod, when both are in the list.
    parent_of_trans: HashMap<String, String>,
}

/// Why a mod stands where the sort puts it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlaceReasons {
    /// The mods it has to be below, as `(lower-case ID, rule)`, in the order of the list.
    pub below: Vec<(String, OrderWhy)>,
    /// The mods it has to be above.
    pub above: Vec<(String, OrderWhy)>,
    /// The group that decides among mods with no rule between them (a translation goes with
    /// the group of its mod).
    pub tier: Option<ModTier>,
}

/// The rules about the mod `id` in the list `active`. The rules that hold for every mod
/// (below Core, below the frameworks) are given for Core and the frameworks' own places only
/// when the mod is one of them.
pub fn explain_place(
    active: &[String],
    all_mods: &[ModInfo],
    db: Option<&CommunityDatabase>,
    id: &str,
) -> PlaceReasons {
    let db = db.unwrap_or_else(|| crate::community_rules::get_default_community_db());
    let plan = plan(active, all_mods, db);
    let id = id.to_lowercase();
    let Some(at) = plan.mods.iter().position(|(lower, _)| *lower == id) else {
        return PlaceReasons::default();
    };
    let for_all = |why: OrderWhy| matches!(why, OrderWhy::Official | OrderWhy::Framework);
    let name = |i: usize| plan.mods[i].0.clone();
    let below = plan.graph.next.iter().enumerate();
    let below = below.filter_map(|(i, next)| Some((i, *next.get(&at)?)));
    let mut above: Vec<(usize, OrderWhy)> = plan.graph.next[at].iter().map(|(i, why)| (*i, *why)).collect();
    above.sort_unstable_by_key(|(i, _)| *i);
    let group = plan.parent_of_trans.get(&id).unwrap_or(&id);
    PlaceReasons {
        below: below.filter(|(_, w)| !for_all(*w)).map(|(i, w)| (name(i), w)).collect(),
        above: above
            .into_iter()
            .filter(|(_, w)| !for_all(*w))
            .map(|(i, w)| (name(i), w))
            .collect(),
        tier: plan.tiers.get(group).copied(),
    }
}

pub fn sort_load_order_with_db(
    active_package_ids: &[String],
    all_mods: &[ModInfo],
    db: Option<&CommunityDatabase>,
) -> Vec<String> {
    if active_package_ids.is_empty() {
        return Vec::new();
    }

    let db_ref: &CommunityDatabase = match db {
        Some(d) => d,
        None => crate::community_rules::get_default_community_db(),
    };

    let Plan {
        mods: unique_active,
        graph,
        tiers: tier_map,
        parent_of_trans,
    } = plan(active_package_ids, all_mods, db_ref);
    let total_mods = unique_active.len();
    let idx_map: HashMap<String, usize> = unique_active
        .iter()
        .enumerate()
        .map(|(i, (l, _))| (l.clone(), i))
        .collect();
    let casing_map: HashMap<String, String> = unique_active
        .iter()
        .map(|(l, orig)| (l.clone(), orig.clone()))
        .collect();

    let mut in_degree = vec![0usize; total_mods];
    for after in graph.next.iter().flat_map(|next| next.keys().copied()) {
        in_degree[after] += 1;
    }

    let mut ready_heap: BinaryHeap<SortCandidate> = BinaryHeap::new();
    let mut result_lower: Vec<String> = Vec::with_capacity(total_mods);

    let make_candidate = |pkg_id: &str| -> SortCandidate {
        let eff_tier = if let Some(parent) = parent_of_trans.get(pkg_id) {
            tier_map.get(parent).copied().unwrap_or(ModTier::Tier10Translations)
        } else {
            tier_map.get(pkg_id).copied().unwrap_or(ModTier::Tier5ContentItems)
        };
        SortCandidate {
            package_id: pkg_id.to_string(),
            tier: eff_tier,
            orig_idx: idx_map.get(pkg_id).copied().unwrap_or(0),
        }
    };

    for (i, (id_lower, _)) in unique_active.iter().enumerate() {
        if in_degree[i] == 0 {
            ready_heap.push(make_candidate(id_lower));
        }
    }

    // The graph has no circles, so this gets to every mod.
    while let Some(candidate) = ready_heap.pop() {
        for &after in graph.next[candidate.orig_idx].keys() {
            in_degree[after] -= 1;
            if in_degree[after] == 0 {
                ready_heap.push(make_candidate(&unique_active[after].0));
            }
        }
        result_lower.push(candidate.package_id);
    }

    if let Some(pos) = result_lower.iter().position(|x| base_id(x) == "krkr.rocketman") {
        let rocketman = result_lower.remove(pos);
        let mut trans_items = Vec::new();
        let mut i = 0;
        while i < result_lower.len() {
            if parent_of_trans.get(&result_lower[i]) == Some(&rocketman) {
                trans_items.push(result_lower.remove(i));
            } else {
                i += 1;
            }
        }
        result_lower.push(rocketman);
        for t in trans_items {
            result_lower.push(t);
        }
    }

    result_lower
        .into_iter()
        .map(|id_lower| casing_map.get(&id_lower).cloned().unwrap_or(id_lower))
        .collect()
}

/// The rules between the mods of a list, from the strongest to the weakest.
fn plan(active_package_ids: &[String], all_mods: &[ModInfo], db_ref: &CommunityDatabase) -> Plan {
    let mut seen = HashSet::new();
    let mut unique_active: Vec<(String, String)> = Vec::new();
    for id in active_package_ids {
        let lower = id.to_lowercase();
        if seen.insert(lower.clone()) {
            unique_active.push((lower, id.clone()));
        }
    }

    let total_mods = unique_active.len();

    let mod_map: HashMap<String, &ModInfo> = all_mods.iter().map(|m| (m.package_id.to_lowercase(), m)).collect();

    let active_set: HashSet<String> = unique_active.iter().map(|(l, _)| l.clone()).collect();
    let idx_map: HashMap<String, usize> = unique_active
        .iter()
        .enumerate()
        .map(|(i, (l, _))| (l.clone(), i))
        .collect();

    // A mod named in a rule may be enabled as its Steam copy, `<id>_steam` (the game's name
    // for the second copy of a mod), or the other way round: it's the same mod, so the rule
    // holds for it. Without this, a dependency enabled as `_steam` got no edge, the sort left
    // it below the mod that needs it and the dependency check kept saying "wrong order".
    let resolve = |id: &str| -> Option<String> {
        let lower = id.trim().to_lowercase();
        if active_set.contains(&lower) {
            return Some(lower);
        }
        let steam = format!("{lower}_steam");
        if active_set.contains(&steam) {
            return Some(steam);
        }
        lower
            .strip_suffix("_steam")
            .filter(|base| active_set.contains(*base))
            .map(str::to_string)
    };
    // The same for the mod itself: of two copies on disk only one is in the list of mods.
    let mod_of = |id: &str| -> Option<&ModInfo> { mod_map.get(id).or_else(|| mod_map.get(base_id(id))).copied() };

    let mut tier_map: HashMap<String, ModTier> = HashMap::new();
    let mut parent_of_trans: HashMap<String, String> = HashMap::new();

    for (id_lower, _) in &unique_active {
        let (name, is_trans, parent, categories) = if let Some(m) = mod_of(id_lower) {
            (
                m.name.clone(),
                m.is_translation_mod,
                m.parent_package_id.clone(),
                m.categories.clone(),
            )
        } else {
            (id_lower.clone(), false, None, Vec::new())
        };

        let tier = classify_mod_tier_with_db(id_lower, &name, is_trans, &categories, Some(db_ref));
        tier_map.insert(id_lower.clone(), tier);

        if let Some(p) = parent {
            if let Some(p_lower) = resolve(&p).filter(|p| p != id_lower) {
                parent_of_trans.insert(id_lower.clone(), p_lower);
            }
        }
    }

    let mut graph = LoadGraph::new(total_mods);
    let mut add_edge = |from: &str, to: &str, why: OrderWhy| {
        let (Some(from_l), Some(to_l)) = (resolve(from), resolve(to)) else {
            return;
        };
        if is_canon_official(&to_l) && !is_canon_official(&from_l) {
            return;
        }
        graph.add(idx_map[&from_l], idx_map[&to_l], why);
    };

    // 1. The mods' own About.xml, which the game checks: what they force, then what they ask
    //    for, then what they need.
    let installed = || unique_active.iter().filter_map(|(id, _)| Some((id, mod_of(id)?)));
    for (id_lower, m) in installed() {
        for dep in &m.force_load_after {
            add_edge(dep, id_lower, OrderWhy::LowerAsks);
        }
        for target in &m.force_load_before {
            add_edge(id_lower, target, OrderWhy::UpperAsks);
        }
    }
    for (id_lower, m) in installed() {
        for dep in &m.load_after {
            add_edge(dep, id_lower, OrderWhy::LowerAsks);
        }
        for target in &m.load_before {
            add_edge(id_lower, target, OrderWhy::UpperAsks);
        }
    }
    for (id_lower, m) in installed() {
        for dep in &m.dependencies {
            add_edge(dep, id_lower, OrderWhy::Needs);
        }
    }
    // What a mod's DLL is built on has to be loaded before it, or the game leaves the DLL out
    // (`hidden_needs`).
    for rule in &db_ref.code_order {
        add_edge(&rule.before, &rule.after, OrderWhy::Code);
    }

    // 2. Core and the DLCs in their order; above them the mods that ask for it (Loading
    //    Progress, Faster Game Loading), below them all the others.
    let mut present: Vec<&str> = unique_active
        .iter()
        .map(|(id, _)| id.as_str())
        .filter(|id| is_canon_official(id))
        .collect();
    present.sort_by_key(|id| canon_place(id));
    for window in present.windows(2) {
        add_edge(window[0], window[1], OrderWhy::Official);
    }
    let mut above_core: Vec<(usize, usize)> = Vec::new();
    for (id_lower, m) in installed() {
        if !is_canon_official(id_lower) {
            let officials = m.force_load_before.iter().chain(&m.load_before);
            let officials = officials
                .filter_map(|id| resolve(id))
                .filter(|id| is_canon_official(id));
            above_core.extend(officials.map(|id| (idx_map[id_lower], idx_map[&id])));
        }
    }
    // A mod comes along only with mods that ask for it too: a wish of one mod doesn't take
    // others, which never asked, above Core (VEF, say, which it wants to be below).
    loop {
        let asking: HashSet<usize> = above_core.iter().map(|&(above, _)| above).collect();
        let held_back: HashSet<usize> = (0..total_mods)
            .filter(|from| !asking.contains(from) && !is_canon_official(&unique_active[*from].0))
            .flat_map(|from| graph.next[from].keys().copied())
            .collect();
        let before = above_core.len();
        above_core.retain(|(above, _)| !held_back.contains(above));
        if above_core.len() == before {
            break;
        }
    }
    for (above, official) in above_core {
        graph.add(above, official, OrderWhy::UpperAsks);
    }
    let mut add_edge = |from: &str, to: &str, why: OrderWhy| {
        let (Some(from_l), Some(to_l)) = (resolve(from), resolve(to)) else {
            return;
        };
        if !is_canon_official(&to_l) || is_canon_official(&from_l) {
            graph.add(idx_map[&from_l], idx_map[&to_l], why);
        }
    };
    if let Some(last_off) = present.last() {
        for (id_lower, _) in &unique_active {
            if !is_canon_official(id_lower) {
                add_edge(last_off, id_lower, OrderWhy::Official);
            }
        }
    }

    // 3. The player's own rules.
    for rule in &db_ref.user_order {
        add_edge(&rule.before, &rule.after, OrderWhy::Own);
    }

    // 4. Translations after their mod.
    for (id_lower, _) in &unique_active {
        if let Some(parent_id) = parent_of_trans.get(id_lower) {
            add_edge(parent_id, id_lower, OrderWhy::Translation);
        }
    }

    // 5. The community rules, in an order that doesn't change from one sort to the next.
    let mut rules: Vec<_> = db_ref.rules.iter().collect();
    rules.sort_by_key(|(id, _)| *id);
    for (rule_id, rule) in &rules {
        for target in &rule.force_load_before {
            add_edge(rule_id, target, OrderWhy::Community);
        }
        for dep in &rule.force_load_after {
            add_edge(dep, rule_id, OrderWhy::Community);
        }
    }
    for (rule_id, rule) in &rules {
        for target in &rule.load_before {
            add_edge(rule_id, target, OrderWhy::Community);
        }
        for dep in &rule.load_after {
            add_edge(dep, rule_id, OrderWhy::Community);
        }
    }

    // 6. Core frameworks (HugsLib, VEF) at the top of the mods, whatever their name or place
    //    was; except for what itself asks to be above them.
    let special_early = [
        "unlimitedhugs.hugslib",
        "oskarpotocki.vanillafactionsexpanded.core",
        "bustedbunny.adaptivestorageframework",
    ];
    for w in special_early.windows(2) {
        add_edge(w[0], w[1], OrderWhy::Framework);
    }
    for special in &special_early {
        if resolve(special).is_some() {
            for (id_lower, _) in &unique_active {
                if !is_canon_official(id_lower) && !special_early.contains(&base_id(id_lower)) {
                    add_edge(special, id_lower, OrderWhy::Framework);
                }
            }
        }
    }

    Plan {
        mods: unique_active,
        graph,
        tiers: tier_map,
        parent_of_trans,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the game's mod list complains about: a mod below one it says it loads before, or
    /// above one it says it loads after.
    fn complaints(order: &[String], mods: &[ModInfo]) -> Vec<String> {
        let pos: HashMap<String, usize> = order.iter().enumerate().map(|(i, id)| (id.to_lowercase(), i)).collect();
        let mut out = Vec::new();
        for m in mods {
            let Some(&at) = pos.get(&m.package_id.to_lowercase()) else {
                continue;
            };
            for id in m.load_before.iter().chain(&m.force_load_before) {
                if pos.get(&id.to_lowercase()).is_some_and(|&other| other < at) {
                    out.push(format!(
                        "{} must be before {}",
                        m.package_id.to_lowercase(),
                        id.to_lowercase()
                    ));
                }
            }
            for id in m.load_after.iter().chain(&m.force_load_after) {
                if pos.get(&id.to_lowercase()).is_some_and(|&other| other > at) {
                    out.push(format!(
                        "{} must be after {}",
                        m.package_id.to_lowercase(),
                        id.to_lowercase()
                    ));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    fn a_mod(id: &str, after: &[&str], before: &[&str]) -> ModInfo {
        let list = |ids: &[&str]| ids.iter().map(|s| s.to_string()).collect();
        ModInfo {
            package_id: id.into(),
            name: id.into(),
            load_after: list(after),
            load_before: list(before),
            ..Default::default()
        }
    }

    /// The reasons of a place are the rules the sort works by, each with the one that won.
    #[test]
    fn a_place_is_explained_by_the_rules_that_made_it() {
        let mut needs = a_mod("needs", &["after.this"], &["before.this"]);
        needs.dependencies = vec!["after.this".into(), "library".into()];
        let mut translation = a_mod("needs.ru", &[], &[]);
        translation.is_translation_mod = true;
        translation.parent_package_id = Some("needs".into());
        let mods = vec![
            a_mod("ludeon.rimworld", &[], &[]),
            a_mod("unlimitedhugs.hugslib", &[], &[]),
            a_mod("after.this", &[], &[]),
            a_mod("library", &[], &["needs"]),
            needs,
            a_mod("before.this", &[], &[]),
            a_mod("own", &[], &[]),
            a_mod("by.community", &[], &[]),
            translation,
            a_mod("nothing.about.it", &[], &[]),
        ];
        let rule = |before: &str, after: &str| crate::user_order::OrderRule {
            before: before.into(),
            after: after.into(),
            before_name: String::new(),
            after_name: String::new(),
        };
        let community = crate::models::CommunityRule {
            load_after: vec!["by.community".into()],
            ..Default::default()
        };
        let db = CommunityDatabase {
            rules: [("needs".to_string(), community)].into(),
            user_order: vec![rule("own", "needs"), rule("needs", "after.this")],
            ..Default::default()
        };
        let ids: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
        let sorted = sort_load_order_with_db(&ids, &mods, Some(&db));
        let why = explain_place(&sorted, &mods, Some(&db), "Needs");
        let mut below = why.below.clone();
        below.sort_by(|a, b| a.0.cmp(&b.0));
        let expected = [
            ("after.this", OrderWhy::LowerAsks),
            ("by.community", OrderWhy::Community),
            // It asks for that place itself, so it isn't only that it is needed.
            ("library", OrderWhy::UpperAsks),
            ("own", OrderWhy::Own),
        ];
        assert_eq!(below, expected.map(|(id, why)| (id.to_string(), why)));
        let mut above = why.above.clone();
        above.sort_by(|a, b| a.0.cmp(&b.0));
        let expected = [
            ("before.this", OrderWhy::UpperAsks),
            ("needs.ru", OrderWhy::Translation),
        ];
        assert_eq!(above, expected.map(|(id, why)| (id.to_string(), why)));
        // Every reason holds in the sorted list, and comes in its order.
        let place = |id: &str| sorted.iter().position(|s| s == id).unwrap();
        assert!(why.below.iter().all(|(id, _)| place(id) < place("needs")));
        assert!(why.above.iter().all(|(id, _)| place(id) > place("needs")));
        assert!(why.below.windows(2).all(|w| place(&w[0].0) < place(&w[1].0)));
        // With no rule of its own only the group is left; a mod that isn't there has none.
        let free = explain_place(&sorted, &mods, Some(&db), "nothing.about.it");
        assert!(free.below.is_empty() && free.above.is_empty() && free.tier.is_some());
        assert_eq!(
            explain_place(&sorted, &mods, Some(&db), "not.there"),
            PlaceReasons::default()
        );
    }

    const VEF: &str = "oskarpotocki.vanillafactionsexpanded.core";

    /// 30.11.2026: three mods ask to be above the Vanilla Expanded Framework, which the sort
    /// put above everything. The circle was taken apart at random, and mods that only asked to
    /// be below it ended up above.
    #[test]
    fn what_mods_ask_for_is_never_broken_by_the_sorts_own_wishes() {
        let mods = vec![
            a_mod("ebsg.framework", &[VEF], &[]),
            a_mod("oels.vehiclemapframework", &[VEF, "smashphil.vehicleframework"], &[]),
            a_mod("smashphil.vehicleframework", &[], &[]),
            a_mod("adaptive.storage.framework", &[], &[VEF]),
            a_mod("redmattis.betterprerequisites", &[], &[VEF]),
            a_mod(VEF, &["brrainz.harmony", "ludeon.rimworld"], &[]),
            a_mod(
                "vanillaexpanded.backgrounds",
                &["ludeon.rimworld"],
                &[VEF, "unlimitedhugs.hugslib"],
            ),
            a_mod("some.weapons", &[], &[]),
            a_mod("brrainz.harmony", &[], &["ludeon.rimworld"]),
            a_mod("ludeon.rimworld", &[], &[]),
        ];
        // Whatever order they come in.
        let mut ids: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
        for _ in 0..ids.len() {
            ids.rotate_left(1);
            let sorted = sort_load_order_with_db(&ids, &mods, None);
            assert_eq!(sorted.len(), mods.len());
            assert_eq!(complaints(&sorted, &mods), Vec::<String>::new(), "{sorted:?}");
            let pos = |id: &str| sorted.iter().position(|s| s == id).unwrap();
            assert_eq!((pos("brrainz.harmony"), pos("ludeon.rimworld")), (0, 1));
            // The framework is still above what has nothing against it.
            assert!(pos(VEF) < pos("some.weapons") && pos(VEF) < pos("smashphil.vehicleframework"));
            assert_eq!(sort_load_order_with_db(&sorted, &mods, None), sorted);
        }
    }

    /// 01.12.2026: both ask to be above Core and were in the middle of the list.
    #[test]
    fn mods_that_ask_to_be_above_core_are() {
        let mods = vec![
            a_mod("some.weapons", &["ludeon.rimworld"], &[]),
            a_mod(
                "taranchuk.fastergameloading",
                &["brrainz.harmony", "ilyvion.loadingprogress"],
                &["Ludeon.RimWorld"],
            ),
            a_mod(VEF, &["brrainz.harmony", "ludeon.rimworld"], &[]),
            a_mod("ilyvion.loadingprogress", &["brrainz.harmony"], &["ludeon.rimworld"]),
            // Wants to be above Core, but below mods that don't: it can't have both, and the
            // others stay where they are.
            a_mod("below.vef", &[VEF], &["ludeon.rimworld"]),
            a_mod("below.weapons", &["some.library"], &["ludeon.rimworld"]),
            a_mod("below.below", &["below.weapons"], &["ludeon.rimworld"]),
            a_mod("some.library", &[], &[]),
            a_mod("ludeon.rimworld.ideology", &["ludeon.rimworld"], &[]),
            a_mod("ludeon.rimworld", &[], &[]),
            a_mod("brrainz.harmony", &[], &["ludeon.rimworld"]),
        ];
        let mut ids: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
        for _ in 0..ids.len() {
            ids.rotate_left(1);
            let sorted = sort_load_order_with_db(&ids, &mods, None);
            let top: Vec<&str> = sorted.iter().take(5).map(String::as_str).collect();
            // No Royalty here: Core and Ideology keep their order without it.
            let expected = [
                "brrainz.harmony",
                "ilyvion.loadingprogress",
                "taranchuk.fastergameloading",
                "ludeon.rimworld",
                "ludeon.rimworld.ideology",
            ];
            assert_eq!(top, expected, "{sorted:?}");
            let pos = |id: &str| sorted.iter().position(|s| s == id).unwrap();
            assert!(pos("below.vef") > pos(VEF));
            assert!(pos("below.weapons") > pos("some.library"));
            assert!(pos("below.below") > pos("below.weapons"));
            assert_eq!(sort_load_order_with_db(&sorted, &mods, None), sorted);
        }
    }

    /// Two mods that ask for opposite things can't both have them; nobody else suffers.
    #[test]
    fn a_contradiction_between_mods_stays_between_them() {
        let mods = vec![
            a_mod("z.first", &[], &["a.second"]),
            a_mod("a.second", &[], &["z.first"]),
            a_mod("m.after", &["z.first", "a.second"], &[]),
            a_mod("b.before", &[], &["z.first", "a.second"]),
        ];
        let ids: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
        let sorted = sort_load_order_with_db(&ids, &mods, None);
        assert_eq!(sorted.len(), 4);
        assert_eq!(complaints(&sorted, &mods).len(), 1, "{sorted:?}");
        assert_eq!((sorted[0].as_str(), sorted[3].as_str()), ("b.before", "m.after"));
    }

    /// Random mods with random wishes (without contradictions): all of them are met.
    #[test]
    fn every_wish_without_a_contradiction_is_met() {
        let mut seed = 20261130u64;
        let mut random = move |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for _ in 0..30 {
            // A hidden order; the wishes are read off it, so they can all be met.
            let n = 60;
            let id = |i: usize| match i {
                20 => VEF.to_string(),
                35 => "unlimitedhugs.hugslib".to_string(),
                _ => format!("mod.n{i}"),
            };
            let mut mods: Vec<ModInfo> = (0..n).map(|i| a_mod(&id(i), &[], &[])).collect();
            for _ in 0..180 {
                let (a, b) = (random(n), random(n));
                match a.cmp(&b) {
                    Ordering::Less => mods[a].load_before.push(id(b)),
                    Ordering::Greater => mods[a].load_after.push(id(b)),
                    Ordering::Equal => {}
                }
            }
            let mut ids: Vec<String> = mods.iter().map(|m| m.package_id.clone()).collect();
            for i in (1..n).rev() {
                ids.swap(i, random(i + 1));
            }
            let sorted = sort_load_order_with_db(&ids, &mods, None);
            assert_eq!(sorted.len(), n);
            assert_eq!(complaints(&sorted, &mods), Vec::<String>::new());
        }
    }

    /// Live, read-only: `cargo test real_order_complaints -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_order_complaints() {
        let paths = crate::steam::detect_steam_paths();
        let mut mods = crate::scanner::dedupe_mods(
            crate::scanner::scan_mods(
                paths.workshop_path.as_deref(),
                paths.local_mods_path.as_deref(),
                paths.game_data_path.as_deref(),
            ),
            &[],
        )
        .0;
        crate::scanner::resolve_versioned_fields(&mut mods, paths.game_major_minor().as_deref());
        crate::matcher::classify_and_link_translations(&mut mods);
        crate::categories::assign_categories(&mut mods, &HashMap::new());
        let config = crate::mods_config::get_default_mods_config_path().unwrap();
        let saved = crate::mods_config::load_active_mods(&config);
        let now = complaints(&saved, &mods);
        println!("as saved: {} mods, {} complaints", saved.len(), now.len());
        for c in &now {
            println!("  {c}");
        }
        let started = std::time::Instant::now();
        let sorted = sort_load_order_with_db(&saved, &mods, None);
        let after = complaints(&sorted, &mods);
        println!("sorted in {:?}: {} complaints", started.elapsed(), after.len());
        for c in &after {
            println!("  {c}");
        }
        println!("top: {:?}", &sorted[..sorted.len().min(24)]);
        let again = sort_load_order_with_db(&sorted, &mods, None);
        println!("sorting the result again changes it: {}", again != sorted);
        for name in ["ludeon.rimworld", "ludeon.rimworld.royalty"] {
            let about: Vec<&str> = mods
                .iter()
                .filter(|m| {
                    m.load_before
                        .iter()
                        .chain(&m.force_load_before)
                        .any(|b| b.eq_ignore_ascii_case(name))
                })
                .map(|m| m.package_id.as_str())
                .collect();
            println!("before {name}: {about:?}");
        }
    }

    #[test]
    fn a_dependency_enabled_as_its_steam_copy_still_goes_first() {
        // A library has two copies, the Steam one is enabled as `someone.zetalib_steam`; the
        // mod that needs it is above it and would stay there by name and tier alone.
        let library = ModInfo {
            package_id: "someone.zetalib_steam".into(),
            name: "Zeta".into(),
            ..Default::default()
        };
        let needs = ModInfo {
            package_id: "someone.alpha".into(),
            name: "Alpha".into(),
            dependencies: vec!["someone.zetalib".into()],
            ..Default::default()
        };
        let mods = vec![library, needs];
        let active = vec!["someone.alpha".to_string(), "someone.zetalib_steam".to_string()];
        let sorted = sort_load_order_with_db(&active, &mods, None);
        let pos = |id: &str| sorted.iter().position(|s| s.eq_ignore_ascii_case(id)).unwrap();
        assert!(pos("someone.zetalib_steam") < pos("someone.alpha"), "{sorted:?}");
        let report = crate::dependencies::validate_dependencies(&sorted, &mods);
        assert_eq!(report.order_count(), 0, "{:?}", report.problems);
    }

    /// Harmony, HugsLib, RocketMan and the rules hold for the Steam copy of a mod too.
    #[test]
    fn a_steam_copy_is_the_same_mod() {
        // Two copies on disk: the list of mods has the local one, under the plain ID.
        let mut mods = vec![
            a_mod("ludeon.rimworld", &[], &[]),
            a_mod("ludeon.rimworld.royalty", &["ludeon.rimworld"], &[]),
            a_mod("brrainz.harmony", &[], &["ludeon.rimworld"]),
            a_mod("unlimitedhugs.hugslib", &[], &[]),
            a_mod("krkr.rocketman", &[], &[]),
            a_mod("a.weapons", &[], &[]),
            a_mod("z.needs", &[], &[]),
            a_mod("b.translation", &[], &[]),
        ];
        mods[5].load_after = vec!["z.needs".into()];
        mods[7].parent_package_id = Some("krkr.rocketman".into());
        mods[7].is_translation_mod = true;
        let mut db = CommunityDatabase::default();
        let rule = crate::models::CommunityRule {
            load_after: vec!["c.last".into()],
            ..Default::default()
        };
        db.rules.insert("z.needs".into(), rule);
        let bottom = crate::models::CommunityRule {
            tier: Some(11),
            ..Default::default()
        };
        db.rules.insert("d.bottom".into(), bottom);
        let mut ids: Vec<String> = [
            "a.weapons",
            "z.needs_steam",
            "c.last_steam",
            "krkr.rocketman_steam",
            "b.translation",
            "unlimitedhugs.hugslib_steam",
            "ludeon.rimworld.royalty",
            "ludeon.rimworld",
            "brrainz.harmony_steam",
        ]
        .map(String::from)
        .into();
        for _ in 0..ids.len() {
            ids.rotate_left(1);
            let sorted = sort_load_order_with_db(&ids, &mods, Some(&db));
            assert_eq!(sorted.len(), ids.len());
            let top = [
                "brrainz.harmony_steam",
                "ludeon.rimworld",
                "ludeon.rimworld.royalty",
                "unlimitedhugs.hugslib_steam",
            ];
            assert_eq!(sorted[..4], top, "{sorted:?}");
            assert_eq!(sorted[7..], ["krkr.rocketman_steam", "b.translation"], "{sorted:?}");
            let pos = |id: &str| sorted.iter().position(|s| s == id).unwrap();
            assert!(pos("c.last_steam") < pos("z.needs_steam"), "a community rule");
            assert!(pos("z.needs_steam") < pos("a.weapons"), "a wish of About.xml");
        }
        let tier = |id: &str| classify_mod_tier_with_db(id, "X", false, &[], Some(&db));
        assert_eq!(tier("brrainz.harmony_steam"), ModTier::Tier1CoreOfficial);
        assert_eq!(tier("d.bottom_steam"), ModTier::Tier11Optimizers);

        // Both copies enabled: both stay at the top, above Core.
        let both: Vec<String> = [
            "a.weapons",
            "ludeon.rimworld",
            "brrainz.harmony_steam",
            "brrainz.harmony",
        ]
        .map(String::from)
        .into();
        let sorted = sort_load_order_with_db(&both, &mods, None);
        assert_eq!(sorted[2..], ["ludeon.rimworld", "a.weapons"], "{sorted:?}");
    }

    #[test]
    fn categories_decide_tier_instead_of_name_guessing() {
        // "Quality" contains "ui", "Terraces" contains "race": names match whole words only.
        assert_ne!(
            classify_mod_tier_with_db("a.b", "Quality Builder", false, &[], None),
            ModTier::Tier7UiCamera
        );
        assert_ne!(
            classify_mod_tier_with_db("a.b", "Terraces", false, &[], None),
            ModTier::Tier4FactionsRaces
        );
        assert_eq!(
            classify_mod_tier_with_db("a.b", "Better UI", false, &[], None),
            ModTier::Tier7UiCamera
        );
        assert_eq!(
            classify_mod_tier_with_db("a.b", "Snake Race", false, &[], None),
            ModTier::Tier4FactionsRaces
        );
        assert_eq!(
            classify_mod_tier_with_db("a.b", "Quality Builder", false, &[ModCategory::QoL], None),
            ModTier::Tier8QolBehaviors
        );
        assert_eq!(
            classify_mod_tier_with_db("a.b", "Ratkin", false, &[ModCategory::Race, ModCategory::Apparel], None),
            ModTier::Tier4FactionsRaces
        );
        assert_eq!(
            classify_mod_tier_with_db("a.b", "CE Compatibility Patch", false, &[ModCategory::QoL], None),
            ModTier::Tier9Patches
        );
        // Official mods keep their tier regardless of categories.
        assert_eq!(
            classify_mod_tier_with_db("ludeon.rimworld", "Core", false, &[ModCategory::Weapon], None),
            ModTier::Tier1CoreOfficial
        );
    }

    /// `<id>_steam` is the Workshop copy of a mod that is in Mods too. Its About.xml is found by
    /// the ID without the suffix.
    #[test]
    fn a_steam_copy_is_sorted_by_its_about() {
        let mods = [
            a_mod("ludeon.rimworld", &[], &[]),
            a_mod("a.first", &[], &[]),
            a_mod("z.mod", &[], &["a.first"]),
        ];
        let active = ["ludeon.rimworld", "a.first", "z.mod_steam"].map(String::from);
        let sorted = sort_load_order_with_db(&active, &mods, None);
        assert_eq!(sorted, ["ludeon.rimworld", "z.mod_steam", "a.first"]);
    }
}
