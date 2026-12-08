use std::{collections::HashMap, sync::LazyLock};

use odmo_types::QuestProgressSnapshot;
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct KillObjective {
    pub slot: u8,
    monster: i32,
    pub required: u8,
}

#[derive(Debug, PartialEq, Eq)]
pub struct QuestKillUpdate {
    pub quest_id: i16,
    pub slot: u8,
    pub count: u8,
}

pub(crate) fn objectives(quest_id: i16) -> &'static [KillObjective] {
    // Generated from active v487 Quest.bin monster objectives without secondary parameters.
    static CATALOG: LazyLock<HashMap<i16, Vec<KillObjective>>> = LazyLock::new(|| {
        serde_json::from_str(include_str!("v487_quest_kills.json"))
            .expect("valid v487 quest kill catalog")
    });
    CATALOG.get(&quest_id).map_or(&[], Vec::as_slice)
}

/// Update the character's persisted objectives after a confirmed monster defeat.
pub fn credit(progress: &mut QuestProgressSnapshot, monster: i32) -> Vec<QuestKillUpdate> {
    let mut updates = Vec::new();
    for quest in &mut progress.in_progress {
        for objective in objectives(quest.quest_id) {
            let count = &mut quest.goals[usize::from(objective.slot)];
            if objective.monster != monster || *count >= i16::from(objective.required) {
                continue;
            }
            *count = (*count).max(0) + 1;
            updates.push(QuestKillUpdate {
                quest_id: quest.quest_id,
                slot: objective.slot,
                count: *count as u8,
            });
        }
    }
    updates
}
