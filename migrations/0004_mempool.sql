CREATE TABLE IF NOT EXISTS mempool (
    tx_id  TEXT PRIMARY KEY,
    sender TEXT NOT NULL,
    nonce  BIGINT NOT NULL,
    data   TEXT NOT NULL
);
