-- Public page locators observed by the server. No audio URLs or client-supplied URLs.
CREATE TABLE bandcamp_metadata_pages (
    discovery_id TEXT PRIMARY KEY NOT NULL CHECK (
        discovery_id GLOB 'bc-[bat]-[1-9]*'
        AND length(discovery_id) BETWEEN 6 AND 25
        AND substr(discovery_id,6) NOT GLOB '*[^0-9]*'
    ),
    page TEXT NOT NULL CHECK (length(page) BETWEEN 1 AND 256 AND page LIKE 'https://%.bandcamp.com/%'
        AND instr(page,'?')=0 AND instr(page,'#')=0)
) STRICT;
