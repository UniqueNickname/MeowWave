-- A database belongs to one logical server, regardless of network endpoint.
-- Identity is public (not an authentication secret) and is included in backups.
CREATE TABLE server_identity (
    singleton INTEGER PRIMARY KEY NOT NULL CHECK(singleton=1),
    server_id TEXT NOT NULL UNIQUE CHECK(length(server_id)=36)
) STRICT;
INSERT INTO server_identity(singleton,server_id) VALUES (1,
    lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' || substr(hex(randomblob(2)),2) || '-' ||
    substr('89ab',abs(random()%4)+1,1) || substr(hex(randomblob(2)),2) || '-' || hex(randomblob(6))));
