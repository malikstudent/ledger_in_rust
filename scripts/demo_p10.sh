#!/usr/bin/env bash
# Demo P10: tiga node Rust, tiga Postgres, PoA giliran tetap.
# Pemakaian: scripts/demo_p10.sh /path/ke/mini-ledger
set -uo pipefail

PY_REPO="${1:?usage: demo_p10.sh /path/ke/mini-ledger}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PROJ="${LEDGER_COMPOSE_PROJECT:-ledger-p10-demo}"
DC=(docker compose -p "$PROJ" -f "$ROOT/docker-compose.p8.yml")
NODES=("${RS1_HTTP_PORT:-8401}" "${RS2_HTTP_PORT:-8402}" "${RS3_HTTP_PORT:-8403}")
GAGAL=0
OPERATOR_TOKEN="${OPERATOR_TOKEN:-local-demo-token}"

lulus() { echo "PASS: $*"; }
gagal() {
    echo "FAIL: $*"
    GAGAL=$((GAGAL + 1))
}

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
"${DC[@]}" up -d --build --wait >/dev/null 2>&1 && lulus "stack menyala (3 node, 3 Postgres)" || {
    gagal "stack gagal menyala"
    exit 1
}

# 2. Kondisi awal konvergen.
for p in "${NODES[@]}"; do
    [ "$(state_len "$p")" = "1" ] || gagal "node $p awal bukan length 1"
done
d0=$(state_digest "${NODES[0]}")
[ "$d0" = "$(state_digest "${NODES[1]}")" ] && [ "$d0" = "$(state_digest "${NODES[2]}")" ] && lulus "kondisi awal konvergen" || gagal "kondisi awal tidak konvergen"

# 3. Wallet dan genesis di ketiga node.
MALIK=$(cat "$PY_REPO/scratch/malik.addr")
KILAM=$(cat "$PY_REPO/scratch/kilam.addr")
for p in "${NODES[@]}"; do
    curl -s -o /dev/null -w "%{http_code}" -X POST "localhost:$p/accounts" -H 'Content-Type: application/json' \
        -H "Authorization: Bearer $OPERATOR_TOKEN" \
        -d "{\"account_id\":\"$MALIK\",\"initial_balance\":100}" | grep -q 201 || gagal "genesis malik di $p"
    curl -s -o /dev/null -w "%{http_code}" -X POST "localhost:$p/accounts" -H 'Content-Type: application/json' \
        -H "Authorization: Bearer $OPERATOR_TOKEN" \
        -d "{\"account_id\":\"$KILAM\",\"initial_balance\":0}" | grep -q 201 || gagal "genesis kilam di $p"
done
lulus "genesis di tiga database"

# 4. Transaksi bertanda tangan dari wallet Python (nonce 1 dan 2).
for n in 1 2; do
    (cd "$PY_REPO" && docker run --rm -v "$PWD:/src" -w /src python:3.12-slim \
        sh -c "pip install -q -r requirements.txt >/dev/null 2>&1 && python -m app.wallet sign --key keys/malik-ed.json --receiver $KILAM --amount 10 --nonce $n") >"$ROOT/scratch-r$n.json"
done
lulus "transaksi bertanda tangan dibuat dari wallet"

# 4b. Pastikan transaksi dengan tanda tangan rusak ditolak API secara eksplisit.
(cd "$PY_REPO" && docker run --rm -v "$PWD:/src" -w /src python:3.12-slim \
    sh -c "pip install -q -r requirements.txt >/dev/null 2>&1 && python -m app.wallet sign --key keys/malik-ed.json --receiver $KILAM --amount 1 --nonce 99") >"$ROOT/scratch-r5.json"
python3 - "$ROOT/scratch-r5.json" <<'PY'
import json, sys
path = sys.argv[1]
with open(path) as f:
    tx = json.load(f)
tx["signature"] = "00"
with open(path, "w") as f:
    json.dump(tx, f)
PY
reject_code=$(curl -s -o /dev/null -w "%{http_code}" -X POST "localhost:${NODES[0]}/tx/submit" \
    -H 'Content-Type: application/json' -d @"$ROOT/scratch-r5.json")
[ "$reject_code" = "400" ] && lulus "transaksi dengan tanda tangan rusak ditolak" || gagal "transaksi rusak mendapat HTTP $reject_code, seharusnya 400"

