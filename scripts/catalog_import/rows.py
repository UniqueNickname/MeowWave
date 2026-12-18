"""Versioned Embeat-compatible input and conservative normalization."""
import hashlib
import json
import math
import re
import unicodedata

FIELDS = {
    "track_id": "string", "track_name": "string", "isrc": "string",
    "popularity": "float", "explicit": "int8", "artist_idx": "int32",
    "artist_id": "string", "artist_name": "string", "artist_popularity": "float",
    "artist_genres": "string", "artist_genre_idx": "int16", "album_id": "string",
    "album_name": "string", "release_year": "int16", "duration": "int32",
    "time_signature": "int8", "tempo": "int16", "key": "int8", "mode": "int8",
    "danceability": "float", "energy": "float", "loudness": "float",
    "speechiness": "float", "acousticness": "float",
    "instrumentalness": "float", "liveness": "float", "valence": "float",
}
FEATURES = tuple(list(FIELDS)[15:])
NORMALIZATION_VERSION = f"1-ucd-{unicodedata.unidata_version}"
INTEGRAL_FEATURES = {
    "time_signature": (1, 127), "tempo": (1, 32767),
    "key": (0, 11), "mode": (0, 1),
}
BASE62 = re.compile(r"[0-9A-Za-z]{22}")
ISRC = re.compile(r"[A-Z]{2}[A-Z0-9]{3}[0-9]{7}")


def canonical_json(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"), allow_nan=False)


def display(value, limit=512):
    if not isinstance(value, str) or len(value) > limit:
        return None
    value = value.strip()
    if not value or value.casefold() == "<unk>" or any(
        unicodedata.category(character) in ("Cc", "Cs") for character in value
    ):
        return None
    return value


def search_key(value):
    return unicodedata.normalize("NFKC", " ".join(value.casefold().split())) if value else None


def external_id(value):
    return value if isinstance(value, str) and BASE62.fullmatch(value) else None


def integer(value, lower, upper):
    return value if isinstance(value, int) and lower <= value <= upper else None


def finite(value, lower=-math.inf, upper=math.inf):
    if isinstance(value, (float, int)) and math.isfinite(value) and lower <= value <= upper:
        return 0.0 if value == 0 else value
    return None


def normalize(row, genre_map):
    track_id, title = external_id(row["track_id"]), display(row["track_name"])
    if not track_id or not title:
        return None
    isrc = row["isrc"]
    isrc = isrc.strip().upper() if isinstance(isrc, str) and len(isrc) <= 32 else ""
    artist_rank = integer(row["artist_idx"], 1, 2**31 - 1)
    genre_index = integer(row["artist_genre_idx"], 1, 32767)
    tags = display(row["artist_genres"], 4096)
    mapped = genre_map.get(str(genre_index))
    year = integer(row["release_year"], 1, 9999)
    seconds = integer(row["duration"], 1, (2**31 - 1) // 1000)
    data = (
        title, search_key(title), isrc if ISRC.fullmatch(isrc) else None,
        finite(row["popularity"], 0, 1), integer(row["explicit"], 0, 1),
        seconds * 1000 if seconds else None,
        external_id(row["artist_id"]), display(row["artist_name"]),
        finite(row["artist_popularity"], 0, 1), artist_rank,
        tags, genre_index, mapped, "inferred" if mapped and not tags else None,
        external_id(row["album_id"]), display(row["album_name"]), year,
    )
    features = tuple(
        integer(row[name], *INTEGRAL_FEATURES[name]) if name in INTEGRAL_FEATURES
        else finite(row[name]) if name == "loudness"
        else finite(row[name], 0, 1)
        for name in FEATURES
    )
    digest = hashlib.sha256(canonical_json((data, features)).encode()).digest()
    artist_search = search_key(data[7])
    album_search = search_key(data[15])
    unknown = data[2] is None or data[5] is None or data[6] is None or data[14] is None
    return (track_id, digest, *data, artist_search, album_search, *features, int(unknown))
