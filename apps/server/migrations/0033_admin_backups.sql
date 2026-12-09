-- Админский контур бэкапов (ADMIN.md): очередь согласованных снимков БД и
-- планы восстановления. Файлы снимков лежат в серверном корне рядом с БД,
-- имя файла выводится из id и в API не публикуется.
-- Квитанции админских действий получают действия backup_create, restore_plan
-- и restore_commit: SQLite не изменяет CHECK на месте, поэтому таблица
-- пересобирается целиком с сохранением существующих квитанций (как в 0032).

CREATE TABLE backups (
    id TEXT PRIMARY KEY NOT NULL,
    created_at INTEGER NOT NULL,
    state TEXT NOT NULL CHECK (state IN ('queued', 'ready', 'failed')),
    size_bytes INTEGER,
    sha256 TEXT,
    schema_version INTEGER NOT NULL,
    filename TEXT NOT NULL,
    error_code TEXT,
    completed_at INTEGER
) STRICT;

CREATE INDEX backups_recent ON backups (created_at DESC, id DESC);

-- Preview-план восстановления с TTL: commit принимается только пока план
-- активен и не подтверждён (ADMIN.md: у каждого preview срок и TTL).
CREATE TABLE restore_plans (
    id TEXT PRIMARY KEY NOT NULL,
    backup_id TEXT NOT NULL REFERENCES backups (id) ON DELETE RESTRICT,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    schema_version INTEGER NOT NULL,
    summary TEXT NOT NULL CHECK (length(summary) <= 512),
    committed_at INTEGER,
    job_id TEXT
) STRICT;

CREATE INDEX restore_plans_backup ON restore_plans (backup_id, created_at DESC);

CREATE TABLE admin_action_receipts_new (
    actor_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN (
        'create', 'update', 'reset', 'revoke_device',
        'job_create', 'job_retry', 'schedule_update',
        'backup_create', 'restore_plan', 'restore_commit'
    )),
    target_id TEXT NOT NULL,
    digest BLOB NOT NULL,
    sealed_response BLOB,
    status_code INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (actor_id, device_id, request_id),
    FOREIGN KEY (actor_id, device_id) REFERENCES devices (user_id, id)
) STRICT;

INSERT INTO admin_action_receipts_new
    SELECT actor_id, device_id, request_id, action, target_id, digest,
           sealed_response, status_code, created_at
    FROM admin_action_receipts;

DROP TABLE admin_action_receipts;
ALTER TABLE admin_action_receipts_new RENAME TO admin_action_receipts;

CREATE INDEX admin_action_receipts_target ON admin_action_receipts(target_id);
