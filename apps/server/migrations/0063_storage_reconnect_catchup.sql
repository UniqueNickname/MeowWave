-- Remember which enabled policy revision has been reconciled on this node.
ALTER TABLE storage_nodes ADD COLUMN catchup_revision INTEGER
    CHECK (catchup_revision IS NULL OR catchup_revision > 0);
