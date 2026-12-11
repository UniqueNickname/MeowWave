-- Storage fills the known library automatically unless the owner pauses it.
UPDATE storage_policy SET auto_fill_enabled = 1, revision = revision + 1
WHERE auto_fill_enabled = 0;
