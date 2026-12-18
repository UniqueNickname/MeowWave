// Тесты планировщика разложены по зонам ответственности, как и модули очереди:
// механика очереди (queue), снимки рекомендаций и семян радио (recommendations),
// снимки БД (backup), агрегаты слушания (aggregate), воркер анализа
// эмбеддингов (embedding). Общие постановочные помощники — в fixtures.

pub(super) mod fixtures;

mod aggregate;
mod backup;
mod calendars;
mod embedding;
mod queue;
mod radio;
mod recommendations;
mod runtime;

mod generations;

mod performance;
