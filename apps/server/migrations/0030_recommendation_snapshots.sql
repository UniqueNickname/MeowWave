-- Шаблоны тематических подборок. Предикат описывает жёсткий фильтр по полям каталога;
-- предикаты по тегам появятся вместе с тегами, сейчас допустим только год выпуска (decade).
CREATE TABLE recommendation_templates (
    id TEXT PRIMARY KEY NOT NULL,
    version TEXT NOT NULL,
    title_key TEXT NOT NULL,
    predicate TEXT NOT NULL CHECK (json_valid(predicate) AND json_type(predicate) = 'object'),
    size INTEGER NOT NULL CHECK (size > 0),
    min_candidates INTEGER NOT NULL CHECK (min_candidates > 0)
) STRICT;

INSERT INTO recommendation_templates (id, version, title_key, predicate, size, min_candidates) VALUES
    ('decade_2020s', '1', 'thematic.decade_2020s', '{"decade":2020}', 30, 10),
    ('decade_2010s', '1', 'thematic.decade_2010s', '{"decade":2010}', 30, 10);

-- Опубликованные снимки персональных подборок: детерминированный id по владельцу,
-- виду, слоту и шаблону повторяет публикацию при перезапуске сервера.
CREATE TABLE recommendation_runs (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('daily_mix', 'weekly_releases', 'thematic')),
    slot TEXT NOT NULL,
    template_id TEXT REFERENCES recommendation_templates (id),
    config_version TEXT NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('ready', 'partial', 'stale')),
    profile_version INTEGER,
    title_vars TEXT CHECK (title_vars IS NULL OR (json_valid(title_vars) AND json_type(title_vars) = 'object')),
    published_at INTEGER NOT NULL,
    UNIQUE (user_id, kind, slot, template_id)
) STRICT;

-- Пары (владелец, вид, слот) уникальны и для нетематических снимков, где template_id IS NULL.
CREATE UNIQUE INDEX recommendation_runs_plain ON recommendation_runs (user_id, kind, slot)
    WHERE template_id IS NULL;
CREATE INDEX recommendation_runs_owner_idx ON recommendation_runs (user_id, published_at DESC, id DESC);

CREATE TABLE recommendation_run_items (
    run_id TEXT NOT NULL REFERENCES recommendation_runs (id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    recording_id TEXT NOT NULL,
    PRIMARY KEY (run_id, position)
) STRICT;
CREATE INDEX recommendation_run_items_recording_idx ON recommendation_run_items (recording_id);

-- Персональные радиостанции и их карусели семени, обновляемые при запуске потока.
CREATE TABLE radio_stations (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    seed_kind TEXT NOT NULL CHECK (seed_kind IN ('recording', 'artist')),
    seed_id TEXT NOT NULL,
    config_version TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (user_id, seed_kind, seed_id)
) STRICT;

CREATE TABLE radio_station_items (
    station_id TEXT NOT NULL REFERENCES radio_stations (id) ON DELETE CASCADE,
    position INTEGER NOT NULL CHECK (position >= 0),
    recording_id TEXT NOT NULL,
    PRIMARY KEY (station_id, position)
) STRICT;

-- Сессии волны и радио: issued исключает повторы внутри сессии, батчи хранят
-- ответы для точного повтора по ключу идемпотентности.
CREATE TABLE recommendation_streams (
    id TEXT PRIMARY KEY NOT NULL,
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    device_id TEXT NOT NULL,
    station_id TEXT REFERENCES radio_stations (id) ON DELETE CASCADE,
    kind TEXT NOT NULL CHECK (kind IN ('wave', 'radio')),
    config_version TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK (revision >= 1),
    issued TEXT NOT NULL CHECK (json_valid(issued) AND json_type(issued) = 'array'),
    last_activity_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id) ON DELETE CASCADE
) STRICT;

CREATE INDEX recommendation_streams_owner_idx ON recommendation_streams (user_id, last_activity_at DESC);

CREATE TABLE recommendation_stream_batches (
    stream_id TEXT NOT NULL REFERENCES recommendation_streams (id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK (revision >= 1),
    response TEXT NOT NULL CHECK (json_valid(response) AND json_type(response) = 'object'),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (stream_id, revision)
) STRICT;

CREATE TABLE recommendation_stream_receipts (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    digest BLOB NOT NULL CHECK (length(digest) = 32),
    stream_id TEXT NOT NULL,
    revision INTEGER NOT NULL,
    PRIMARY KEY (user_id, device_id, request_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id) ON DELETE CASCADE,
    FOREIGN KEY (stream_id, revision) REFERENCES recommendation_stream_batches (stream_id, revision) ON DELETE CASCADE
) STRICT;
