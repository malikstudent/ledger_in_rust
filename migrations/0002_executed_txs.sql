CREATE TABLE IF NOT EXISTS executed_txs (
    sender TEXT   NOT NULL,
    nonce  BIGINT NOT NULL,
    tx_id  TEXT   NOT NULL,
    PRIMARY KEY (sender, nonce)
);
