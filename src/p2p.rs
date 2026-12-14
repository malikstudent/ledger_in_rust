use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex, Notify};

use crate::auth::verify_tx;
use crate::chain::{genesis_block, Block, Chain};
use crate::consensus::Authority;
use crate::ledger::Ledger;
use crate::mempool::{AdmissionError, Mempool};
use crate::replication::{digest_keadaan, sinkronkan, SyncError};
use crate::signatures::SignedTx;

pub const DEFAULT_BLOCK_SIZE: usize = 5;
pub const PROTOCOL_VERSION: u32 = 1;
pub const SCHEMA_VERSION: u32 = 7;
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);
const RECONNECT_DELAY: Duration = Duration::from_secs(2);
const DUPLICATE_RECONNECT_DELAY: Duration = Duration::from_secs(10);

/// Sidik jari konfigurasi. Node dengan sidik jari berbeda tidak bertukar data.
pub fn config_fingerprint(block_size: usize, authority: &Authority) -> String {
    let input = format!(
        "v{}|bs{}|val{}|gen{}",
        PROTOCOL_VERSION,
        block_size,
        authority.validators().join(","),
        genesis_block().hash
    );
    hex::encode(Sha256::digest(input.as_bytes()))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "UPPERCASE")]
pub enum Message {
    Hello {
        node_id: String,
        version: u32,
        fingerprint: String,
    },
    Sync {
        txs: Vec<SignedTx>,
    },
    Tx {
        tx: SignedTx,
    },
    Block {
        block: Block,
    },
    ChainReq,
    Chain {
        blocks: Vec<Block>,
    },
    Ping,
    Pong,
}

#[derive(Debug, PartialEq)]
enum Outcome {
    Closed,
    Duplicate,
    Rejected,
}

struct Conn {
    id: u64,
    tx: mpsc::UnboundedSender<Message>,
    kill: oneshot::Sender<()>,
}

#[derive(Debug, Serialize)]
pub struct Rejected {
    pub tx_id: String,
    pub reason: String,
}

#[derive(Debug, Default, Serialize)]
pub struct ProcessReport {
    pub executed: Vec<String>,
    pub dibuang: Vec<String>,
    pub ditolak: Vec<Rejected>,
    pub menunggu: Vec<String>,
}

pub struct Node {
    node_id: String,
    ledger: Ledger,
    block_size: usize,
    authority: Authority,
    chain: Mutex<Chain>,
    pending: Mutex<Vec<SignedTx>>,
    mempool: Mutex<Mempool>,
    conns: Mutex<HashMap<String, Conn>>,
    next_id: AtomicU64,
    /// Menjaga agar proses dan sinkronisasi tidak menulis ke database bersamaan.
    write_lock: AsyncMutex<()>,
    auto_process: Notify,
}

fn parse_tx(s: &str) -> Result<SignedTx, sqlx::Error> {
    serde_json::from_str(s).map_err(|e| sqlx::Error::Decode(Box::new(e)))
}

fn to_json<T: Serialize>(v: &T) -> Result<String, String> {
    serde_json::to_string(v).map_err(|e| e.to_string())
}

impl Node {
    pub fn new(node_id: &str, ledger: Ledger) -> Self {
        Self::with_config(
            node_id,
            ledger,
            DEFAULT_BLOCK_SIZE,
            Authority::new(vec![node_id.to_string()]),
        )
    }

    pub fn with_block_size(node_id: &str, ledger: Ledger, block_size: usize) -> Self {
        Self::with_config(
            node_id,
            ledger,
            block_size,
            Authority::new(vec![node_id.to_string()]),
        )
    }

    /// Node baru dengan rantai dari genesis, tanpa membaca database.
    pub fn with_config(
        node_id: &str,
        ledger: Ledger,
        block_size: usize,
        authority: Authority,
    ) -> Self {
        Node {
            node_id: node_id.to_string(),
            ledger,
            block_size,
            authority,
            chain: Mutex::new(Chain::new()),
            pending: Mutex::new(Vec::new()),
            mempool: Mutex::new(Mempool::default()),
            conns: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            write_lock: AsyncMutex::new(()),
            auto_process: Notify::new(),
        }
    }

