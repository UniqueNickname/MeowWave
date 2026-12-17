use super::{valid_external_id, valid_label};
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use std::collections::HashSet;

const SEED_CAP: i64 = 64;

#[derive(Debug)]
pub enum BrowseError {
    Missing,
    Invalid,
    Database(sqlx::Error),
}

impl From<sqlx::Error> for BrowseError {
    fn from(error: sqlx::Error) -> Self {
        Self::Database(error)
    }
}

#[derive(Clone, Copy)]
pub enum ExactSeed<'a> {
    External(&'a str),
    Isrc(&'a str),
}

#[derive(Clone, Deserialize, Serialize, sqlx::FromRow)]
pub struct SeedHit {
    pub entity: String,
    pub external_id: String,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub duration_ms: Option<i64>,
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist_ref: Option<String>,
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_ref: Option<String>,
    #[sqlx(default)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i32>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Artist,
    Release,
    Recording,
}

#[derive(sqlx::FromRow)]
pub struct Member {
    pub id: i64,
    pub external_id: String,
    pub title: String,
    artist: Option<String>,
    artist_ref: Option<String>,
    album: Option<String>,
    album_ref: Option<String>,
    duration_ms: Option<i64>,
    year: Option<i32>,
    album_year: Option<i32>,
}

impl Member {
    pub fn album_card(&self) -> Option<SeedHit> {
        valid_hit(SeedHit {
            entity: "release".into(),
            external_id: self.album_ref.clone()?,
            title: self.album.clone()?,
            artist: None,
            album: None,
            duration_ms: None,
            artist_ref: None,
            album_ref: None,
            year: self.album_year,
        })
    }

    pub fn hit(self) -> Option<SeedHit> {
        valid_hit(SeedHit {
            entity: "recording".into(),
            external_id: self.external_id,
            title: self.title,
            artist: self.artist,
            album: self.album,
            duration_ms: self.duration_ms,
            artist_ref: self.artist_ref,
            album_ref: self.album_ref,
            year: self.year,
        })
    }
}

fn valid_hit(mut hit: SeedHit) -> Option<SeedHit> {
    if !valid_external_id(&hit.external_id) || !valid_label(&hit.title, 300) {
        return None;
    }
    hit.artist = hit.artist.filter(|value| valid_label(value, 300));
    hit.album = hit.album.filter(|value| valid_label(value, 300));
    hit.artist_ref = hit.artist_ref.filter(|value| valid_external_id(value));
    hit.album_ref = hit.album_ref.filter(|value| valid_external_id(value));
    hit.duration_ms = hit.duration_ms.filter(|value| *value > 0);
    hit.year = hit.year.filter(|value| (1..=9999).contains(value));
    Some(hit)
}

impl EntityKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Release => "release",
            Self::Recording => "recording",
        }
    }
}

macro_rules! members {
    ($condition:literal) => {
        concat!(
            "SELECT t.id,t.external_id,t.title,t.artist_display AS artist,a.external_id AS artist_ref,
                    t.album_display AS album,l.external_id AS album_ref,t.duration_ms,t.release_year AS year,l.release_year AS album_year
             FROM track t LEFT JOIN artist a ON a.id=t.artist_id
             LEFT JOIN album l ON l.id=t.album_id WHERE ",
            $condition
        )
    };
}

