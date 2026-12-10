use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};

use crate::auth::verify_tx;
use crate::chain::{Block, Chain};
use crate::consensus::Authority;
use crate::ledger::Ledger;
use crate::mempool::{AdmissionError, Mempool};
use crate::replication::{digest_keadaan, sinkronkan, SyncError};
use crate::signatures::SignedTx;

pub const DEFAULT_BLOCK_SIZE: usize = 5;
pub const PROTOCOL_VERSION: u32 = 1;
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
const HEARTBEAT_TIMEOUT: Duration = Duration::from_secs(15);
const RECONNECT_DELAY: Duration = Duration::from_secs(2);
const DUPLICATE_RECONNECT_DELAY: Duration = Duration::from_secs(10);

/// Pesan di jaringan. Satu objek JSON per baris, dengan field "type" sebagai penanda.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "UPPERCASE")]
pub enum Message {
    Hello { node_id: String, version: u32 },
    Sync { txs: Vec<SignedTx> },
    Tx { tx: SignedTx },
    /// Blok baru yang baru terbentuk di node pembuatnya.
    Block { block: Block },
    ChainReq,
    Chain { blocks: Vec<Block> },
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
}

impl Node {
    pub fn new(node_id: &str, ledger: Ledger) -> Self {
        Self::with_config(node_id, ledger, DEFAULT_BLOCK_SIZE, Authority::new(vec![node_id.to_string()]))
    }

    pub fn with_block_size(node_id: &str, ledger: Ledger, block_size: usize) -> Self {
        Self::with_config(node_id, ledger, block_size, Authority::new(vec![node_id.to_string()]))
    }

    pub fn with_config(node_id: &str, ledger: Ledger, block_size: usize, authority: Authority) -> Self {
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
        }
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

    pub fn peer_ids(&self) -> Vec<String> {
        self.conns.lock().unwrap().keys().cloned().collect()
    }

    fn mempool_all(&self) -> Vec<SignedTx> {
        self.mempool.lock().unwrap().all()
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
        }
        Ok(added)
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

        self.mempool.lock().unwrap().admit(tx, pengirim)
    }

    /// Mencatat transaksi tereksekusi. Mengembalikan blok jika blok baru terbentuk di node ini.
    /// Blok hanya dibentuk oleh validator yang gilirannya untuk index berikutnya.
    /// Setiap kunci diambil dan dilepas sendiri-sendiri, tidak ada yang ditahan bersamaan.
    fn record_block(&self, tx: SignedTx) -> Option<Block> {
        {
            self.pending.lock().unwrap().push(tx);
        }
        let penuh = {
            let pending = self.pending.lock().unwrap();
            pending.len() >= self.block_size
        };
        if !penuh {
            return None;
        }

        let index_berikut = self.chain.lock().unwrap().len() as u64;
        if self.authority.proposer_for(index_berikut) != self.node_id {
            // Bukan gilirannya. Buffer tetap utuh sampai node ini mendapat giliran.
            return None;
        }

        let txs = std::mem::take(&mut *self.pending.lock().unwrap());
        let block = self.chain.lock().unwrap().append_by(&self.node_id, txs);
        Some(block)
    }

    /// Menerapkan rantai dari node lain. Ledger dan rantai hanya berubah jika semua pemeriksaan lolos.
    pub async fn sync_from(&self, blocks: Vec<Block>) -> Result<bool, SyncError> {
        let local = self.chain();
        let pending_len = self.pending_block_len();
        match sinkronkan(&self.ledger, &self.authority, &local, pending_len, blocks).await? {
            None => Ok(false),
            Some(baru) => {
                *self.chain.lock().unwrap() = baru;
                self.bersihkan_mempool().await;
                Ok(true)
            }
        }
    }

    /// Membuang transaksi di mempool yang nonce-nya sudah tercakup database.
    async fn bersihkan_mempool(&self) {
        let mut usang = Vec::new();
        for tx in self.mempool_all() {
            if let Ok(Some(state)) = self.ledger.get_account(&tx.sender).await {
                let nonce = i64::try_from(tx.nonce).unwrap_or(i64::MAX);
                if nonce <= state.nonce {
                    usang.push(tx.tx_id);
                }
            }
        }
        let mut mp = self.mempool.lock().unwrap();
        for id in usang {
            mp.remove(&id);
        }
    }

    pub async fn process(&self) -> ProcessReport {
        let mut report = ProcessReport::default();
        let mut blok_baru: Vec<Block> = Vec::new();

        loop {
            let mut progress = false;
            let mut kandidat = self.mempool_all();
            kandidat.sort_by(|a, b| (a.sender.as_str(), a.nonce).cmp(&(b.sender.as_str(), b.nonce)));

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
                    self.mempool.lock().unwrap().remove(&tx.tx_id);
                    report.dibuang.push(tx.tx_id);
                    continue;
                }

                if nonce != state.nonce + 1 {
                    tertahan.insert(tx.sender.clone());
                    continue;
                }

                match self.ledger.execute_tx(&tx).await {
                    Ok(()) => {
                        self.mempool.lock().unwrap().remove(&tx.tx_id);
                        if let Some(b) = self.record_block(tx.clone()) {
                            blok_baru.push(b);
                        }
                        report.executed.push(tx.tx_id);
                        progress = true;
                    }
                    Err(e) => {
                        self.mempool.lock().unwrap().remove(&tx.tx_id);
                        tertahan.insert(tx.sender.clone());
                        report.ditolak.push(Rejected {
                            tx_id: tx.tx_id,
                            reason: e.to_string(),
                        });
                    }
                }
            }

            if !progress {
                break;
            }
        }

        // Siarkan blok yang terbentuk, setelah semua kunci dilepas, berurutan sesuai index.
        for b in blok_baru {
            self.broadcast(Message::Block { block: b }, None);
        }

        report.menunggu = self.mempool_ids();
        report
    }

    pub async fn run(self: Arc<Self>, listener: TcpListener, peers: Vec<String>) {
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
        };
        if write_msg(&mut wr, &hello).await.is_err() {
            return Outcome::Closed;
        }

        let peer = match read_msg(&mut reader).await {
            Some(Message::Hello { node_id, version })
                if version == PROTOCOL_VERSION && node_id != self.node_id =>
            {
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
            txs: self.mempool_all(),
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
                    eprintln!("[{}] rantai dari {peer} ditolak: {e}", self.node_id);
                }
            }
            Message::Ping => {
                let _ = out.send(Message::Pong);
            }
            Message::Pong | Message::Hello { .. } => {}
        }
    }

    /// Blok baru dari peer. Jika tepat menyambung ke rantai lokal, diverifikasi lewat jalur
    /// sinkronisasi yang sama. Jika index melompat, minta rantai penuh. Blok yang sudah dimiliki diabaikan.
    /// Blok yang diterima dan valid diteruskan ke peer lain selain pengirimnya.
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
            Err(e) => eprintln!("[{}] blok {} dari {peer} ditolak: {e}", self.node_id, block.index),
        }
    }

    async fn receive_tx(&self, from: &str, tx: SignedTx) {
        if let Ok(true) = self.admit_tx(tx.clone()).await {
            self.broadcast(Message::Tx { tx }, Some(from));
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
