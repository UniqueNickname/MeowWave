-- Pairing secrets are never persisted in plaintext. Deleting the initiating
-- session/account also deletes its pending request and any encrypted receipt.
CREATE TABLE account_pairings (
    id TEXT PRIMARY KEY NOT NULL,
    challenge_hash BLOB NOT NULL UNIQUE CHECK(length(challenge_hash) = 32),
    issuer_session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
    user_version INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('pending', 'claimed', 'approved', 'cancelled', 'consumed')),
    claimant_installation TEXT,
    claimant_secret_hash BLOB CHECK(claimant_secret_hash IS NULL OR length(claimant_secret_hash) = 32),
    device_name TEXT,
    code TEXT CHECK(code IS NULL OR length(code) = 6),
    redeem_request_id TEXT,
    issued_session_id TEXT REFERENCES sessions(id) ON DELETE CASCADE,
    receipt BLOB,
    receipt_until INTEGER,
    CHECK ((claimant_installation IS NULL) = (claimant_secret_hash IS NULL)),
    CHECK ((claimant_installation IS NULL) = (device_name IS NULL)),
    CHECK ((claimant_installation IS NULL) = (code IS NULL)),
    CHECK (state NOT IN ('claimed', 'approved', 'consumed') OR claimant_installation IS NOT NULL),
    CHECK ((receipt IS NULL) = (receipt_until IS NULL)),
    CHECK (state != 'consumed' OR (redeem_request_id IS NOT NULL AND issued_session_id IS NOT NULL))
) STRICT;
CREATE INDEX account_pairings_issuer ON account_pairings(issuer_session_id, expires_at);
CREATE INDEX account_pairings_expiry ON account_pairings(expires_at);
