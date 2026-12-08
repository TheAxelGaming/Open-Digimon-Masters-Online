use odmo_types::{EvolutionAsset, PartnerEvolutionSnapshot, PartnerSlotSnapshot};
use serde::Deserialize;
use std::{collections::HashMap, sync::LazyLock};

#[derive(Deserialize)]
struct MasteryCatalog {
    stages: HashMap<u8, MasteryStage>,
    forms: HashMap<i32, (u8, [Option<u8>; 4])>,
}

#[derive(Deserialize)]
struct MasteryStage {
    initial_cap: u8,
    thresholds: Vec<u32>,
}

static CATALOG: LazyLock<MasteryCatalog> = LazyLock::new(|| {
    serde_json::from_str(include_str!("modern_skill_mastery.json"))
        .expect("valid Digimon skill mastery tables")
});

pub fn initialize_limits(evolution: &mut PartnerEvolutionSnapshot) {
    let Some((stage, caps)) = CATALOG.forms.get(&evolution.evolution_type) else {
        return;
    };
    let Some(stage) = CATALOG.stages.get(stage) else {
        return;
    };
    for (index, cap) in caps.iter().enumerate() {
        let Some(cap) = cap else { continue };
        if evolution.max_skill_levels.len() <= index {
            evolution.max_skill_levels.resize(index + 1, 0);
        }
        if evolution.skill_levels.len() <= index {
            evolution.skill_levels.resize(index + 1, 0);
        }
        if evolution.max_skill_levels[index] == 0 {
            evolution.max_skill_levels[index] =
                stage.initial_cap.min(*cap).max(evolution.skill_levels[index].min(*cap));
        }
    }
}

pub fn initialize_partner(partner: &mut PartnerSlotSnapshot, families: &[EvolutionAsset]) {
    if partner.evolutions.is_empty() {
        let base = if partner.model > 0 { partner.model } else { partner.digimon_type };
        if let Some(family) = families.iter().find(|family| family.base_type == base) {
            if family.lines.iter().any(|line| line.type_id == partner.digimon_type) {
                partner.evolutions = family.lines.iter().enumerate().map(|(index, line)| {
                    let unlocked = index == 0 || line.type_id == partner.digimon_type
                        || (line.enabled != 0 && line.unlock_level <= 1
                            && line.unlock_quest_id == 0 && line.unlock_item_section == 0
                            && line.open_qualification == 0);
                    PartnerEvolutionSnapshot {
                        evolution_type: line.type_id,
                        unlocked: u8::from(unlocked),
                        ..PartnerEvolutionSnapshot::default()
                    }
                }).collect();
            }
        }
    }
    for evolution in &mut partner.evolutions {
        initialize_limits(evolution);
    }
}

pub struct SkillExperienceAward {
    pub partner_slot: u8,
    pub form: i32,
    pub gain: u32,
}

pub struct SkillMasteryUpdate {
    pub evolution_slot: u8,
    pub experience: u32,
    pub mastery: u8,
    pub points: u8,
    pub leveled: bool,
}

impl SkillExperienceAward {
    pub fn apply(&self, partner: &mut PartnerSlotSnapshot) -> Option<SkillMasteryUpdate> {
        if partner.slot != self.partner_slot || partner.digimon_type != self.form {
            return None;
        }
        let (index, evolution) = partner.evolutions.iter_mut().enumerate()
            .find(|(_, evolution)| evolution.evolution_type == self.form)?;
        let evolution_slot = u8::try_from(index + 1).ok()?;
        let (stage, _) = CATALOG.forms.get(&self.form)?;
        let stage = CATALOG.stages.get(stage)?;
        initialize_limits(evolution);

        let old_mastery = evolution.skill_mastery;
        let mut experience = u64::try_from(evolution.skill_experience).unwrap_or_default()
            + u64::from(self.gain);
        while let Some(&threshold) = stage.thresholds.get(usize::from(evolution.skill_mastery)) {
            if experience < u64::from(threshold) {
                break;
            }
            experience -= u64::from(threshold);
            evolution.skill_mastery += 1;
            // v487's skill point notification grants two SP per mastery level.
            evolution.skill_points = evolution.skill_points.saturating_add(2);
        }
        if usize::from(evolution.skill_mastery) >= stage.thresholds.len() {
            experience = 0;
        }
        evolution.skill_experience = experience as i32;

        Some(SkillMasteryUpdate {
            evolution_slot,
            experience: experience as u32,
            mastery: evolution.skill_mastery,
            points: evolution.skill_points,
            leveled: evolution.skill_mastery > old_mastery,
        })
    }
}
