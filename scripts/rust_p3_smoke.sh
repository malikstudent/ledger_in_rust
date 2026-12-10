#!/usr/bin/env bash
# Uji P3 Rust saja: tiga node Rust, tanpa Python, tanpa database.
set -euo pipefail
cd "$(dirname "$0")/.."

PROJ=ledger-rust-p3
DC=(docker compose -f docker-compose.rust.yml -p "$PROJ")
A=$(printf 'a%.0s' $(seq 40))
B=$(printf 'b%.0s' $(seq 40))
PORTS=(8201 8202 8203)

cleanup() { "${DC[@]}" down -v --remove-orphans >/dev/null 2>&1 || true; }
trap cleanup EXIT

fail() { echo "FAIL: $*"; exit 1; }
pass() { echo "PASS: $*"; }

# Bentuk kanonik sama dengan canonical_body: kunci terurut, tanpa spasi.
canon() { printf '{"amount":%s,"nonce":%s,"receiver":"%s","sender":"%s"}' "$1" "$2" "$B" "$A"; }
txid()  { canon "$1" "$2" | sha256sum | cut -d' ' -f1; }
submit() { curl -s -o /tmp/resp.json -w '%{http_code}' -X POST "localhost:$1/tx/submit" \
             -H 'Content-Type: application/json' -d "$2"; }
mempool_count() { curl -s "localhost:$1/mempool" | sed -n 's/.*"count":\([0-9]*\).*/\1/p'; }

wait_count() { # port, jumlah yang diharapkan
  for _ in $(seq 10); do
    [ "$(mempool_count "$1")" = "$2" ] && return 0
    sleep 1
  done
  return 1
}

wait_peers() { # port, peer1, peer2
  local body
  for _ in $(seq 25); do
    body=$(curl -s "localhost:$1/peers" || true)
    case "$body" in *"\"$2\""*) ;; *) sleep 1; continue ;; esac
    case "$body" in *"\"$3\""*) return 0 ;; esac
    sleep 1
  done
  return 1
}

"${DC[@]}" up -d --build

for p in "${PORTS[@]}"; do
  for _ in $(seq 30); do
    curl -fsS "localhost:$p/health" >/dev/null 2>&1 && break
    sleep 1
  done
  curl -fsS "localhost:$p/health" >/dev/null 2>&1 || fail "port $p tidak merespons /health"
done
pass "ketiga node merespons /health"

wait_peers 8201 rs2 rs3 || fail "rs1 belum terhubung ke rs2 dan rs3"
wait_peers 8202 rs1 rs3 || fail "rs2 belum terhubung ke rs1 dan rs3"
wait_peers 8203 rs1 rs2 || fail "rs3 belum terhubung ke rs1 dan rs2"
pass "tiap node terhubung ke dua peer lainnya"

# 1. Transaksi valid masuk di rs1, harus menyebar ke rs2 dan rs3.
ID1=$(txid 5 1)
BODY1="{\"tx_id\":\"$ID1\",\"sender\":\"$A\",\"receiver\":\"$B\",\"amount\":5,\"nonce\":1}"
code=$(submit 8201 "$BODY1")
[ "$code" = "202" ] || fail "submit valid di rs1 ditolak ($code): $(cat /tmp/resp.json)"
pass "submit valid di rs1 diterima (202)"

wait_count 8202 1 || fail "rs2 tidak menerima transaksi lewat gossip"
wait_count 8203 1 || fail "rs3 tidak menerima transaksi lewat gossip"
pass "gossip: transaksi muncul di rs2 dan rs3"

# 2. Kirim ulang transaksi yang sama, harus already_known dan tidak menggandakan.
code=$(submit 8201 "$BODY1")
[ "$code" = "200" ] && grep -q already_known /tmp/resp.json || fail "duplikat tidak already_known ($code)"
pass "duplikat ditandai already_known"

# 3. tx_id palsu harus ditolak dengan 400 dan tidak menyebar.
BAD="{\"tx_id\":\"$(printf '0%.0s' $(seq 64))\",\"sender\":\"$A\",\"receiver\":\"$B\",\"amount\":5,\"nonce\":2}"
code=$(submit 8202 "$BAD")
[ "$code" = "400" ] || fail "tx_id palsu tidak ditolak ($code)"
[ "$(mempool_count 8203)" = "1" ] || fail "tx_id palsu ikut menyebar"
pass "tx_id palsu ditolak (400) dan tidak menyebar"

# 4. Transaksi kedua masuk dari node lain, harus sampai ke rs1.
ID2=$(txid 5 2)
BODY2="{\"tx_id\":\"$ID2\",\"sender\":\"$A\",\"receiver\":\"$B\",\"amount\":5,\"nonce\":2}"
code=$(submit 8203 "$BODY2")
[ "$code" = "202" ] || fail "submit kedua di rs3 ditolak ($code)"
wait_count 8201 2 || fail "rs1 tidak menerima transaksi kedua"
pass "transaksi dari rs3 menyebar ke rs1 (count 2)"

echo "SEMUA LULUS"
