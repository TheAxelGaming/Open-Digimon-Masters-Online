use anyhow::Context;
use odmo_application::game::{BossRespawn, EnemyGroundHit, EnemyGroundImpact, MapMobRepository};
use odmo_application::partner_skills::PartnerCastCost;
use odmo_application::quest_kills::{self, QuestKillUpdate};
use odmo_types::{ActiveBuffSnapshot, MobSummary, QuestProgressSnapshot};

use super::PgRepository;
use super::convert::{decode_jsonb, i16_to_u8, i32_to_u32, i64_to_u64, u64_to_i64};

#[derive(Debug, sqlx::FromRow)]
struct MobRow {
    id: i64,
    map_id: i16,
    channel: i16,
    handler: i32,
    type_id: i32,
    model: i32,
    name: String,
    level: i16,
    x: i32,
    y: i32,
    previous_x: i32,
    previous_y: i32,
    current_hp: i32,
    max_hp: i32,
    respawn: bool,
    active_debuffs: serde_json::Value,
}

fn row_to_mob(r: MobRow) -> anyhow::Result<MobSummary> {
    let debuffs: Vec<ActiveBuffSnapshot> =
        decode_jsonb(r.active_debuffs, "map_mobs", "active_debuffs", r.id)?;

    Ok(MobSummary {
        id: i64_to_u64(r.id, "map_mobs.id")?,
        map_id: r.map_id,
        channel: i16_to_u8(r.channel, "map_mobs.channel")?,
        handler: i32_to_u32(r.handler, "map_mobs.handler")?,
        type_id: r.type_id,
        model: r.model,
        name: r.name,
        level: i16_to_u8(r.level, "map_mobs.level")?,
        x: r.x,
        y: r.y,
        previous_x: r.previous_x,
        previous_y: r.previous_y,
        current_hp: r.current_hp,
        max_hp: r.max_hp,
        grow_stack: 0,
        disposed_objects: 0,
        respawn: r.respawn,
        active_debuffs: debuffs,
    })
}

impl PgRepository {
    pub async fn tick_map_mobs(&self) -> anyhow::Result<()> {
        sqlx::query("SELECT tick_map_mobs()")
            .execute(self.pool())
            .await
            .context("failed to tick map mobs")?;
        Ok(())
    }
}

fn patrol_step(
    spawn: (i32, i32),
    waypoint: (i32, i32),
    position: (i32, i32),
    target: (i32, i32),
    max_step: f64,
) -> Option<(i32, i32)> {
    let axis_x = f64::from(waypoint.0) - f64::from(spawn.0);
    let axis_y = f64::from(waypoint.1) - f64::from(spawn.1);
    let length = axis_x.hypot(axis_y);
    if length == 0.0 {
        return None;
    }
    let unit_x = axis_x / length;
    let unit_y = axis_y / length;
    let project = |(x, y): (i32, i32)| {
        ((f64::from(x) - f64::from(spawn.0)) * unit_x
            + (f64::from(y) - f64::from(spawn.1)) * unit_y)
            .clamp(0.0, length)
    };
    let position_at = |along: f64| {
        (f64::from(spawn.0) + along * unit_x, f64::from(spawn.1) + along * unit_y)
    };
    let current_along = project(position);
    let current_projected = position_at(current_along);
    // Both axes are rounded when a position is stored. Reject genuinely off-route mobs.
    if (f64::from(position.0) - current_projected.0)
        .hypot(f64::from(position.1) - current_projected.1) > 1.0
    {
        return None;
    }
    let step = (project(target) - current_along).clamp(-max_step, max_step);
    let (x, y) = position_at((current_along + step).clamp(0.0, length));
    let destination = (x.round() as i32, y.round() as i32);
    (destination != position).then_some(destination)
}

#[async_trait::async_trait]
impl MapMobRepository for PgRepository {
    async fn mobs_by_map(&self, map_id: i16, channel: u8) -> anyhow::Result<Vec<MobSummary>> {
        let pool = self.pool().clone();
        let ch = i16::from(channel);
        let rows = sqlx::query_as!(
            MobRow,
            "SELECT id, map_id, channel, handler, type_id, model, name, level, \
             x, y, previous_x, previous_y, current_hp, max_hp, respawn, active_debuffs \
             FROM map_mobs WHERE map_id = $1 AND channel = $2 ORDER BY handler",
            map_id,
            ch
        )
        .fetch_all(&pool)
        .await
        .context("failed to query mobs by map")?;

        rows.into_iter().map(row_to_mob).collect()
    
    }

