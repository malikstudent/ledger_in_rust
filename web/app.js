const byId = (id) => document.getElementById(id);
const encoder = new TextEncoder();
const API_BASE_URL = (window.LEDGER_API_BASE_URL ?? "").replace(/\/$/, "");
const TEMPLATE_USER = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const PKCS8_ED25519_PREFIX = "302e020100300506032b657004220420";
const SIGNING_DOMAIN = "MINILEDGER-TX-V1|";

let wallet = null;

byId("template-address").textContent = TEMPLATE_USER;

function toHex(bytes) {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function fromHex(value) {
  if (!/^(?:[0-9a-f]{2})+$/i.test(value)) throw new Error("Hex key tidak valid.");
  return Uint8Array.from(value.match(/.{2}/g), (byte) => Number.parseInt(byte, 16));
}

function concatBytes(...parts) {
  const output = new Uint8Array(parts.reduce((size, part) => size + part.length, 0));
  let offset = 0;
  for (const part of parts) {
    output.set(part, offset);
    offset += part.length;
  }
  return output;
}

function pkcs8ForSeed(seedHex) {
  return concatBytes(fromHex(PKCS8_ED25519_PREFIX), fromHex(seedHex));
}

async function makeWallet(seedHex, publicHex) {
  const privateKey = await crypto.subtle.importKey(
    "pkcs8",
    pkcs8ForSeed(seedHex),
    { name: "Ed25519" },
    false,
    ["sign"],
  );
  const publicBytes = fromHex(publicHex);
  const publicKey = await crypto.subtle.importKey(
    "raw",
    publicBytes,
    { name: "Ed25519" },
    false,
    ["verify"],
  );
  const proof = encoder.encode("MINILEDGER-WALLET-IMPORT-CHECK-V1");
  const signature = await crypto.subtle.sign("Ed25519", privateKey, proof);
  if (!await crypto.subtle.verify("Ed25519", publicKey, signature, proof)) {
    throw new Error("Seed privat dan public key backup tidak cocok.");
  }
  const addressDigest = await crypto.subtle.digest(
    "SHA-256",
    concatBytes(encoder.encode("ed25519|"), publicBytes),
  );
  return {
    seedHex,
    publicHex: toHex(publicBytes),
    address: toHex(new Uint8Array(addressDigest)).slice(0, 40),
    privateKey,
    nextNonce: 1,
  };
}

function renderWallet() {
  byId("wallet-address").textContent = wallet?.address ?? "belum ada";
  byId("wallet-public").textContent = wallet?.publicHex ?? "—";
  byId("wallet-private").textContent = wallet?.seedHex ?? "—";
  byId("download-wallet").disabled = !wallet;
  byId("sign-submit").disabled = !wallet;
}

function logActivity(title, details) {
  const item = document.createElement("li");
  const heading = document.createElement("strong");
  heading.textContent = `${new Date().toLocaleTimeString()} — ${title}`;
  const body = document.createElement("pre");
  body.textContent = typeof details === "string" ? details : JSON.stringify(details, null, 2);
  item.append(heading, body);
  byId("activity").prepend(item);
}

function operationLabel(method, path) {
  const route = path.replace(/^rs[123]\//, "");
  if (route.endsWith("tx/process")) return "Meminta validator menjalankan transaksi";
  if (route.endsWith("tx/submit")) return "Mengirim transaksi bertanda tangan";
  if (route.endsWith("accounts") && method === "POST") return "Mendaftarkan akun dan saldo awal";
  if (route.includes("accounts/")) return "Membaca saldo akun";
  if (route.endsWith("accounts")) return "Memeriksa pendaftaran akun";
  if (route === "chain" || route.endsWith("/chain")) return "Memeriksa blok";
  if (route === "mempool" || route.endsWith("/mempool")) return "Memeriksa transaksi yang menunggu";
  if (route === "peers" || route.endsWith("/peers")) return "Memeriksa koneksi antar-node";
  if (route === "invariant" || route.endsWith("/invariant")) return "Memeriksa keseimbangan saldo";
  if (route === "state" || route.endsWith("/state")) return "Memeriksa keadaan ledger";
  if (route === "health" || route.endsWith("/health")) return "Memeriksa status node";
  return "Berkomunikasi dengan node";
}

async function api(path, { method = "GET", body, operatorToken } = {}) {
  const headers = { Accept: "application/json" };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (operatorToken) headers.Authorization = `Bearer ${operatorToken}`;

  const requestBody = body === undefined ? undefined : JSON.stringify(body);
  let response;
  let result;
  try {
    response = await fetch(`${API_BASE_URL}/api/${path}`, { method, headers, body: requestBody });
    const raw = await response.text();
    try {
      result = raw ? JSON.parse(raw) : null;
    } catch {
      result = raw;
    }
  } catch (error) {
    logActivity(`${operationLabel(method, path)} — gagal tersambung`, {
      request: body ?? null,
      error: error.message,
    });
    throw error;
  }

  // Token operator sengaja tidak dimasukkan ke activity log.
  logActivity(`${operationLabel(method, path)} — ${response.ok ? "berhasil" : "ditolak"} (kode ${response.status})`, {
    request: body ?? null,
    response: result,
  });
  return { ok: response.ok, status: response.status, data: result };
}

async function requireSuccess(path, options) {
  const result = await api(path, options);
  if (!result.ok) {
    const detail = result.data?.detail ?? JSON.stringify(result.data);
    throw new Error(`Operasi ditolak (HTTP ${result.status}): ${detail}`);
  }
  return result.data;
}

async function getJson(path) {
  const result = await api(path);
  if (!result.ok) throw new Error(`Data node tidak tersedia (HTTP ${result.status})`);
  return result.data;
}

function blockLabel(block) {
  const txCount = Array.isArray(block.txs) ? block.txs.length : 0;
  return `Blok ${block.index} — proposer ${block.proposer} — ${txCount} transaksi — ${block.hash}`;
}

async function refresh() {
  byId("error").textContent = "";
  byId("status").textContent = "memuat…";
  try {
    const [health, state, chain, mempool, peers, invariant] = await Promise.all([
      getJson("health"),
      getJson("state"),
      getJson("chain"),
      getJson("mempool"),
      getJson("peers"),
      getJson("invariant"),
    ]);

    byId("node").textContent = health.node;
    byId("status").textContent = health.status;
    byId("length").textContent = state.length;
    byId("digest").textContent = state.digest;
    byId("mempool").textContent = mempool.count;
    byId("peers").textContent = peers.connected.length ? peers.connected.join(", ") : "belum ada";
    byId("invariant").textContent = invariant.ok
      ? `OK (${invariant.total_balance} = ${invariant.total_minted})`
      : `GAGAL (${invariant.total_balance} ≠ ${invariant.total_minted})`;

    const list = byId("blocks");
    list.replaceChildren();
    for (const block of chain.blocks) {
      const item = document.createElement("li");
      item.textContent = blockLabel(block);
      list.append(item);
    }
  } catch (error) {
    byId("status").textContent = "tidak tersedia";
    byId("error").textContent = `Gagal membaca node: ${error.message}`;
  }
}

async function refreshAccounts() {
  if (!wallet) throw new Error("Buat atau pulihkan wallet lebih dulu.");
  for (const [id, address] of [["sender-account", wallet.address], ["template-account", TEMPLATE_USER]]) {
    try {
      const account = await getJson(`accounts/${address}`);
      byId(id).textContent = `alamat ${account.account_id}, saldo ${account.balance}, nonce ${account.nonce}`;
      if (id === "sender-account") {
        wallet.nextNonce = Math.max(wallet.nextNonce, account.nonce + 1);
        byId(id).textContent += `, nonce berikutnya di browser ${wallet.nextNonce}`;
      }
    } catch (error) {
      byId(id).textContent = error.message.includes("HTTP 404") ? "akun belum terdaftar" : error.message;
    }
  }
}

async function ensureAccount(node, address, initialBalance, token, label) {
  const prefix = `${node}/`;
  const existing = await api(`${prefix}accounts/${address}`);
  if (existing.ok) {
    logActivity(`${node}: ${label} sudah terdaftar`, existing.data);
    return existing.data;
  }
  if (existing.status !== 404) {
    throw new Error(`Gagal memeriksa ${label} di ${node}: HTTP ${existing.status}`);
  }
  return requireSuccess(`${prefix}accounts`, {
    method: "POST",
    body: { account_id: address, initial_balance: initialBalance },
    operatorToken: token,
  });
}

async function createWallet() {
  if (!crypto.subtle || !crypto.getRandomValues) {
    throw new Error("WebCrypto tidak tersedia. Buka situs lewat HTTPS atau localhost.");
  }
  const pair = await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"]);
  const privateDer = new Uint8Array(await crypto.subtle.exportKey("pkcs8", pair.privateKey));
  const publicBytes = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
  wallet = await makeWallet(toHex(privateDer.slice(-32)), toHex(publicBytes));
  renderWallet();
  logActivity("Wallet Ed25519 dibuat lokal", {
    address: wallet.address,
    note: "Kunci privat tidak dikirim ke server. Unduh backup sebelum meninggalkan halaman.",
  });
}

async function importWalletFile(file) {
  const backup = JSON.parse(await file.text());
  if (backup.scheme !== "ed25519" || !backup.private_seed || !backup.public_key) {
    throw new Error("Format backup tidak dikenal. Diperlukan scheme, private_seed, dan public_key.");
  }
  wallet = await makeWallet(backup.private_seed, backup.public_key);
  renderWallet();
  logActivity("Wallet dipulihkan dari file lokal", {
    address: wallet.address,
    note: "Kunci tetap hanya berada di memori tab ini.",
  });
}

async function signTransaction(sender, receiver, amount, nonce) {
  const canonical = JSON.stringify({ amount, nonce, receiver, sender });
  const canonicalBytes = encoder.encode(canonical);
  const txDigest = await crypto.subtle.digest("SHA-256", canonicalBytes);
  const message = concatBytes(encoder.encode(SIGNING_DOMAIN), canonicalBytes);
  const signature = await crypto.subtle.sign("Ed25519", wallet.privateKey, message);
  return {
    tx_id: toHex(new Uint8Array(txDigest)),
    sender,
    receiver,
    amount,
    nonce,
    scheme: "ed25519",
    public_key: wallet.publicHex,
    signature: toHex(new Uint8Array(signature)),
  };
}

byId("create-wallet").addEventListener("click", async () => {
  try {
    await createWallet();
  } catch (error) {
    byId("error").textContent = error.message;
  }
});

byId("wallet-file").addEventListener("change", async (event) => {
  const [file] = event.target.files;
  if (!file) return;
  try {
    await importWalletFile(file);
  } catch (error) {
    byId("error").textContent = error.message;
  } finally {
    event.target.value = "";
  }
});

byId("download-wallet").addEventListener("click", () => {
  if (!wallet) return;
  const backup = {
    scheme: "ed25519",
    address: wallet.address,
    public_key: wallet.publicHex,
    private_seed: wallet.seedHex,
  };
  const blob = new Blob([JSON.stringify(backup, null, 2)], { type: "application/json" });
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = `ledger-wallet-${wallet.address}.json`;
  link.click();
  URL.revokeObjectURL(url);
  logActivity("Backup wallet diunduh", {
    address: wallet.address,
    note: "File backup berisi private key. Simpan secara pribadi dan jangan kirimkan ke siapa pun.",
  });
});

byId("initialize-accounts").addEventListener("click", async () => {
  byId("error").textContent = "";
  try {
    if (!wallet) throw new Error("Buat atau pulihkan wallet lebih dulu.");
    const token = byId("operator-token").value;
    if (!token) throw new Error("Masukkan token operator untuk menjalankan genesis.");
    const amount = Number(byId("initial-balance").value);
    if (!Number.isSafeInteger(amount) || amount < 1) throw new Error("Saldo awal harus bilangan bulat positif.");

    logActivity("Langkah genesis dimulai", {
      explanation: "Membuat akun sender dengan saldo awal dan template user di database ketiga node.",
      minted: amount,
    });
    for (const node of ["rs1", "rs2", "rs3"]) {
      await ensureAccount(node, wallet.address, amount, token, "wallet sender");
      await ensureAccount(node, TEMPLATE_USER, 0, token, "template user");
    }
    byId("operator-token").value = "";
    await refreshAccounts();
    await refresh();
  } catch (error) {
    byId("error").textContent = error.message;
  }
});

byId("sign-submit").addEventListener("click", async () => {
  byId("error").textContent = "";
  try {
    if (!wallet) throw new Error("Buat atau pulihkan wallet lebih dulu.");
    const amount = Number(byId("transfer-amount").value);
    if (!Number.isSafeInteger(amount) || amount < 1) throw new Error("Jumlah transfer harus bilangan bulat positif.");

    const tx = await signTransaction(wallet.address, TEMPLATE_USER, amount, wallet.nextNonce);
    byId("signed-transaction").textContent = JSON.stringify(tx, null, 2);
    const state = await getJson("state");
    const validators = ["rs1", "rs2", "rs3"];
    const proposer = validators[state.length % validators.length];
    logActivity("Node tujuan dipilih dari giliran PoA", {
      next_block_index: state.length,
      proposer,
      explanation: "Transaksi dikirim langsung ke validator yang berhak membentuk blok berikutnya.",
    });
    logActivity("Transaksi ditandatangani di browser", {
      canonical_body: JSON.stringify({
        amount: tx.amount,
        nonce: tx.nonce,
        receiver: tx.receiver,
        sender: tx.sender,
      }),
      signing_domain: SIGNING_DOMAIN,
      signed_transaction: tx,
    });
    const result = await requireSuccess(`${proposer}/tx/submit`, { method: "POST", body: tx });
    wallet.nextNonce += 1;
    logActivity("Node menerima transaksi", result);
    await refresh();
  } catch (error) {
    byId("error").textContent = error.message;
  }
});

byId("process-transactions").addEventListener("click", async () => {
  byId("error").textContent = "";
  const token = byId("operator-token").value;
  if (!token) {
    byId("error").textContent = "Masukkan token operator untuk meminta validator memproses transaksi.";
    return;
  }
  try {
    const before = await getJson("state");
    const validators = ["rs1", "rs2", "rs3"];
    const proposer = validators[before.length % validators.length];
    logActivity("Validator dipilih dari giliran PoA", {
      next_block_index: before.length,
      proposer,
      explanation: "Daftar validator staging berurutan rs1, rs2, rs3; index blok menentukan giliran.",
    });
    const report = await requireSuccess(`${proposer}/tx/process`, { method: "POST", operatorToken: token });
    byId("operator-token").value = "";
    const after = await getJson("state");
    byId("process-note").textContent = after.length > before.length
      ? `Validator membentuk blok baru. Chain bertambah dari ${before.length} menjadi ${after.length}.`
      : `Validator mengeksekusi ${report.executed.length} transaksi, tetapi chain belum bertambah. Block size staging adalah 2; kirim satu transaksi lagi, lalu jalankan proses validator kembali.`;
    await refreshAccounts();
    await refresh();
  } catch (error) {
    byId("operator-token").value = "";
    byId("error").textContent = error.message;
  }
});

byId("refresh").addEventListener("click", refresh);
byId("refresh-accounts").addEventListener("click", async () => {
  byId("error").textContent = "";
  try {
    await refreshAccounts();
  } catch (error) {
    byId("error").textContent = error.message;
  }
});
byId("clear-activity").addEventListener("click", () => byId("activity").replaceChildren());

renderWallet();
refresh();
window.setInterval(refresh, 10_000);
