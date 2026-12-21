use meowwave_native_music::discovery_id::Entity;
use sqlx::SqliteConnection;

pub(super) async fn remember(
    db: &mut SqliteConnection,
    result: &serde_json::Value,
) -> Result<(), sqlx::Error> {
    let Some(pairs) = result
        .get("verified_recording_aliases")
        .and_then(serde_json::Value::as_object)
    else {
        return Ok(());
    };
    for (mono, deezer) in pairs.iter().take(120) {
        let Some(deezer) = deezer
            .as_str()
            .filter(|id| Entity::Track.valid(id) && Entity::Track.scoped(id).is_none())
        else {
            continue;
        };
        if Entity::Track.monochrome_number(mono).is_none() {
            continue;
        }
        sqlx::query(
            "INSERT INTO verified_discovery_recording_pairs VALUES (?,?) ON CONFLICT DO NOTHING",
        )
        .bind(mono)
        .bind(deezer)
        .execute(&mut *db)
        .await?;
    }
    Ok(())
}