    /// Memuat rantai, pending, dan mempool dari database. Menolak start jika
    /// skema database lebih baru dari binary, atau rantai tersimpan tidak valid.
    pub async fn load(
        node_id: &str,
        ledger: Ledger,
        block_size: usize,
        authority: Authority,
    ) -> Result<Node, sqlx::Error> {
        let pool = ledger.pool().clone();

        let (versi,): (i64,) = sqlx::query_as("SELECT version FROM schema_info WHERE id = 1")
            .fetch_one(&pool)
            .await?;
        if versi > SCHEMA_VERSION as i64 {
            return Err(sqlx::Error::Protocol(format!(
                "skema database {versi} lebih baru dari binary ({SCHEMA_VERSION})"
            )));
        }

        let rows: Vec<(i64, String, String, String, String)> = sqlx::query_as(
            "SELECT idx, previous_hash, proposer, hash, txs FROM blocks ORDER BY idx",
        )
        .fetch_all(&pool)
        .await?;

        let mut blocks = vec![genesis_block()];
        for (idx, previous_hash, proposer, hash, txs) in rows {
            let txs: Vec<SignedTx> =
                serde_json::from_str(&txs).map_err(|e| sqlx::Error::Decode(Box::new(e)))?;
            blocks.push(Block {
                index: idx as u64,
                previous_hash,
                proposer,
                txs,
                hash,
            });
        }
        let chain = Chain::from_blocks(blocks);
        chain
            .validate_with(&authority)
            .map_err(|e| sqlx::Error::Protocol(format!("rantai di database tidak valid: {e}")))?;

        let pend_rows: Vec<(String,)> = sqlx::query_as("SELECT data FROM pending ORDER BY seq")
            .fetch_all(&pool)
            .await?;
        let pending = pend_rows
            .iter()
            .map(|(s,)| parse_tx(s))
            .collect::<Result<Vec<_>, _>>()?;

        let mp_rows: Vec<(String,)> =
            sqlx::query_as("SELECT data FROM mempool ORDER BY nonce, tx_id")
                .fetch_all(&pool)
                .await?;
        let mut mempool = Mempool::default();
        for (s,) in &mp_rows {
            mempool.restore(parse_tx(s)?);
        }

        Ok(Node {
            node_id: node_id.to_string(),
            ledger,
            block_size,
            authority,
            chain: Mutex::new(chain),
            pending: Mutex::new(pending),
            mempool: Mutex::new(mempool),
            conns: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
            write_lock: AsyncMutex::new(()),
            auto_process: Notify::new(),
        })
    }

    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    pub fn authority(&self) -> &Authority {
        &self.authority
    }

    pub fn chain(&self) -> Chain {
        self.chain.lock().unwrap().clone()
    }

    pub fn pending_block_len(&self) -> usize {
        self.pending.lock().unwrap().len()
    }

    pub fn mempool_len(&self) -> usize {
        self.mempool.lock().unwrap().len()
    }

    pub fn mempool_ids(&self) -> Vec<String> {
        self.mempool.lock().unwrap().ids()
    }

    /// Transactions already executed locally but not yet committed to a block.
    /// They are replayed to peers on reconnect so an offline scheduled proposer
    /// can execute them and produce the missing block.
    pub fn pending_transactions(&self) -> Vec<SignedTx> {
        self.pending.lock().unwrap().clone()
    }

    pub fn mempool_transactions(&self) -> Vec<SignedTx> {
        self.mempool.lock().unwrap().all()
    }

    fn transactions_to_share(&self) -> Vec<SignedTx> {
        let mut by_id: std::collections::BTreeMap<String, SignedTx> = self
            .mempool_all()
            .into_iter()
            .chain(self.pending_transactions())
            .map(|tx| (tx.tx_id.clone(), tx))
            .collect();
        std::mem::take(&mut by_id).into_values().collect()
    }

    pub fn peer_ids(&self) -> Vec<String> {
        self.conns.lock().unwrap().keys().cloned().collect()
    }

    fn mempool_all(&self) -> Vec<SignedTx> {
        self.mempool.lock().unwrap().all()
    }

    fn fingerprint(&self) -> String {
        config_fingerprint(self.block_size, &self.authority)
    }

    pub async fn state_digest(&self) -> Result<String, sqlx::Error> {
        let tip = self
            .chain()
            .blocks()
            .last()
            .map(|b| b.hash.clone())
            .unwrap_or_default();
        digest_keadaan(&self.ledger, &tip).await
    }

