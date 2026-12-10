use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};

use crate::auth::AuthError;
use crate::mempool::Mempool;
use crate::signatures::SignedTx;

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
    Ping,
    Pong,
}

/// Hasil satu koneksi, dipakai untuk memilih jeda sebelum dial ulang.
#[derive(Debug, PartialEq)]
enum Outcome {
    Closed,
    Duplicate,
    Rejected,
}

/// Koneksi yang sedang aktif ke satu peer.
struct Conn {
    id: u64,
    tx: mpsc::UnboundedSender<Message>,
    // Mengirim () ke sini akan menghentikan koneksi ini dari luar.
    kill: oneshot::Sender<()>,
}

pub struct Node {
    node_id: String,
    mempool: Mutex<Mempool>,
    conns: Mutex<HashMap<String, Conn>>,
    next_id: AtomicU64,
}

impl Node {
    pub fn new(node_id: &str) -> Self {
        Node {
            node_id: node_id.to_string(),
            mempool: Mutex::new(Mempool::default()),
            conns: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn node_id(&self) -> &str {
        &self.node_id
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

    /// Transaksi dari klien lokal. Diverifikasi, masuk mempool, lalu disebarkan ke semua peer.
    pub fn submit(&self, tx: SignedTx) -> Result<bool, AuthError> {
        let added = self.mempool.lock().unwrap().add(tx.clone())?;
        if added {
            self.broadcast(Message::Tx { tx }, None);
        }
        Ok(added)
    }

    /// Mulai melayani koneksi masuk dan terus mencoba terhubung ke semua peer.
    /// Fungsi ini langsung kembali. Pekerjaannya berjalan di background task.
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

    /// Terus mencoba terhubung. Jika koneksi putus, tunggu sebelum mencoba lagi.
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

    /// Melayani satu koneksi: HELLO, daftar slot, SYNC, lalu membaca pesan sampai putus.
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

        // Penulis: satu task yang menulis semua pesan keluar, sesuai urutan masuk channel.
        let writer = tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                if write_msg(&mut wr, &msg).await.is_err() {
                    break;
                }
            }
        });

        // Heartbeat: kirim PING berkala lewat channel yang sama.
        let hb_tx = tx.clone();
        let heartbeat = tokio::spawn(async move {
            let mut tick = tokio::time::interval(HEARTBEAT_INTERVAL);
            tick.tick().await; // tick pertama langsung menyala, dilewati
            loop {
                tick.tick().await;
                if hb_tx.send(Message::Ping).is_err() {
                    break;
                }
            }
        });

        // Peer baru langsung menerima seluruh mempool kita.
        let _ = tx.send(Message::Sync {
            txs: self.mempool_all(),
        });

        let outcome = loop {
            tokio::select! {
                _ = &mut kill_rx => break Outcome::Closed,
                msg = read_msg(&mut reader) => match msg {
                    Some(m) => self.handle(&peer, &tx, m),
                    None => break Outcome::Closed,
                },
            }
        };

        heartbeat.abort();
        writer.abort();
        self.remove_slot(&peer, id);
        outcome
    }

    /// Aturan tie-break: koneksi yang dibuka node dengan node_id lebih kecil yang dipertahankan.
    /// Kedua sisi memakai aturan yang sama, sehingga memilih koneksi yang sama.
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

    /// Hapus slot hanya jika masih milik koneksi ini. Koneksi yang sudah diganti tidak menghapus slot baru.
    fn remove_slot(&self, peer: &str, id: u64) {
        let mut conns = self.conns.lock().unwrap();
        if conns.get(peer).map(|c| c.id) == Some(id) {
            conns.remove(peer);
        }
    }

    fn handle(&self, peer: &str, out: &mpsc::UnboundedSender<Message>, msg: Message) {
        match msg {
            Message::Tx { tx } => self.receive_tx(peer, tx),
            Message::Sync { txs } => {
                for tx in txs {
                    self.receive_tx(peer, tx);
                }
            }
            Message::Ping => {
                let _ = out.send(Message::Pong);
            }
            Message::Pong | Message::Hello { .. } => {}
        }
    }

    /// Gossip: transaksi yang tidak sah dibuang. Yang baru diteruskan ke peer lain, kecuali pengirimnya.
    fn receive_tx(&self, from: &str, tx: SignedTx) {
        let added = self.mempool.lock().unwrap().add(tx.clone());
        if let Ok(true) = added {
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

    fn mempool_all(&self) -> Vec<SignedTx> {
        self.mempool.lock().unwrap().all()
    }
}

async fn write_msg(wr: &mut OwnedWriteHalf, msg: &Message) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(msg).expect("Message selalu bisa diserialisasi");
    line.push(b'\n');
    wr.write_all(&line).await
}

/// Membaca satu baris JSON. None berarti koneksi putus, timeout, atau format rusak.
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
