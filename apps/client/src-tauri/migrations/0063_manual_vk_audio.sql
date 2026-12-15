-- VK is a local explicit source, not a catalog provider or source hint.
ALTER TABLE local_file_queue ADD COLUMN source_kind TEXT NOT NULL DEFAULT 'file'
    CHECK(source_kind IN ('file','vk'));
