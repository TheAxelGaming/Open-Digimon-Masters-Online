ALTER TABLE map_mobs
    ADD COLUMN spawn_x integer,
    ADD COLUMN spawn_y integer,
    ADD COLUMN respawn_at timestamptz,
    ADD COLUMN respawn_delay_seconds integer NOT NULL DEFAULT 15 CHECK (respawn_delay_seconds >= 5);

UPDATE map_mobs SET spawn_x = x, spawn_y = y,
    respawn_at = CASE WHEN respawn AND NOT alive AND current_hp = 0
                      THEN now() + interval '15 seconds' END;

CREATE INDEX map_mobs_respawn_due_idx ON map_mobs (respawn_at)
    WHERE respawn_at IS NOT NULL AND respawn AND NOT alive;

CREATE FUNCTION map_mob_track_spawn_and_death() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    IF TG_OP = 'INSERT' THEN
        NEW.spawn_x := COALESCE(NEW.spawn_x, NEW.x);
        NEW.spawn_y := COALESCE(NEW.spawn_y, NEW.y);
    ELSIF OLD.alive AND NOT NEW.alive AND NEW.current_hp = 0 AND NEW.respawn THEN
        NEW.respawn_at := clock_timestamp() + make_interval(secs => NEW.respawn_delay_seconds);
    END IF;
    RETURN NEW;
END;
$$;

CREATE TRIGGER map_mob_track_spawn_and_death
    BEFORE INSERT OR UPDATE OF alive ON map_mobs
    FOR EACH ROW EXECUTE FUNCTION map_mob_track_spawn_and_death();

CREATE TABLE map_mob_patrols (
    mob_id bigint PRIMARY KEY REFERENCES map_mobs(id) ON DELETE CASCADE,
    waypoint_x integer NOT NULL CHECK (waypoint_x > 0),
    waypoint_y integer NOT NULL CHECK (waypoint_y > 0),
    next_move_at timestamptz NOT NULL DEFAULT now()
);

-- Short patrols in the flat schoolyard, toward the center of the spawn group.
INSERT INTO map_mob_patrols (mob_id, waypoint_x, waypoint_y, next_move_at)
SELECT id, (spawn_x * 2 + 34316) / 3, (spawn_y * 2 + 30699) / 3,
       now() + make_interval(secs => (handler % 8)::double precision)
FROM map_mobs
WHERE map_id = 105 AND type_id = 71500
  AND spawn_x BETWEEN 34000 AND 34600 AND spawn_y BETWEEN 30300 AND 31000
  AND (spawn_x, spawn_y) <> (34316, 30699);

CREATE FUNCTION tick_map_mobs() RETURNS void LANGUAGE plpgsql AS $$
DECLARE
    tick_time timestamptz := clock_timestamp();
BEGIN
    IF NOT pg_try_advisory_xact_lock(1057607) THEN
        RETURN;
    END IF;

    WITH revived AS (
        UPDATE map_mobs
        SET x = spawn_x, y = spawn_y, previous_x = spawn_x, previous_y = spawn_y,
        current_hp = max_hp, current_ds = max_ds, alive = true,
        active_debuffs = '[]'::jsonb, respawn_at = NULL
        WHERE respawn AND NOT alive AND current_hp = 0 AND respawn_at <= tick_time
        RETURNING id
    )
    UPDATE map_mob_patrols
    SET next_move_at = tick_time + interval '8 seconds'
    WHERE mob_id IN (SELECT id FROM revived);

    WITH ready AS (
        UPDATE map_mob_patrols AS patrol
        SET next_move_at = tick_time + interval '8 seconds'
        FROM map_mobs AS mob
        WHERE mob.id = patrol.mob_id AND mob.alive AND mob.current_hp = mob.max_hp
          AND mob.active_debuffs = '[]'::jsonb AND patrol.next_move_at <= tick_time
        RETURNING patrol.mob_id, patrol.waypoint_x, patrol.waypoint_y
    )
    UPDATE map_mobs AS mob
    SET previous_x = mob.x, previous_y = mob.y,
        x = CASE WHEN (mob.x, mob.y) = (mob.spawn_x, mob.spawn_y)
                 THEN ready.waypoint_x ELSE mob.spawn_x END,
        y = CASE WHEN (mob.x, mob.y) = (mob.spawn_x, mob.spawn_y)
                 THEN ready.waypoint_y ELSE mob.spawn_y END
    FROM ready
    WHERE mob.id = ready.mob_id AND mob.alive AND mob.current_hp = mob.max_hp;
END;
$$;
