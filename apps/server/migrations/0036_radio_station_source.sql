-- Источник станции (RADIO.md): 'user' — запущенная пользователем, 'daily' — семя,
-- материализованное ежедневной задачей radio_seeds. Явный запуск семени из домашней
-- карусели повышает станцию до пользовательской, задача больше её не удаляет.
-- carousel_updated_at — момент последней постройки карусели станционного lookahead;
-- карусель не перестраивается раньше, чем через 72 часа после предыдущей постройки.
ALTER TABLE radio_stations ADD COLUMN source TEXT NOT NULL DEFAULT 'user'
    CHECK (source IN ('user', 'daily'));
ALTER TABLE radio_stations ADD COLUMN carousel_updated_at INTEGER;