pub async fn read_page(
    db: &mut SqliteConnection,
    kind: EntityKind,
    id: &str,
    after: Option<i64>,
    limit: u16,
) -> Result<(SeedHit, Vec<Member>), BrowseError> {
    if matches!(kind, EntityKind::Recording) {
        let sql = members!("t.external_id=?");
        let row = sqlx::query_as::<_, Member>(sql)
            .bind(id)
            .fetch_optional(db)
            .await?
            .ok_or(BrowseError::Missing)?;
        // The recording header and playback row use the same typed ref and unknown values.
        let entity = SeedHit {
            entity: "recording".into(),
            external_id: row.external_id.clone(),
            title: row.title.clone(),
            artist: row.artist.clone(),
            album: row.album.clone(),
            duration_ms: row.duration_ms,
            artist_ref: row.artist_ref.clone(),
            album_ref: row.album_ref.clone(),
            year: row.year,
        };
        return Ok((valid_hit(entity).ok_or(BrowseError::Missing)?, vec![row]));
    }
    let (header_sql, member_sql, missing) = match kind {
        EntityKind::Artist => (
            "SELECT id,title,NULL FROM artist WHERE external_id=?",
            members!("t.artist_id=? AND t.id>? ORDER BY t.id LIMIT ?"),
            BrowseError::Missing,
        ),
        EntityKind::Release => (
            "SELECT id,title,release_year FROM album WHERE external_id=?",
            members!("t.album_id=? AND t.id>? ORDER BY t.id LIMIT ?"),
            BrowseError::Missing,
        ),
        EntityKind::Recording => unreachable!(),
    };
    let (key, title, year): (i64, Option<String>, Option<i32>) = sqlx::query_as(header_sql)
        .bind(id)
        .fetch_optional(&mut *db)
        .await?
        .ok_or(missing)?;
    let entity = valid_hit(SeedHit {
        entity: kind.name().into(),
        external_id: id.into(),
        title: title.unwrap_or_default(),
        artist: None,
        album: None,
        duration_ms: None,
        artist_ref: None,
        album_ref: None,
        year,
    })
    .ok_or(BrowseError::Invalid)?;
    let rows = sqlx::query_as::<_, Member>(member_sql)
        .bind(key)
        .bind(after.unwrap_or(0))
        .bind(i64::from(limit) + 1)
        .fetch_all(db)
        .await?;
    Ok((entity, rows))
}

pub async fn search(
    db: &mut SqliteConnection,
    kind: Option<EntityKind>,
    search: &str,
    exact: Option<ExactSeed<'_>>,
) -> Result<Vec<SeedHit>, sqlx::Error> {
    let mut hits = Vec::new();
    for current in [
        EntityKind::Recording,
        EntityKind::Artist,
        EntityKind::Release,
    ] {
        if kind.is_some_and(|kind| kind.name() != current.name()) {
            continue;
        }
        let (table, columns) = match current {
            EntityKind::Recording => (
                "track",
                "t.title, t.artist_display AS artist, t.album_display AS album, t.duration_ms, t.release_year AS year",
            ),
            EntityKind::Artist => (
                "artist",
                "t.title, NULL AS artist, NULL AS album, NULL AS duration_ms",
            ),
            EntityKind::Release => (
                "album",
                "t.title, NULL AS artist, NULL AS album, NULL AS duration_ms, t.release_year AS year",
            ),
        };
        // All interpolated identifiers and clauses below are enum-selected constants.
        // MATCH, identifier values and bounds are always parameters.
        let header = format!(
            "SELECT '{}' AS entity, t.external_id, {columns} FROM {table} t",
            current.name()
        );
        let mut seen = HashSet::new();
        let exact_clause = match exact {
            Some(ExactSeed::External(id)) => Some(("t.external_id=?", id)),
            Some(ExactSeed::Isrc(isrc)) if table == "track" => Some(("t.isrc=?", isrc)),
            _ => None,
        };
        if let Some((condition, value)) = exact_clause {
            let rows = sqlx::query_as::<_, SeedHit>(sqlx::AssertSqlSafe(format!(
                "{header} WHERE {condition} AND t.title IS NOT NULL ORDER BY t.id LIMIT ?"
            )))
            .bind(value)
            .bind(SEED_CAP)
            .fetch_all(&mut *db)
            .await?;
            for row in rows {
                if seen.insert(row.external_id.clone()) {
                    hits.push(row)
                }
            }
        }
        let sql = format!(
            "WITH bounded AS MATERIALIZED (
               SELECT rowid FROM {table}_fts WHERE {table}_fts MATCH ?1 ORDER BY rowid LIMIT ?2
             )
             {header} JOIN bounded b ON t.id=b.rowid
             WHERE t.title IS NOT NULL ORDER BY (t.search_title<>?3),length(t.search_title),t.id",
        );
        let plain = search
            .replace("\"*", "")
            .replace('"', "")
            .replace(" AND ", " ");
        for row in sqlx::query_as::<_, SeedHit>(sqlx::AssertSqlSafe(sql))
            .bind(search)
            .bind(SEED_CAP)
            .bind(plain)
            .fetch_all(&mut *db)
            .await?
        {
            if seen.insert(row.external_id.clone()) {
                hits.push(row)
            }
        }
    }
    Ok(hits)
}