    async fn boss_respawns(&self, map_id: i16, channel: u8) -> anyhow::Result<Vec<BossRespawn>> {
        // The timer only lists configured bosses. For recurring spawns the map tick owns
        // the deadline and the transition back to alive.
        let rows = sqlx::query_as::<_, (i32, i32, Option<i32>)>(
            "SELECT timer.target_mob_type, timer.source_mob_type,
                    CASE WHEN spawn.alive OR (spawn.respawn_at IS NULL AND timer.state = 2)
                         THEN NULL
                         ELSE LEAST(2147483647, GREATEST(0, CEIL(EXTRACT(EPOCH FROM
                              COALESCE(spawn.respawn_at, timer.respawn_at) - statement_timestamp()))))::integer
                    END
             FROM world_boss_respawn_state AS timer
             CROSS JOIN LATERAL (
                 SELECT COALESCE(BOOL_OR(mob.alive AND mob.current_hp > 0), FALSE) AS alive,
                        MIN(mob.respawn_at) FILTER (WHERE NOT mob.alive AND mob.respawn) AS respawn_at
                 FROM map_mobs AS mob
                 WHERE mob.map_id = timer.map_id AND mob.channel = timer.channel
                   AND mob.type_id = timer.target_mob_type
             ) AS spawn
             WHERE timer.map_id = $1 AND timer.channel = $2 AND timer.state <> 0
             ORDER BY timer.target_mob_type, timer.source_mob_type
             LIMIT 255",
        )
        .bind(map_id)
        .bind(i16::from(channel))
        .fetch_all(self.pool())
        .await
        .context("failed to query boss respawn timers")?;
        Ok(rows.into_iter().map(|(target_mob_type, source_mob_type, remaining_seconds)| BossRespawn {
            target_mob_type, source_mob_type, remaining_seconds,
        }).collect())
    }

    async fn reset_disengaged_mob(&self, mob: &MobSummary) -> anyhow::Result<bool> {
        let id = i64::try_from(mob.id).context("mob id is outside PostgreSQL bigint range")?;
        let reset = sqlx::query(
            "UPDATE map_mobs
             SET previous_x = x, previous_y = y, x = COALESCE(spawn_x, x),
                 y = COALESCE(spawn_y, y), current_hp = max_hp, current_ds = max_ds,
                 active_debuffs = '[]'::jsonb
             WHERE id = $1 AND alive AND current_hp > 0 AND current_hp = $2",
        )
        .bind(id)
        .bind(mob.current_hp)
        .execute(self.pool())
        .await
        .context("failed to reset disengaged mob")?;
        Ok(reset.rows_affected() != 0)
    }

