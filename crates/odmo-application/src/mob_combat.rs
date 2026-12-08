use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;

use odmo_types::MobSummary;
use serde::Deserialize;

pub(crate) const CHASE_INTERVAL: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Deserialize)]
pub(crate) struct GroundAttack {
    pub map_id: i16,
    pub id: u32,
    pub radius: u32,
    pub warning_ms: u64,
    pub cooldown_ms: u64,
    pub max_damage: i32,
}

pub(crate) fn ground_attack(mob: &MobSummary) -> Option<GroundAttack> {
    static ATTACKS: OnceLock<HashMap<i32, GroundAttack>> = OnceLock::new();
    ATTACKS.get_or_init(|| {
        serde_json::from_str(include_str!("modern_mob_ground_attacks.json"))
            .expect("valid Pack03 ground attack catalog")
    }).get(&mob.type_id).copied().filter(|attack| attack.map_id == mob.map_id)
}

#[derive(Clone, Copy, Deserialize)]
pub(crate) struct CombatProfile {
    pub aggressive: bool,
    attack_ms: u64,
    pub attack_range: f64,
    pub sight: u16,
    pub chase_radius: u16,
    pub speed: u16,
}

impl CombatProfile {
    pub fn attack_interval(self) -> Duration {
        Duration::from_millis(self.attack_ms)
    }
}

const LEGACY_PROFILE: CombatProfile = CombatProfile {
    aggressive: false,
    attack_ms: 2_000,
    attack_range: 750.0,
    sight: 0,
    chase_radius: 2_500,
    speed: 0,
};

#[derive(Deserialize)]
struct Catalog {
    static_spawns: HashSet<(i16, i32)>,
    monsters: HashMap<i32, CombatProfile>,
}

/// Static map objects are excluded even when the same species can fight elsewhere.
pub(crate) fn profile(mob: &MobSummary) -> Option<CombatProfile> {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    let catalog = CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("modern_mob_combat.json"))
            .expect("valid Pack03 monster combat catalog")
    });
    if catalog.static_spawns.contains(&(mob.map_id, mob.type_id)) {
        return None;
    }
    Some(catalog.monsters.get(&mob.type_id).copied().unwrap_or(LEGACY_PROFILE))
}
