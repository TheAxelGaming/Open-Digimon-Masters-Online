use std::{collections::{HashMap, HashSet}, sync::LazyLock};

use odmo_types::CharacterSummary;
use serde::Deserialize;

#[derive(Deserialize)]
struct Rules {
    achievements: HashSet<u32>,
    supported: HashMap<i16, QuestRules>,
    regions: HashMap<i16, Vec<(i32, i32, i32)>>,
}

#[derive(Deserialize)]
struct QuestRules {
    requirements: Vec<Requirement>,
    goals: Vec<Goal>,
}

#[derive(Deserialize)]
struct Requirement {
    kind: u8,
    id: i32,
}

#[derive(Deserialize)]
pub(crate) struct Goal {
    pub slot: u8,
    kind: u8,
    pub id: i32,
    pub amount: i32,
    #[serde(default)]
    locations: Vec<(i16, i32, i32)>,
}

impl Goal {
    pub fn consumes_item(&self) -> bool {
        self.kind == 1
    }

    pub fn is_region(&self) -> bool {
        self.kind == 3
    }

    pub fn requires_location(&self) -> bool {
        matches!(self.kind, 3 | 4)
    }

    pub fn accepts_position(&self, character: &CharacterSummary) -> bool {
        match self.kind {
            3 => region_at(character) == Some(self.id),
            4 => {
                const TALK_DISTANCE: i32 = 500;
                self.locations.iter().any(|&(map, x, y)| {
                    map == character.map_id && in_circle(character, x, y, TALK_DISTANCE)
                })
            }
            _ => false,
        }
    }

    pub fn current(&self, character: &CharacterSummary, saved_count: i16) -> i32 {
        match self.kind {
            1 => character.inventory.items.iter()
                .filter(|item| item.item_id == self.id && item.amount > 0)
                .fold(0i32, |count, item| count.saturating_add(item.amount)),
            3 | 4 => i32::from(saved_count).clamp(0, self.amount),
            9 => i32::from(i32::from(character.level) >= self.id),
            10 => i32::from(character.partner_current_type == self.id),
            _ => 0,
        }
    }
}

static RULES: LazyLock<Rules> = LazyLock::new(|| {
    serde_json::from_str(include_str!("modern_quest_rules.json"))
        .expect("valid Pack03 quest rules")
});

fn in_circle(character: &CharacterSummary, x: i32, y: i32, radius: i32) -> bool {
    let dx = character.x as f32 - x as f32;
    let dy = character.y as f32 - y as f32;
    (dx * dx + dy * dy).sqrt() < radius as f32
}

pub(crate) fn region_at(character: &CharacterSummary) -> Option<i32> {
    let regions = RULES.regions.get(&character.map_id)?;
    let index = regions.iter().position(|&(x, y, radius)| in_circle(character, x, y, radius))?;
    Some(i32::from(character.map_id) * 1000 + i32::try_from(index).ok()?)
}

pub(crate) fn can_accept(quest_id: i16, character: &CharacterSummary) -> bool {
    RULES.supported.get(&quest_id).is_none_or(|quest| {
        quest.requirements.iter().all(|rule| match rule.kind {
            0 => super::game::quest_completed(&character.quest_progress, rule.id),
            1 => i32::from(character.level) >= rule.id,
            3 => i32::from(character.partner_level) >= rule.id,
            4 => character.partner_current_type == rule.id,
            9 => character.model == rule.id,
            10 => !super::game::quest_in_progress(&character.quest_progress, rule.id),
            11 => !super::game::quest_completed(&character.quest_progress, rule.id),
            _ => false,
        })
    })
}

pub(crate) fn goals(quest_id: i16) -> &'static [Goal] {
    RULES.supported.get(&quest_id).map_or(&[], |quest| quest.goals.as_slice())
}

pub(crate) fn is_achievement(quest_id: u32) -> bool {
    RULES.achievements.contains(&quest_id)
}