    pub async fn submit(&self, tx: SignedTx) -> Result<bool, AdmissionError> {
        let added = self.admit_tx(tx.clone()).await?;
        if added {
            self.broadcast(Message::Tx { tx }, None);
            self.auto_process.notify_one();
        }
        Ok(added)
    }

    async fn persist_mempool(&self, tx: &SignedTx) -> Result<(), sqlx::Error> {
        let data = to_json(tx).map_err(sqlx::Error::Protocol)?;
        sqlx::query(
            "INSERT INTO mempool (tx_id, sender, nonce, data) VALUES ($1, $2, $3, $4)
             ON CONFLICT (tx_id) DO NOTHING",
        )
        .bind(&tx.tx_id)
        .bind(&tx.sender)
        .bind(i64::try_from(tx.nonce).unwrap_or(i64::MAX))
        .bind(data)
        .execute(self.ledger.pool())
        .await
        .map(|_| ())
    }

    /// Menghapus transaksi dari mempool memori dan database.
    async fn drop_mempool(&self, tx_id: &str) {
        self.mempool.lock().unwrap().remove(tx_id);
        let _ = sqlx::query("DELETE FROM mempool WHERE tx_id = $1")
            .bind(tx_id)
            .execute(self.ledger.pool())
            .await;
    }

    async fn admit_tx(&self, tx: SignedTx) -> Result<bool, AdmissionError> {
        verify_tx(&tx)?;

        let pengirim = self
            .ledger
            .get_account(&tx.sender)
            .await
            .map_err(|e| AdmissionError::Db(e.to_string()))?
            .ok_or_else(|| AdmissionError::AkunTidakAda(tx.sender.clone()))?;

        let penerima = self
            .ledger
            .get_account(&tx.receiver)
            .await
            .map_err(|e| AdmissionError::Db(e.to_string()))?;
        if penerima.is_none() {
            return Err(AdmissionError::AkunTidakAda(tx.receiver.clone()));
        }

        let added = self.mempool.lock().unwrap().admit(tx.clone(), pengirim)?;
        if added {
            if let Err(e) = self.persist_mempool(&tx).await {
                self.mempool.lock().unwrap().remove(&tx.tx_id);
                return Err(AdmissionError::Db(e.to_string()));
            }
        }
        Ok(added)
    }

