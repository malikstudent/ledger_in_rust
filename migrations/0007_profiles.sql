CREATE TABLE IF NOT EXISTS profiles (
    address      TEXT PRIMARY KEY REFERENCES accounts(id),
    display_name TEXT NOT NULL CHECK (length(display_name) BETWEEN 1 AND 80),
    updated_at   TIMESTAMPTZ NOT NULL DEFAULT NOW()
);

UPDATE schema_info SET version = 7 WHERE id = 1;

-- Receiver-only demo account retained from the original walkthrough.
INSERT INTO accounts (id, balance, nonce)
VALUES ('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', 0, 0)
ON CONFLICT (id) DO NOTHING;
INSERT INTO profiles (address, display_name)
VALUES ('bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb', 'Template user')
ON CONFLICT (address) DO NOTHING;
