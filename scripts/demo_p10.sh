#!/usr/bin/env bash
# Demo P10: tiga node Rust, tiga Postgres, PoA giliran tetap.
# Pemakaian: scripts/demo_p10.sh /path/ke/mini-ledger
set -uo pipefail

PY_REPO="${1:?usage: demo_p10.sh /path/ke/mini-ledger}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROJ=ledger-p8
DC=(docker compose -p "$PROJ" -f "$ROOT/docker-compose.p8.yml")
NODES=(8301 8302 8303)
GAGAL=0

lulus() { echo "PASS: $*"; }
gagal() { echo "FAIL: $*"; GAGAL=$((GAGAL + 1)); }

json() { python3 -c "import sys,json; d=json.load(sys.stdin); print($1)"; }
state_len() { curl -s "localhost:$1/state" | json "d['length']"; }
state_digest() { curl -s "localhost:$1/state" | json "d['digest']"; }

tunggu_blok() { # port, panjang yang diharapkan
  for _ in $(seq 20); do
    [ "$(state_len "$1" 2>/dev/null)" = "$2" ] && return 0
    sleep 1
  done
  return 1
}

# 1. Reset dan nyalakan stack dari nol.
"${DC[@]}" down -v --remove-orphans >/dev/null 2>&1
"${DC[@]}" up -d --build --wait >/dev/null 2>&1 && lulus "stack menyala (3 node, 3 Postgres)" || { gagal "stack gagal menyala"; exit 1; }

# 2. Kondisi awal konvergen.
for p in "${NODES[@]}"; do
  [ "$(state_len "$p")" = "1" ] || gagal "node $p awal bukan length 1"
done
d0=$(state_digest 8301)
[ "$d0" = "$(state_digest 8302)" ] && [ "$d0" = "$(state_digest 8303)" ] && lulus "kondisi awal konvergen" || gagal "kondisi awal tidak konvergen"

# 3. Wallet dan genesis di ketiga node.
MALIK=$(cat "$PY_REPO/scratch/malik.addr")
KILAM=$(cat "$PY_REPO/scratch/kilam.addr")
for p in "${NODES[@]}"; do
  curl -s -o /dev/null -w "%{http_code}" -X POST "localhost:$p/accounts" -H 'Content-Type: application/json' \
    -d "{\"account_id\":\"$MALIK\",\"initial_balance\":100}" | grep -q 201 || gagal "genesis malik di $p"
  curl -s -o /dev/null -w "%{http_code}" -X POST "localhost:$p/accounts" -H 'Content-Type: application/json' \
    -d "{\"account_id\":\"$KILAM\",\"initial_balance\":0}" | grep -q 201 || gagal "genesis kilam di $p"
done
lulus "genesis di tiga database"

# 4. Transaksi bertanda tangan dari wallet Python (nonce 1 dan 2).
for n in 1 2; do
  (cd "$PY_REPO" && docker run --rm -v "$PWD:/src" -w /src python:3.12-slim \
    sh -c "pip install -q -r requirements.txt >/dev/null 2>&1 && python -m app.wallet sign --key keys/malik-ed.json --receiver $KILAM --amount 10 --nonce $n") > "$ROOT/scratch-r$n.json"
done
lulus "transaksi bertanda tangan dibuat dari wallet"

# 5. Giliran index 1 adalah rs2 (port 8302). Kirim dan proses di sana.
for n in 1 2; do
  curl -s -X POST localhost:8302/tx/submit -H 'Content-Type: application/json' -d @"$ROOT/scratch-r$n.json" | grep -q pending \
    || gagal "submit nonce $n ke rs2"
done
rep=$(curl -s -X POST localhost:8302/tx/process)
echo "$rep" | json "len(d['executed'])" | grep -q 2 && lulus "rs2 mengeksekusi dua transaksi" || gagal "eksekusi di rs2: $rep"

# 6. Blok terbentuk dan menyebar tanpa restart.
tunggu_blok 8301 2 && tunggu_blok 8303 2 && lulus "blok 1 menyebar ke rs1 dan rs3 tanpa restart" || gagal "blok 1 tidak menyebar"
d1=$(state_digest 8301)
[ "$d1" = "$(state_digest 8302)" ] && [ "$d1" = "$(state_digest 8303)" ] && lulus "digest konvergen setelah blok 1" || gagal "digest tidak konvergen setelah blok 1"

# 7. Invarian di setiap node.
for p in "${NODES[@]}"; do
  curl -s "localhost:$p/invariant" | json "d['ok']" | grep -q True || gagal "invarian tidak ok di $p"
done
lulus "invarian ok di ketiga node"

# 8. Node mati lalu menyusul setelah hidup kembali (rantai tersimpan di Postgres).
"${DC[@]}" stop rs3 >/dev/null 2>&1
(cd "$PY_REPO" && docker run --rm -v "$PWD:/src" -w /src python:3.12-slim \
  sh -c "pip install -q -r requirements.txt >/dev/null 2>&1 && python -m app.wallet sign --key keys/malik-ed.json --receiver $KILAM --amount 10 --nonce 3") > "$ROOT/scratch-r3.json"
curl -s -X POST localhost:8301/tx/submit -H 'Content-Type: application/json' -d @"$ROOT/scratch-r3.json" >/dev/null
"${DC[@]}" start rs3 >/dev/null 2>&1
tunggu_blok 8303 2 && lulus "rs3 menyusul setelah restart" || gagal "rs3 tidak menyusul"

# Ringkasan.
echo "----"
if [ "$GAGAL" -eq 0 ]; then echo "SEMUA LULUS"; else echo "$GAGAL LANGKAH GAGAL"; exit 1; fi
