// Тесты планировщика разложены по зонам ответственности, как и модули очереди:
// механика очереди (queue), снимки рекомендаций и семян радио (recommendations),
// снимки БД (backup), агрегаты слушания (aggregate). Общие постановочные
// помощники — в fixtures.

mod fixtures;

mod aggregate;
mod backup;
mod queue;
mod recommendations;
