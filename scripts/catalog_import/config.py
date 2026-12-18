"""Catalog-only .env values; explicit process settings retain precedence."""

import os
import re

from inputs import CatalogError

KEYS = frozenset((
    "MEOWWAVE_EMBEAT_PATH",
    "MEOWWAVE_CATALOG_PATH",
    "MEOWWAVE_CATALOG_ALLOW_LOCAL_IMPORT",
))
VALUE = re.compile(r"""(?:"([^"]*)"|'([^']*)')(?:\s+#.*)?\Z""")


def read_catalog_config(path):
    """Read only importer keys without interpolating or logging file contents."""
    values = {}
    try:
        stream = path.open(encoding="utf-8-sig")
    except FileNotFoundError:
        stream = None
    try:
        if stream is not None:
            with stream:
                for line in stream:
                    key, separator, raw = line.partition("=")
                    key = key.strip().removeprefix("export ").strip()
                    if not separator or key not in KEYS or key in os.environ or key in values:
                        continue
                    raw = raw.strip()
                    if not raw or raw.startswith("#"):
                        continue
                    if raw.startswith(('"', "'")):
                        match = VALUE.fullmatch(raw)
                        if match is None:
                            raise CatalogError(f"CATALOG_CONFIG: invalid value for {key} in .env")
                        value = match[1] if match[1] is not None else match[2]
                    else:
                        value = re.split(r"\s+#", raw, maxsplit=1)[0].rstrip()
                    if value:
                        values[key] = value
    except UnicodeError:
        raise CatalogError("CATALOG_CONFIG: .env must be UTF-8") from None
    return {**values, **{key: os.environ[key] for key in KEYS if key in os.environ}}
