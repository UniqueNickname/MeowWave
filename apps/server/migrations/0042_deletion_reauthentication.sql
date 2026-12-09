-- Old plans did not prove password knowledge; discard them on upgrade.
DELETE FROM account_deletion_plans;
ALTER TABLE account_deletion_plans ADD COLUMN validated_actor_version INTEGER;
ALTER TABLE account_deletion_plans ADD COLUMN validated_session_id TEXT;
