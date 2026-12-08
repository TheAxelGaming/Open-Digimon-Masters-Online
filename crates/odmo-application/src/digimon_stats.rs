use std::{collections::HashMap, sync::LazyLock};

use odmo_types::PartnerSlotSnapshot;
use serde::Deserialize;

#[derive(Deserialize)]
struct Catalog {
    species: HashMap<i32, Species>,
    growth: HashMap<u16, HashMap<u8, [i32; 7]>>,
    evolution_percent: HashMap<u8, i32>,
}

#[derive(Deserialize)]
struct Species {
    growth: u16,
    evolution: u8,
    hp: i32,
    ds: i32,
    defensa: i32,
    evasion: i32,
    velocidad_movimiento: i32,
    critico: i32,
    ataque: i32,
    velocidad_ataque: i32,
    alcance_ataque: i32,
    acierto: i32,
}

static CATALOG: LazyLock<Catalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!("modern_digimon_stats.json"))
        .expect("valid Pack03 Digimon stat catalog")
});

struct Stats {
    hp: i32,
    ds: i32,
    de: i32,
    ev: i32,
    ms: i32,
    cc: i32,
    at: i32,
    as_value: i32,
    ar: i32,
    ht: i32,
}

fn calculate(type_id: i32, level: u8, size: i16) -> Option<Stats> {
    let species = CATALOG.species.get(&type_id)?;
    let &[hp, ds, de, ev, cc, at, ht] = CATALOG.growth.get(&species.growth)?.get(&level)?;
    let percentage = *CATALOG.evolution_percent.get(&species.evolution)?;
    // The client stores size as 1/10000 of the original scale and truncates each term.
    let size_scale = f32::from(size.max(1)) * 0.0001;
    let growth_scale = (percentage - 100) as f32 * 0.01;
    let scaled = |base: i32| (base as f32 * size_scale) as i32;
    let boosted = |growth: i32| growth + (growth as f32 * growth_scale) as i32;
    Some(Stats {
        hp: (scaled(species.hp) + boosted(hp)).max(1),
        ds: (species.ds + boosted(ds)).max(1),
        de: scaled(species.defensa) + boosted(de),
        ev: species.evasion + ev,
        ms: species.velocidad_movimiento,
        cc: scaled(species.critico) + cc,
        at: scaled(species.ataque) + boosted(at),
        as_value: species.velocidad_ataque,
        ar: species.alcance_ataque,
        ht: species.acierto + ht,
    })
}

/// Initialize an unmodified new partner from the Pack03 species and growth data.
pub fn initialize(slot: &mut PartnerSlotSnapshot) {
    let Some(stats) = calculate(slot.digimon_type, slot.level, slot.size) else {
        return;
    };
    slot.hp = stats.hp;
    slot.ds = stats.ds;
    slot.current_hp = stats.hp;
    slot.current_ds = stats.ds;
    slot.de = stats.de;
    slot.ev = stats.ev;
    slot.ms = stats.ms;
    slot.cc = stats.cc;
    slot.at = stats.at;
    slot.as_value = stats.as_value;
    slot.ar = stats.ar;
    slot.ht = stats.ht;
}

/// Apply the base stat difference while retaining the contributions already in the roster.
pub(crate) fn evolve(slot: &mut PartnerSlotSnapshot, target_type: i32) -> bool {
    let old_type = slot.digimon_type;
    slot.digimon_type = target_type;
    let Some(old) = calculate(old_type, slot.level, slot.size) else {
        return false;
    };
    let Some(new) = calculate(target_type, slot.level, slot.size) else {
        return false;
    };
    let changed = |value: i32, previous: i32, next: i32| {
        value.saturating_add(next - previous).max(0)
    };
    let hp = changed(slot.hp, old.hp, new.hp).max(1);
    let ds = changed(slot.ds, old.ds, new.ds).max(1);
    slot.current_hp = proportional_resource(slot.current_hp, slot.hp, hp);
    slot.current_ds = proportional_resource(slot.current_ds, slot.ds, ds);
    slot.hp = hp;
    slot.ds = ds;
    slot.de = changed(slot.de, old.de, new.de);
    slot.ev = changed(slot.ev, old.ev, new.ev);
    slot.ms = changed(slot.ms, old.ms, new.ms);
    slot.cc = changed(slot.cc, old.cc, new.cc);
    slot.at = changed(slot.at, old.at, new.at);
    slot.as_value = changed(slot.as_value, old.as_value, new.as_value);
    slot.ar = changed(slot.ar, old.ar, new.ar);
    slot.ht = changed(slot.ht, old.ht, new.ht);
    true
}

fn proportional_resource(current: i32, old_max: i32, new_max: i32) -> i32 {
    if current <= 0 {
        return 0;
    }
    let scaled = i64::from(current) * i64::from(new_max) / i64::from(old_max.max(1));
    scaled.clamp(1, i64::from(new_max)) as i32
}
