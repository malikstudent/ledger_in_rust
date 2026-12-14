#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BACKUP_ROOT="${1:-$ROOT/backups}"
STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
DEST="$BACKUP_ROOT/$STAMP"
DC=(docker compose -f "$ROOT/docker-compose.p8.yml")

# Quiesce writers so the three per-node dumps are captured after clean shutdown.
"${DC[@]}" stop rs1 rs2 rs3
trap '"${DC[@]}" start rs1 rs2 rs3 >/dev/null' EXIT
mkdir -p "$DEST"
for service in pg1 pg2 pg3; do
    "${DC[@]}" exec -T "$service" sh -c 'pg_dump -U "$POSTGRES_USER" -d "$POSTGRES_DB" --format=custom' >"$DEST/$service.dump"
    test -s "$DEST/$service.dump"
    echo "backup created: $DEST/$service.dump"
done

echo "All node databases backed up to $DEST"