    /// Mengeksekusi satu transaksi dan menulis perubahannya dalam satu transaksi database.
    async fn execute_and_commit(&self, tx: &SignedTx) -> Result<Option<Block>, String> {
        let mut db = self
            .ledger
            .pool()
            .begin()
            .await
            .map_err(|e| e.to_string())?;

        self.ledger
            .execute_tx_in(&mut db, tx)
            .await
            .map_err(|e| e.to_string())?;

        sqlx::query("DELETE FROM mempool WHERE tx_id = $1")
            .bind(&tx.tx_id)
            .execute(&mut *db)
            .await
            .map_err(|e| e.to_string())?;

        let mut pending_now: Vec<SignedTx> = self.pending.lock().unwrap().clone();
        pending_now.push(tx.clone());

        sqlx::query("INSERT INTO pending (tx_id, data) VALUES ($1, $2)")
            .bind(&tx.tx_id)
            .bind(to_json(tx)?)
            .execute(&mut *db)
            .await
            .map_err(|e| e.to_string())?;

        let index_berikut = self.chain.lock().unwrap().len() as u64;
        let block = if pending_now.len() >= self.block_size
            && self.authority.proposer_for(index_berikut) == self.node_id
        {
            let b = self
                .chain
                .lock()
                .unwrap()
                .next_block(&self.node_id, pending_now.clone());
            sqlx::query(
                "INSERT INTO blocks (idx, previous_hash, proposer, hash, txs) VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(b.index as i64)
            .bind(&b.previous_hash)
            .bind(&b.proposer)
            .bind(&b.hash)
            .bind(to_json(&b.txs)?)
            .execute(&mut *db)
            .await
            .map_err(|e| e.to_string())?;
            sqlx::query("DELETE FROM pending")
                .execute(&mut *db)
                .await
                .map_err(|e| e.to_string())?;
            Some(b)
        } else {
            None
        };

        db.commit().await.map_err(|e| e.to_string())?;

        // Memori diperbarui hanya setelah commit berhasil.
        self.mempool.lock().unwrap().remove(&tx.tx_id);
        match &block {
            Some(b) => {
                self.chain.lock().unwrap().push_block(b.clone());
                self.pending.lock().unwrap().clear();
            }
            None => {
                self.pending.lock().unwrap().push(tx.clone());
            }
        }
        Ok(block)
    }

    pub async fn process(&self) -> ProcessReport {
        let _w = self.write_lock.lock().await;
        let mut report = ProcessReport::default();
        let mut blok_baru: Vec<Block> = Vec::new();

        if let Some(block) = self.finalize_ready_pending().await {
            blok_baru.push(block);
        }

        loop {
            let mut progress = false;
            let mut kandidat = self.mempool_all();
            kandidat
                .sort_by(|a, b| (a.sender.as_str(), a.nonce).cmp(&(b.sender.as_str(), b.nonce)));

            let mut tertahan: HashSet<String> = HashSet::new();

            for tx in kandidat {
                if tertahan.contains(&tx.sender) {
                    continue;
                }

                let state = match self.ledger.get_account(&tx.sender).await {
                    Ok(Some(s)) => s,
                    _ => {
                        tertahan.insert(tx.sender.clone());
                        continue;
                    }
                };

                let nonce = i64::try_from(tx.nonce).unwrap_or(i64::MAX);

                if nonce <= state.nonce {
                    self.drop_mempool(&tx.tx_id).await;
                    report.dibuang.push(tx.tx_id);
                    continue;
                }

                if nonce != state.nonce + 1 {
                    tertahan.insert(tx.sender.clone());
                    continue;
                }

                match self.execute_and_commit(&tx).await {
                    Ok(Some(b)) => {
                        blok_baru.push(b);
                        report.executed.push(tx.tx_id);
                        progress = true;
                    }
                    Ok(None) => {
                        report.executed.push(tx.tx_id);
                        progress = true;
                    }
                    Err(reason) => {
                        self.drop_mempool(&tx.tx_id).await;
                        tertahan.insert(tx.sender.clone());
                        report.ditolak.push(Rejected {
                            tx_id: tx.tx_id,
                            reason,
                        });
                    }
                }
            }

            if !progress {
                break;
            }
        }

        for b in blok_baru {
            self.broadcast(Message::Block { block: b }, None);
        }

        report.menunggu = self.mempool_ids();
        report
    }

    /// Finalize already executed pending transactions when this node now owns
    /// the proposer turn. This also lets a restarted node finish a full pending
    /// block without waiting for an unrelated new transaction.
    async fn finalize_ready_pending(&self) -> Option<Block> {
        let pending_now = self.pending_transactions();
        let index = self.chain.lock().unwrap().len() as u64;
        if pending_now.len() < self.block_size || self.authority.proposer_for(index) != self.node_id
        {
            return None;
        }

        let block = self
            .chain
            .lock()
            .unwrap()
            .next_block(&self.node_id, pending_now);
        let mut db = match self.ledger.pool().begin().await {
            Ok(db) => db,
            Err(error) => {
                eprintln!(
                    "{}",
                    serde_json::json!({"level":"error","event":"pending_block_finalize_failed","node":self.node_id,"reason":error.to_string()})
                );
                return None;
            }
        };
        let operation = async {
            sqlx::query("INSERT INTO blocks (idx, previous_hash, proposer, hash, txs) VALUES ($1, $2, $3, $4, $5)")
                .bind(block.index as i64)
                .bind(&block.previous_hash)
                .bind(&block.proposer)
                .bind(&block.hash)
                .bind(to_json(&block.txs).map_err(sqlx::Error::Protocol)?)
                .execute(&mut *db)
                .await?;
            sqlx::query("DELETE FROM pending").execute(&mut *db).await?;
            db.commit().await
        }.await;
        if let Err(error) = operation {
            eprintln!(
                "{}",
                serde_json::json!({"level":"error","event":"pending_block_finalize_failed","node":self.node_id,"reason":error.to_string()})
            );
            return None;
        }
        self.chain.lock().unwrap().push_block(block.clone());
        self.pending.lock().unwrap().clear();
        Some(block)
    }

    /// Menerapkan rantai dari node lain. Transaksi tereksekusi yang belum masuk blok
    /// dibatalkan, blok peer diterapkan, lalu transaksi yang masih relevan dikembalikan
    /// ke mempool dan dieksekusi ulang oleh process. Semua dalam satu transaksi database.
    /// Menerapkan rantai dari node lain, lalu mengeksekusi ulang transaksi yang
    /// dikembalikan ke mempool. `process` dipanggil setelah lock sync dilepas,
    /// sehingga tidak ada deadlock pada `write_lock`.
    pub async fn sync_from(&self, blocks: Vec<Block>) -> Result<bool, SyncError> {
        let r = self.sync_inner(blocks).await;
        if let Ok(true) = r {
            self.process().await;
        }
        r
    }

    async fn sync_inner(&self, blocks: Vec<Block>) -> Result<bool, SyncError> {
        let _w = self.write_lock.lock().await;
        let local = self.chain();

        let cand = match sinkronkan(&self.authority, &local, blocks)? {
            None => return Ok(false),
            Some(c) => c,
        };
        let baru: Vec<Block> = cand.blocks()[local.len()..].to_vec();

        let mut db = self
            .ledger
            .pool()
            .begin()
            .await
            .map_err(|e| SyncError::Db(e.to_string()))?;

        // 1. Batalkan pending, dari yang terakhir dieksekusi.
        let pend_rows: Vec<(String,)> =
            sqlx::query_as("SELECT data FROM pending ORDER BY seq DESC")
                .fetch_all(&mut *db)
                .await
                .map_err(|e| SyncError::Db(e.to_string()))?;
        let mut dikembalikan: Vec<SignedTx> = Vec::with_capacity(pend_rows.len());
        for (s,) in &pend_rows {
            let tx = parse_tx(s).map_err(|e| SyncError::Db(e.to_string()))?;
            self.ledger
                .undo_tx_in(&mut db, &tx)
                .await
                .map_err(|e| SyncError::Db(e.to_string()))?;
            dikembalikan.push(tx);
        }
        dikembalikan.reverse();

        sqlx::query("DELETE FROM pending")
            .execute(&mut *db)
            .await
            .map_err(|e| SyncError::Db(e.to_string()))?;

        // 2. Terapkan blok peer.
        for b in &baru {
            for tx in &b.txs {
                self.ledger
                    .execute_tx_in(&mut db, tx)
                    .await
                    .map_err(|e| SyncError::Tx(e.to_string()))?;
            }
            sqlx::query(
                "INSERT INTO blocks (idx, previous_hash, proposer, hash, txs) VALUES ($1, $2, $3, $4, $5)",
            )
            .bind(b.index as i64)
            .bind(&b.previous_hash)
            .bind(&b.proposer)
            .bind(&b.hash)
            .bind(to_json(&b.txs).map_err(SyncError::Db)?)
            .execute(&mut *db)
            .await
            .map_err(|e| SyncError::Db(e.to_string()))?;
        }

        // 3. Kembalikan transaksi yang dibatalkan ke mempool database.
        for tx in &dikembalikan {
            sqlx::query(
                "INSERT INTO mempool (tx_id, sender, nonce, data) VALUES ($1, $2, $3, $4)
                 ON CONFLICT (tx_id) DO NOTHING",
            )
            .bind(&tx.tx_id)
            .bind(&tx.sender)
            .bind(i64::try_from(tx.nonce).unwrap_or(i64::MAX))
            .bind(to_json(tx).map_err(SyncError::Db)?)
            .execute(&mut *db)
            .await
            .map_err(|e| SyncError::Db(e.to_string()))?;
        }

        // 4. Buang yang nonce-nya sudah tercakup rantai. Ini mencegah eksekusi ganda.
        let stale: Vec<(String,)> = sqlx::query_as(
            "DELETE FROM mempool m USING accounts a
             WHERE m.sender = a.id AND m.nonce <= a.nonce
             RETURNING m.tx_id",
        )
        .fetch_all(&mut *db)
        .await
        .map_err(|e| SyncError::Db(e.to_string()))?;

        db.commit()
            .await
            .map_err(|e| SyncError::Db(e.to_string()))?;

        // Memori diperbarui hanya setelah commit berhasil.
        let stale_ids: HashSet<String> = stale.into_iter().map(|(id,)| id).collect();
        *self.chain.lock().unwrap() = cand;
        self.pending.lock().unwrap().clear();
        let mut mp = self.mempool.lock().unwrap();
        for id in &stale_ids {
            mp.remove(id);
        }
        for tx in dikembalikan {
            if !stale_ids.contains(&tx.tx_id) {
                mp.restore(tx);
            }
        }
        Ok(true)
    }

    pub async fn run(self: Arc<Self>, listener: TcpListener, peers: Vec<String>) {
        self.run_network(listener, peers, true).await;
    }

    /// Jalankan jaringan P2P tanpa worker auto-process untuk tes gossip.
    /// Jalur produksi tetap menggunakan [`Node::run`].
    #[doc(hidden)]
    pub async fn run_without_auto_processing_for_test(
        self: Arc<Self>,
        listener: TcpListener,
        peers: Vec<String>,
    ) {
        self.run_network(listener, peers, false).await;
    }

    async fn run_network(
        self: Arc<Self>,
        listener: TcpListener,
        peers: Vec<String>,
        auto_process: bool,
    ) {
        // Wake once on startup so transactions restored from Postgres are not
        // left idle after a process restart.
        if auto_process {
            if self.mempool_len() > 0 || self.pending_block_len() > 0 {
                self.auto_process.notify_one();
            }
            let processor = self.clone();
            tokio::spawn(async move {
                loop {
                    processor.auto_process.notified().await;
                    // Gabungkan transaksi yang masuk berdekatan agar block size
                    // tercapai tanpa meminta operator menekan tombol proses.
                    tokio::time::sleep(Duration::from_millis(75)).await;
                    let report = processor.process().await;
                    for rejected in report.ditolak {
                        eprintln!(
                            "{}",
                            serde_json::json!({"level":"warn","event":"transaction_rejected_during_auto_processing","node":processor.node_id,"tx_id":rejected.tx_id,"reason":rejected.reason})
                        );
                    }
                }
            });
        }

        let acceptor = self.clone();
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, _)) => {
                        let n = acceptor.clone();
                        tokio::spawn(async move {
                            n.run_connection(stream, false).await;
                        });
                    }
                    Err(_) => break,
                }
            }
        });

        for addr in peers {
            let n = self.clone();
            tokio::spawn(async move {
                n.dial_loop(addr).await;
            });
        }
    }

    async fn dial_loop(self: Arc<Self>, addr: String) {
        loop {
            let delay = match TcpStream::connect(&addr).await {
                Ok(stream) => match self.clone().run_connection(stream, true).await {
                    Outcome::Duplicate => DUPLICATE_RECONNECT_DELAY,
                    _ => RECONNECT_DELAY,
                },
                Err(_) => RECONNECT_DELAY,
            };
            tokio::time::sleep(delay).await;
        }
    }

    async fn run_connection(self: Arc<Self>, stream: TcpStream, outbound: bool) -> Outcome {
        let (rd, mut wr) = stream.into_split();
        let mut reader = BufReader::new(rd);

        let hello = Message::Hello {
            node_id: self.node_id.clone(),
            version: PROTOCOL_VERSION,
            fingerprint: self.fingerprint(),
        };
        if write_msg(&mut wr, &hello).await.is_err() {
            return Outcome::Closed;
        }

        let peer = match read_msg(&mut reader).await {
            Some(Message::Hello {
                node_id,
                version,
                fingerprint,
            }) if version == PROTOCOL_VERSION && node_id != self.node_id => {
                if fingerprint != self.fingerprint() {
                    eprintln!(
                        "{}",
                        serde_json::json!({"level":"warn","event":"peer_rejected","node":self.node_id,"peer":node_id,"reason":"configuration_fingerprint_mismatch"})
                    );
                    return Outcome::Rejected;
                }
                node_id
            }
            _ => return Outcome::Rejected,
        };

        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let (kill_tx, mut kill_rx) = oneshot::channel::<()>();
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);

        if !self.take_slot(&peer, id, outbound, tx.clone(), kill_tx) {
            return Outcome::Duplicate;
        }

        let writer = tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                if write_msg(&mut wr, &msg).await.is_err() {
                    break;
                }
            }
        });

        let hb_tx = tx.clone();
        let heartbeat = tokio::spawn(async move {
            let mut tick = tokio::time::interval(HEARTBEAT_INTERVAL);
            tick.tick().await;
            loop {
                tick.tick().await;
                if hb_tx.send(Message::Ping).is_err() {
                    break;
                }
            }
        });

        let _ = tx.send(Message::Sync {
            txs: self.transactions_to_share(),
        });
        let _ = tx.send(Message::ChainReq);

        let outcome = loop {
            tokio::select! {
                _ = &mut kill_rx => break Outcome::Closed,
                msg = read_msg(&mut reader) => match msg {
                    Some(m) => self.handle(&peer, &tx, m).await,
                    None => break Outcome::Closed,
                },
            }
        };

        heartbeat.abort();
        writer.abort();
        self.remove_slot(&peer, id);
        outcome
    }

    fn take_slot(
        &self,
        peer: &str,
        id: u64,
        outbound: bool,
        tx: mpsc::UnboundedSender<Message>,
        kill: oneshot::Sender<()>,
    ) -> bool {
        let mut conns = self.conns.lock().unwrap();
        if conns.contains_key(peer) {
            let keep_outbound = self.node_id.as_str() < peer;
            if outbound != keep_outbound {
                return false;
            }
        }
        if let Some(old) = conns.remove(peer) {
            let _ = old.kill.send(());
        }
        conns.insert(peer.to_string(), Conn { id, tx, kill });
        true
    }

    fn remove_slot(&self, peer: &str, id: u64) {
        let mut conns = self.conns.lock().unwrap();
        if conns.get(peer).map(|c| c.id) == Some(id) {
            conns.remove(peer);
        }
    }

    /// Mengirim satu pesan dari peer ke node ini, seolah datang dari jaringan.
    /// Balasan node dikirim ke `out`. Dipakai tes dan tidak mengubah perilaku.
    pub async fn deliver(&self, peer: &str, msg: Message, out: &mpsc::UnboundedSender<Message>) {
        self.handle(peer, out, msg).await
    }

    async fn handle(&self, peer: &str, out: &mpsc::UnboundedSender<Message>, msg: Message) {
        match msg {
            Message::Tx { tx } => self.receive_tx(peer, tx).await,
            Message::Sync { txs } => {
                for tx in txs {
                    self.receive_tx(peer, tx).await;
                }
            }
            Message::Block { block } => self.receive_block(peer, block, out).await,
            Message::ChainReq => {
                let blocks = self.chain().blocks().to_vec();
                let _ = out.send(Message::Chain { blocks });
            }
            Message::Chain { blocks } => {
                if let Err(e) = self.sync_from(blocks).await {
                    eprintln!(
                        "{}",
                        serde_json::json!({"level":"warn","event":"chain_rejected","node":self.node_id,"peer":peer,"reason":e.to_string()})
                    );
                }
            }
            Message::Ping => {
                let _ = out.send(Message::Pong);
            }
            Message::Pong | Message::Hello { .. } => {}
        }
    }

    async fn receive_block(&self, peer: &str, block: Block, out: &mpsc::UnboundedSender<Message>) {
        let local_len = self.chain().len() as u64;
        if block.index < local_len {
            return;
        }
        if block.index > local_len {
            let _ = out.send(Message::ChainReq);
            return;
        }

        let kandidat = self.chain().with_block(block.clone());
        match self.sync_from(kandidat.blocks().to_vec()).await {
            Ok(true) => self.broadcast(Message::Block { block }, Some(peer)),
            Ok(false) => {}
            Err(e) => eprintln!(
                "{}",
                serde_json::json!({"level":"warn","event":"block_rejected","node":self.node_id,"peer":peer,"index":block.index,"reason":e.to_string()})
            ),
        }
    }

    async fn receive_tx(&self, from: &str, tx: SignedTx) {
        if let Ok(true) = self.admit_tx(tx.clone()).await {
            self.broadcast(Message::Tx { tx }, Some(from));
            self.auto_process.notify_one();
        }
    }

    fn broadcast(&self, msg: Message, exclude: Option<&str>) {
        let conns = self.conns.lock().unwrap();
        for (peer, conn) in conns.iter() {
            if Some(peer.as_str()) == exclude {
                continue;
            }
            let _ = conn.tx.send(msg.clone());
        }
    }
}

async fn write_msg(wr: &mut OwnedWriteHalf, msg: &Message) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(msg).expect("Message selalu bisa diserialisasi");
    line.push(b'\n');
    wr.write_all(&line).await
}

async fn read_msg(reader: &mut BufReader<OwnedReadHalf>) -> Option<Message> {
    let mut line = String::new();
    let n = tokio::time::timeout(HEARTBEAT_TIMEOUT, reader.read_line(&mut line))
        .await
        .ok()?
        .ok()?;
    if n == 0 {
        return None;
    }
    serde_json::from_str(&line).ok()
}