# 5. Giliran index 1 adalah rs2 (port 8302). Kirim dan proses di sana.
for n in 1 2; do
    curl -s -X POST "localhost:${NODES[1]}/tx/submit" -H 'Content-Type: application/json' -d @"$ROOT/scratch-r$n.json" | grep -q pending ||
        gagal "submit nonce $n ke rs2"
done
rep=$(curl -s -X POST "localhost:${NODES[1]}/tx/process" -H "Authorization: Bearer $OPERATOR_TOKEN")
echo "$rep" | json "len(d['executed'])" | grep -q 2 && lulus "rs2 mengeksekusi dua transaksi" || gagal "eksekusi di rs2: $rep"

# 6. Blok terbentuk dan menyebar tanpa restart.
tunggu_blok "${NODES[0]}" 2 && tunggu_blok "${NODES[2]}" 2 && lulus "blok 1 menyebar ke rs1 dan rs3 tanpa restart" || gagal "blok 1 tidak menyebar"
d1=$(state_digest "${NODES[0]}")
[ "$d1" = "$(state_digest "${NODES[1]}")" ] && [ "$d1" = "$(state_digest "${NODES[2]}")" ] && lulus "digest konvergen setelah blok 1" || gagal "digest tidak konvergen setelah blok 1"

# 7. Invarian di setiap node.
for p in "${NODES[@]}"; do
    curl -s "localhost:$p/invariant" | json "d['ok']" | grep -q True || gagal "invarian tidak ok di $p"
done
lulus "invarian ok di ketiga node"

# 8. Validator mati saat gilirannya. rs3 bergiliran index 2, jadi transaksi
#    dikirim ke rs1 dan rs3 dimatikan sebelum sempat membentuk blok 2.
"${DC[@]}" stop rs3 >/dev/null 2>&1
for n in 3 4; do
    (cd "$PY_REPO" && docker run --rm -v "$PWD:/src" -w /src python:3.12-slim \
        sh -c "pip install -q -r requirements.txt >/dev/null 2>&1 && python -m app.wallet sign --key keys/malik-ed.json --receiver $KILAM --amount 10 --nonce $n") >"$ROOT/scratch-r$n.json"
    curl -s -X POST "localhost:${NODES[0]}/tx/submit" -H 'Content-Type: application/json' -d @"$ROOT/scratch-r$n.json" | grep -q pending ||
        gagal "submit nonce $n ke rs1 saat rs3 mati"
done
rep=$(curl -s -X POST "localhost:${NODES[0]}/tx/process" -H "Authorization: Bearer $OPERATOR_TOKEN")
echo "$rep" | json "len(d['executed'])" | grep -q 2 && lulus "rs1 mengeksekusi nonce 3 dan 4 saat rs3 mati" || gagal "eksekusi di rs1: $rep"

# Blok 2 belum boleh terbentuk saat rs3 mati.
[ "$(state_len "${NODES[0]}")" = "2" ] && lulus "blok 2 belum terbentuk saat validator mati" || gagal "blok 2 terbentuk tanpa validator"

# rs3 hidup kembali: harus menyusul ke blok 1, lalu menerima dua transaksi tertunda.
"${DC[@]}" start rs3 >/dev/null 2>&1
tunggu_blok "${NODES[2]}" 2 && lulus "rs3 menyusul ke blok 1 setelah hidup kembali" || gagal "rs3 tidak menyusul"

# Saat koneksi kembali, pending dari rs1/rs2 dikirim dalam pesan SYNC.
# rs3 sebagai proposer memproses transaksi tersebut dan membentuk blok 2.
curl -s -X POST "localhost:${NODES[2]}/tx/process" -H "Authorization: Bearer $OPERATOR_TOKEN" >/dev/null
tunggu_blok "${NODES[0]}" 3 && tunggu_blok "${NODES[1]}" 3 && tunggu_blok "${NODES[2]}" 3 &&
    lulus "blok 2 terbentuk dan menyebar ke tiga node" || gagal "blok 2 tidak terbentuk"
# Ringkasan.
echo "----"
if [ "$GAGAL" -eq 0 ]; then echo "SEMUA LULUS"; else
    echo "$GAGAL LANGKAH GAGAL"
    exit 1
fi
