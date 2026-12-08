use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

use odmo_types::{CharacterSummary, MobSummary};
use serde::Deserialize;

#[derive(Deserialize)]
struct Catalog {
    forms: HashMap<i32, [Option<DirectSkill>; 5]>,
}

#[derive(Deserialize)]
pub(crate) struct DirectSkill {
    pub id: u32,
    pub hp: i32,
    pub ds: i32,
    pub level: u8,
    pub range: f64,
    pub cooldown_ms: u64,
    power: i32,
    per_level: i32,
}

pub(crate) fn direct_skill(form: i32, slot: u8) -> Option<&'static DirectSkill> {
    static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
        serde_json::from_str(include_str!("modern_partner_skills.json"))
            .expect("valid Pack03 attack skill catalog")
    });
    CATALOG.forms.get(&form)?.get(usize::from(slot))?.as_ref()
}

impl DirectSkill {
    pub fn power(&self, skill_level: u8) -> i32 {
        self.power.saturating_add(i32::from(skill_level) * self.per_level).max(1)
    }
}

#[derive(Deserialize)]
pub(crate) struct MemoryHeal {
    pub hp: i32,
    pub ds: i32,
    pub level: u8,
    pub cooldown_ms: u32,
    pub memory_chips: i32,
    pub healing_percent: i32,
}

pub(crate) fn memory_heal(code: u32) -> Option<&'static MemoryHeal> {
    static CATALOG: LazyLock<HashMap<u32, MemoryHeal>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("modern_memory_healing.json"))
            .expect("valid Pack03 memory healing catalog")
    });
    CATALOG.get(&code)
}

/// Expected caster state and resource costs for an attack committed with the monster hit.
pub struct PartnerCastCost<'a> {
    pub observed: &'a CharacterSummary,
    pub hp: i32,
    pub ds: i32,
}

impl PartnerCastCost<'_> {
    pub fn apply(&self, current: &mut CharacterSummary, mob: &MobSummary) -> bool {
        let expected = self.observed;
        if current.id != expected.id
            || current.map_id != mob.map_id || current.channel != mob.channel
            || current.partner_x != expected.partner_x || current.partner_y != expected.partner_y
            || current.partner_handler != expected.partner_handler
            || current.partner_current_slot != expected.partner_current_slot
            || current.partner_current_type != expected.partner_current_type
            || current.partner_current_hp != expected.partner_current_hp
            || current.partner_current_ds != expected.partner_current_ds
            || current.partner_slots != expected.partner_slots
            || current.current_hp <= 0
            || self.hp < 0 || self.ds < 0
            || current.partner_current_hp <= self.hp || current.partner_current_ds < self.ds
        {
            return false;
        }
        let Some(active) = current.partner_slots.iter_mut().find(|partner| {
            partner.slot == current.partner_current_slot && partner.digimon_type == current.partner_current_type
        }) else {
            return false;
        };
        current.partner_current_hp -= self.hp;
        current.partner_current_ds -= self.ds;
        active.current_hp = current.partner_current_hp;
        active.current_ds = current.partner_current_ds;
        true
    }
}

type CooldownKey = (u64, u8, u32);

#[derive(Default)]
pub(crate) struct Cooldowns(Mutex<HashMap<CooldownKey, Option<Instant>>>);

pub(crate) struct CastReservation<'a> {
    cooldowns: &'a Cooldowns,
    key: CooldownKey,
    committed: bool,
}

impl Cooldowns {
    pub fn reserve(&self, character: &CharacterSummary, skill: &DirectSkill) -> Option<CastReservation<'_>> {
        let now = Instant::now();
        let key = (character.id, character.partner_current_slot, skill.id);
        let mut state = self.0.lock().expect("partner skill cooldowns");
        state.retain(|_, deadline| deadline.is_none_or(|deadline| deadline > now));
        if state.contains_key(&key) {
            return None;
        }
        state.insert(key, None);
        Some(CastReservation { cooldowns: self, key, committed: false })
    }
}

impl CastReservation<'_> {
    pub fn commit(mut self, cooldown_ms: u64) {
        let deadline = Instant::now() + Duration::from_millis(cooldown_ms);
        self.cooldowns.0.lock().expect("partner skill cooldowns")
            .insert(self.key, Some(deadline));
        self.committed = true;
    }
}

impl Drop for CastReservation<'_> {
    fn drop(&mut self) {
        if !self.committed {
            self.cooldowns.0.lock().expect("partner skill cooldowns").remove(&self.key);
        }
    }
}
