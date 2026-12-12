CREATE TABLE IF NOT EXISTS blocks (
    idx           BIGINT PRIMARY KEY,
    previous_hash TEXT NOT NULL,
    proposer      TEXT NOT NULL,
    hash          TEXT NOT NULL,
    txs           TEXT NOT NULL
);