    async fn chase_on_patrol(
        &self,
        mob: &MobSummary,
        target: (i32, i32),
        max_step: f64,
    ) -> anyhow::Result<Option<(i32, i32)>> {
        if !max_step.is_finite() || max_step < 0.0 {
            return Ok(None);
        }
        let id = u64_to_i64(mob.id, "map_mobs.id")?;
        let mut tx = self.pool().begin().await?;
        // Patrol ticks lock the route before updating the mob. Use the same order.
        let route = sqlx::query_as::<_, (i32, i32, i32, i32)>(
            "SELECT mob.spawn_x, mob.spawn_y, route.waypoint_x, route.waypoint_y
             FROM map_mob_patrols AS route JOIN map_mobs AS mob ON mob.id = route.mob_id
             WHERE mob.id = $1 AND mob.alive AND mob.current_hp > 0
               AND mob.spawn_x > 0 AND mob.spawn_y > 0
             FOR UPDATE OF route",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((spawn_x, spawn_y, waypoint_x, waypoint_y)) = route else {
            tx.rollback().await?;
            return Ok(None);
        };
        let position = (mob.x, mob.y);
        let destination = (max_step > 0.0)
            .then(|| patrol_step((spawn_x, spawn_y), (waypoint_x, waypoint_y), position, target, max_step))
            .flatten();
        let (x, y) = destination.unwrap_or(position);
        let moved = if destination.is_some() {
            sqlx::query(
                "UPDATE map_mobs SET previous_x = x, previous_y = y, x = $2, y = $3
                 WHERE id = $1 AND alive AND current_hp = $4 AND x = $5 AND y = $6
                   AND active_debuffs = '[]'::jsonb",
            )
            .bind(id)
            .bind(x)
            .bind(y)
            .bind(mob.current_hp)
            .bind(mob.x)
            .bind(mob.y)
            .execute(&mut *tx)
            .await?
            .rows_affected() == 1
        } else {
            false
        };
        if destination.is_none() || moved {
            sqlx::query(
                "UPDATE map_mob_patrols SET next_move_at =
                     GREATEST(next_move_at, clock_timestamp() + interval '8 seconds')
                 WHERE mob_id = $1",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(destination.filter(|_| moved))
    }

    async fn commit_enemy_ground_hit(
        &self, mob: &MobSummary, character_id: u64, impact: EnemyGroundImpact,
    ) -> anyhow::Result<Option<EnemyGroundHit>> {
        let id = u64_to_i64(mob.id, "map_mobs.id")?;
        let character_id = u64_to_i64(character_id, "characters.id")?;
        let mut tx = self.pool().begin().await?;
        // Use the same mob-before-character lock order as cast and quest credit.
        let alive = sqlx::query_scalar::<_, i64>(
            "SELECT id FROM map_mobs
             WHERE id = $1 AND map_id = $2 AND channel = $3 AND type_id = $4
               AND alive AND current_hp > 0 FOR UPDATE",
        )
        .bind(id).bind(mob.map_id).bind(i16::from(mob.channel)).bind(mob.type_id)
        .fetch_optional(&mut *tx).await?;
        if alive.is_none() {
            tx.rollback().await?;
            return Ok(None);
        }
        let mut character = super::character_repo::lock_character_conn(&mut tx, character_id).await?;
        let Some(hit) = impact.apply(mob, &mut character) else {
            tx.rollback().await?;
            return Ok(None);
        };
        sqlx::query("UPDATE characters SET partner_current_hp = $2, partner_slots = $3 WHERE id = $1")
            .bind(character_id).bind(hit.hp).bind(serde_json::to_value(character.partner_slots)?)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Some(hit))
    }

    async fn commit_mob_hit_with_cast(
        &self,
        mob: &MobSummary,
        current_hp: i32,
        character_id: u64,
        cost: Option<PartnerCastCost<'_>>,
    ) -> anyhow::Result<Option<Vec<QuestKillUpdate>>> {
        let id = u64_to_i64(mob.id, "map_mobs.id")?;
        let hp = current_hp.max(0);
        let mut tx = self.pool().begin().await?;
        let updated = sqlx::query(
            "UPDATE map_mobs SET current_hp = $1, alive = ($1 > 0) \
             WHERE id = $2 AND alive AND current_hp = $3 AND current_hp > 0
               AND (NOT $4 OR (map_id = $5 AND channel = $6 AND x = $7 AND y = $8))",
        )
        .bind(hp)
        .bind(id)
        .bind(mob.current_hp)
        .bind(cost.is_some())
        .bind(mob.map_id)
        .bind(i16::from(mob.channel))
        .bind(mob.x)
        .bind(mob.y)
        .execute(&mut *tx)
        .await
        .context("failed to update mob hp")?;
        if updated.rows_affected() == 0 {
            tx.rollback().await?;
            return Ok(None);
        }

        let mut updates = Vec::new();
        if let Some(cost) = cost {
            let character_id = u64_to_i64(character_id, "characters.id")?;
            let mut character = super::character_repo::lock_character_conn(&mut tx, character_id).await?;
            if !cost.apply(&mut character, mob) {
                tx.rollback().await?;
                return Ok(None);
            }
            if hp == 0 {
                updates = quest_kills::credit(&mut character.quest_progress, mob.type_id);
            }
            sqlx::query(
                "UPDATE characters SET partner_current_hp = $2, partner_current_ds = $3,
                     partner_slots = $4, quest_progress = $5 WHERE id = $1",
            )
            .bind(character_id)
            .bind(character.partner_current_hp)
            .bind(character.partner_current_ds)
            .bind(serde_json::to_value(character.partner_slots)?)
            .bind(serde_json::to_value(character.quest_progress)?)
            .execute(&mut *tx)
            .await
            .context("failed to commit partner skill resource costs")?;
        } else if hp == 0 {
            let character_id = u64_to_i64(character_id, "characters.id")?;
            let snapshot: serde_json::Value = sqlx::query_scalar(
                "SELECT quest_progress FROM characters WHERE id = $1 FOR UPDATE",
            )
            .bind(character_id)
            .fetch_one(&mut *tx)
            .await
            .context("failed to read quest progress for a monster defeat")?;
            let mut progress: QuestProgressSnapshot =
                decode_jsonb(snapshot, "characters", "quest_progress", character_id)?;
            updates = quest_kills::credit(&mut progress, mob.type_id);
            if !updates.is_empty() {
                sqlx::query("UPDATE characters SET quest_progress = $1 WHERE id = $2")
                    .bind(serde_json::to_value(&progress)?)
                    .bind(character_id)
                    .execute(&mut *tx)
                    .await
                    .context("failed to credit monster defeat")?;
            }
        }
        tx.commit().await.context("failed to commit monster hit")?;
        Ok(Some(updates))
    }
}
