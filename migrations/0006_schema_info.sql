CREATE TABLE IF NOT EXISTS schema_info (
    id      INT PRIMARY KEY CHECK (id = 1),
    version BIGINT NOT NULL
);
INSERT INTO schema_info (id, version) VALUES (1, 6) ON CONFLICT DO NOTHING;
