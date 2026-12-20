const byId = (id) => document.getElementById(id);
const encoder = new TextEncoder();
const API_BASE_URL = (window.LEDGER_API_BASE_URL ?? "").replace(/\/$/, "");
const PKCS8_ED25519_PREFIX = "302e020100300506032b657004220420";
const WALLET_ADDRESS_KEY = "ledger_rust_wallet_address";
const WALLET_NAME_KEY = "ledger_rust_display_name";
const WALLET_DB_NAME = "ledger_rust_wallet_v1";
const WALLET_STORE_NAME = "wallets";
const NODES = ["rs1", "rs2", "rs3"];
let wallet = null;
let knownProfiles = new Map();
let transactionPage = 1;
const TRANSACTIONS_PER_PAGE = 10;
const confirmingTransactions = new Set();

function toHex(bytes) {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function fromHex(value) {
  if (!/^(?:[0-9a-f]{2})+$/i.test(value)) throw new Error("Hex key tidak valid.");
  return Uint8Array.from(value.match(/.{2}/g), (byte) => Number.parseInt(byte, 16));
}

function concatBytes(...parts) {
  const result = new Uint8Array(parts.reduce((size, part) => size + part.length, 0));
  let offset = 0;
  for (const part of parts) { result.set(part, offset); offset += part.length; }
  return result;
}

async function addressFromPublic(publicBytes) {
  const digest = await crypto.subtle.digest("SHA-256", concatBytes(encoder.encode("ed25519|"), publicBytes));
  return toHex(new Uint8Array(digest)).slice(0, 40);
}

async function validateSavedWallet(saved, expectedAddress) {
  if (saved.privateKey?.type !== "private" || saved.privateKey.extractable || !saved.privateKey.usages.includes("sign")) {
    throw new Error("Kunci tersimpan tidak valid.");
  }
  const publicBytes = fromHex(saved.publicHex);
  const publicKey = await crypto.subtle.importKey("raw", publicBytes, { name: "Ed25519" }, false, ["verify"]);
  const challenge = encoder.encode("MINILEDGER-WALLET-IMPORT-CHECK-V1");
  const proof = await crypto.subtle.sign("Ed25519", saved.privateKey, challenge);
  if (!await crypto.subtle.verify("Ed25519", publicKey, proof, challenge)) {
    throw new Error("Kunci privat dan publik tersimpan tidak cocok.");
  }
  const address = await addressFromPublic(publicBytes);
  if (saved.address !== address || expectedAddress !== address) throw new Error("Alamat wallet tersimpan tidak cocok dengan kunci.");
  return { ...saved, nextNonce: 1 };
}

async function makeWallet(seedHex, publicHex) {
  const privateKey = await crypto.subtle.importKey("pkcs8", concatBytes(fromHex(PKCS8_ED25519_PREFIX), fromHex(seedHex)), { name: "Ed25519" }, false, ["sign"]);
  const publicBytes = fromHex(publicHex);
  const publicKey = await crypto.subtle.importKey("raw", publicBytes, { name: "Ed25519" }, false, ["verify"]);
  const challenge = encoder.encode("MINILEDGER-WALLET-IMPORT-CHECK-V1");
  const proof = await crypto.subtle.sign("Ed25519", privateKey, challenge);
  if (!await crypto.subtle.verify("Ed25519", publicKey, proof, challenge)) throw new Error("Seed privat dan kunci publik tidak cocok.");
  return { publicHex: toHex(publicBytes), address: await addressFromPublic(publicBytes), privateKey, nextNonce: 1 };
}

function openWalletDb() {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(WALLET_DB_NAME, 1);
    request.onupgradeneeded = () => request.result.createObjectStore(WALLET_STORE_NAME, { keyPath: "address" });
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(request.error ?? new Error("Penyimpanan wallet browser tidak tersedia."));
    request.onblocked = () => reject(new Error("Penyimpanan wallet sedang diblokir tab lain. Tutup tab Ledger lain lalu muat ulang."));
  });
}

async function persistWallet(currentWallet) {
  if (currentWallet.privateKey?.type !== "private" || currentWallet.privateKey.extractable) {
    throw new Error("Penyimpanan menolak kunci privat yang dapat diekspor.");
  }
  const db = await openWalletDb();
  try {
    await new Promise((resolve, reject) => {
      const transaction = db.transaction(WALLET_STORE_NAME, "readwrite");
      transaction.objectStore(WALLET_STORE_NAME).put({
        address: currentWallet.address,
        publicHex: currentWallet.publicHex,
        privateKey: currentWallet.privateKey,
      });
      transaction.oncomplete = resolve;
      transaction.onerror = () => reject(transaction.error ?? new Error("Gagal menyimpan wallet di browser."));
      transaction.onabort = () => reject(transaction.error ?? new Error("Penyimpanan wallet dibatalkan."));
    });
  } catch (error) {
    if (error.name === "DataCloneError" || error.name === "NotSupportedError") {
      throw new Error("Browser ini tidak mendukung penyimpanan kunci wallet yang aman. Coba browser modern melalui HTTPS.");
    }
    throw error;
  } finally { db.close(); }
}

async function loadWallet(address) {
  const db = await openWalletDb();
  try {
    return await new Promise((resolve, reject) => {
      const request = db.transaction(WALLET_STORE_NAME, "readonly").objectStore(WALLET_STORE_NAME).get(address);
      request.onsuccess = () => resolve(request.result ?? null);
      request.onerror = () => reject(request.error ?? new Error("Gagal membaca wallet dari browser."));
    });
  } finally { db.close(); }
}

function showError(message = "") { byId("error").textContent = message; }
function renderWallet() {
  byId("wallet-address").textContent = wallet?.address ?? localStorage.getItem(WALLET_ADDRESS_KEY) ?? "belum ada";
  byId("wallet-public").textContent = wallet?.publicHex ?? "—";
  byId("save-profile").disabled = !wallet;
  byId("fund-wallet").disabled = !wallet;
  byId("send-transfer").disabled = !wallet;
  byId("profile-name").textContent = localStorage.getItem(WALLET_NAME_KEY) ?? "belum terdaftar";
}

async function api(path, { method = "GET", body, operatorToken } = {}) {
  const headers = { Accept: "application/json" };
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (operatorToken) headers.Authorization = `Bearer ${operatorToken}`;
  const response = await fetch(`${API_BASE_URL}/api/${path}`, {
    method, headers, body: body === undefined ? undefined : JSON.stringify(body),
  });
  const raw = await response.text();
  let data;
  try { data = raw ? JSON.parse(raw) : null; } catch { data = raw; }
  if (!response.ok) throw new Error(data?.detail ?? `Permintaan gagal (HTTP ${response.status})`);
  return data;
}

async function signedProfile(displayName) {
  const payload = { address: wallet.address, display_name: displayName.trim() };
  const canonical = JSON.stringify(payload);
  const signature = await crypto.subtle.sign("Ed25519", wallet.privateKey,
    concatBytes(encoder.encode("MINILEDGER-PROFILE-V1|"), encoder.encode(canonical)));
  return { ...payload, public_key: wallet.publicHex, signature: toHex(new Uint8Array(signature)) };
}

async function loadProfiles() {
  const data = await api("rs1/profiles");
  knownProfiles = new Map(data.profiles.map((p) => [p.address, p.display_name]));
  const ownAddress = wallet?.address ?? localStorage.getItem(WALLET_ADDRESS_KEY);
  if (ownAddress && knownProfiles.has(ownAddress)) {
    const savedName = knownProfiles.get(ownAddress);
    byId("profile-name").textContent = savedName;
    localStorage.setItem(WALLET_NAME_KEY, savedName);
  }
  const list = byId("profiles"); list.replaceChildren();
  const select = byId("recipient"); select.replaceChildren();
  for (const profile of data.profiles) {
    const { address, display_name: displayName, balance } = profile;
    const item = document.createElement("li"); item.textContent = `${displayName} — saldo ${balance} coin — ${address}`; list.append(item);
    if (address === ownAddress) continue;
    const option = document.createElement("option"); option.value = address; option.textContent = `${displayName} — saldo ${balance} coin`; select.append(option);
  }
  if (!select.options.length) {
    const option = document.createElement("option"); option.value = ""; option.textContent = "Belum ada profil penerima lain"; select.append(option);
  }
  select.disabled = !wallet || !select.options.length || !select.value;
}

async function refreshAccount() {
  const address = wallet?.address ?? localStorage.getItem(WALLET_ADDRESS_KEY);
  if (!address) { byId("wallet-balance").textContent = "Buat atau pulihkan wallet lebih dulu"; return; }
  try {
    const account = await api(`rs1/accounts/${address}`);
    byId("wallet-balance").textContent = `${account.balance} coin (nonce ${account.nonce})`;
    if (wallet) wallet.nextNonce = account.nonce + 1;
  } catch (error) { byId("wallet-balance").textContent = error.message; }
}

async function refreshTransactions() {
  const { transactions } = await api("rs1/transactions");
  const list = byId("transactions"); list.replaceChildren();
  const pageCount = Math.max(1, Math.ceil(transactions.length / TRANSACTIONS_PER_PAGE));
  transactionPage = Math.min(transactionPage, pageCount);
  const start = (transactionPage - 1) * TRANSACTIONS_PER_PAGE;
  const visibleTransactions = transactions.slice(start, start + TRANSACTIONS_PER_PAGE);
  byId("transactions-page").textContent = `Halaman ${transactionPage} dari ${pageCount} (${transactions.length} transaksi)`;
  byId("transactions-previous").disabled = transactionPage <= 1;
  byId("transactions-next").disabled = transactionPage >= pageCount;
  if (!transactions.length) { const item = document.createElement("li"); item.textContent = "Belum ada transaksi."; list.append(item); return; }
  for (const tx of visibleTransactions) {
    const item = document.createElement("li");
    const sender = knownProfiles.get(tx.sender) ?? `akun ${tx.sender}`;
    const receiver = knownProfiles.get(tx.receiver) ?? `akun ${tx.receiver}`;
    const block = tx.block_index === null ? "" : `, blok ${tx.block_index}`;
    const labels = {
      confirmed: "confirmed",
      pending_confirmation: "menunggu konfirmasi kamu",
      pending_validation: "menunggu validator / blok",
    };
    item.append(document.createTextNode(`${sender} mengirim ${tx.amount} coin ke ${receiver} — status: ${labels[tx.status] ?? tx.status}${block} (nonce ${tx.nonce ?? "?"}) `));
    const addresses = document.createElement("small"); addresses.textContent = `(${tx.sender} → ${tx.receiver})`;
    item.append(addresses);
    if (tx.status === "pending_confirmation" && wallet?.address === tx.sender) {
      const confirmButton = document.createElement("button");
      confirmButton.type = "button";
      confirmButton.textContent = confirmingTransactions.has(tx.tx_id) ? "Memproses konfirmasi…" : "Konfirmasi & teruskan ke validator";
      confirmButton.disabled = confirmingTransactions.has(tx.tx_id);
      confirmButton.addEventListener("click", async () => {
        confirmingTransactions.add(tx.tx_id);
        confirmButton.disabled = true;
        confirmButton.textContent = "Memproses konfirmasi…";
        try {
          if (!wallet || wallet.address !== tx.sender) {
            throw new Error("Wallet aktif bukan pengirim transaksi ini.");
          }
          const message = encoder.encode(`MINILEDGER-TX-CONFIRM-V1|${tx.tx_id}|${wallet.address}`);
          const signature = toHex(new Uint8Array(await crypto.subtle.sign("Ed25519", wallet.privateKey, message)));
          await api("rs1/tx/confirm", { method: "POST", body: { tx_id: tx.tx_id, signature } });
          byId("transfer-status").textContent = "Konfirmasi diterima. Saldo baru berubah setelah validator memasukkan transaksi ke blok.";
          showError("");
        } catch (error) { showError(error.message); }
        finally { confirmingTransactions.delete(tx.tx_id); await refreshDashboard(); }
      });
      item.append(document.createTextNode(" "), confirmButton);
    }
    list.append(item);
  }
}

async function refreshDashboard() {
  try {
    const [health, state, mempool, peers, invariant] = await Promise.all([
      api("rs1/health"), api("rs1/state"), api("rs1/mempool"), api("rs1/peers"), api("rs1/invariant"),
    ]);
    byId("node").textContent = health.node;
    byId("status").textContent = health.status;
    byId("length").textContent = state.length;
    byId("mempool").textContent = mempool.count;
    byId("peers").textContent = peers.connected.length ? peers.connected.join(", ") : "belum ada";
    byId("invariant").textContent = invariant.ok ? `OK (${invariant.total_balance} = ${invariant.total_minted})` : "GAGAL";
    await loadProfiles();
    await Promise.all([refreshAccount(), refreshTransactions()]);
  } catch (error) { byId("status").textContent = "tidak tersedia"; showError(error.message); }
}

async function signTransaction(receiver, amount, nonce) {
  const fields = { amount, nonce, receiver, sender: wallet.address };
  const canonical = JSON.stringify(fields);
  const digest = await crypto.subtle.digest("SHA-256", encoder.encode(canonical));
  const signature = await crypto.subtle.sign("Ed25519", wallet.privateKey, concatBytes(encoder.encode("MINILEDGER-TX-V1|"), encoder.encode(canonical)));
  return { tx_id: toHex(new Uint8Array(digest)), sender: wallet.address, receiver, amount, nonce,
    scheme: "ed25519", public_key: wallet.publicHex, signature: toHex(new Uint8Array(signature)) };
}

byId("create-wallet").addEventListener("click", async () => {
  try {
    if (!crypto.subtle || !window.indexedDB) throw new Error("Wallet otomatis memerlukan WebCrypto dan IndexedDB melalui HTTPS.");
    const pair = await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"]);
    const publicBytes = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
    const privateDer = new Uint8Array(await crypto.subtle.exportKey("pkcs8", pair.privateKey));
    const seedBytes = privateDer.slice(-32);
    const created = await makeWallet(toHex(seedBytes), toHex(publicBytes));
    seedBytes.fill(0);
    privateDer.fill(0);
    await persistWallet(created);
    wallet = created;
    localStorage.setItem(WALLET_ADDRESS_KEY, wallet.address);
    renderWallet();
    showError("Wallet dibuat dan disimpan otomatis di browser ini. Isi nama lalu daftarkan profil.");
  } catch (error) { showError(error.message); }
});

byId("save-profile").addEventListener("click", async () => {
  try {
    if (!wallet) throw new Error("Buat atau pulihkan wallet lebih dulu.");
    const name = byId("display-name").value.trim();
    if (!name || name.length > 80) throw new Error("Nama harus berisi 1–80 karakter.");
    await persistWallet(wallet);
    const profile = await signedProfile(name);
    for (const node of NODES) await api(`${node}/profiles`, { method: "POST", body: profile });
    localStorage.setItem(WALLET_ADDRESS_KEY, wallet.address);
    localStorage.setItem(WALLET_NAME_KEY, name);
    byId("profile-name").textContent = name;
    showError("Profil tersimpan di ketiga node. Akun ledger dibuat otomatis dengan saldo 0.");
    await refreshDashboard();
  } catch (error) { showError(error.message); }
});

byId("wallet-file").addEventListener("change", async (event) => {
  try {
    const [file] = event.target.files; if (!file) return;
    const backup = JSON.parse(await file.text());
    if (backup.scheme !== "ed25519" || !backup.private_seed || !backup.public_key) throw new Error("File wallet tidak dikenali.");
    wallet = await makeWallet(backup.private_seed, backup.public_key);
    if (backup.address && backup.address !== wallet.address) throw new Error("Alamat backup tidak cocok dengan kunci.");
    await persistWallet(wallet);
    localStorage.setItem(WALLET_ADDRESS_KEY, wallet.address);
    renderWallet();
    const profile = await api(`rs1/profiles/${wallet.address}`);
    byId("display-name").value = profile.display_name;
    localStorage.setItem(WALLET_ADDRESS_KEY, wallet.address);
    localStorage.setItem(WALLET_NAME_KEY, profile.display_name);
    renderWallet(); showError("Wallet dipulihkan dan disimpan di browser ini. Kunci privat tidak dapat diekspor dari penyimpanan.");
    await refreshDashboard();
  } catch (error) { showError(error.message); } finally { event.target.value = ""; }
});

byId("fund-wallet").addEventListener("click", async () => {
  try {
    if (!wallet) throw new Error("Pulihkan wallet lebih dulu untuk menggunakan fitur ini.");
    const token = byId("operator-token").value;
    if (!token) throw new Error("Token operator diperlukan untuk membuat saldo demo.");
    const amount = Number(byId("fund-amount").value);
    if (!Number.isSafeInteger(amount) || amount <= 0) throw new Error("Jumlah harus bilangan bulat positif.");
    for (const node of NODES) await api(`${node}/accounts/${wallet.address}/fund`, { method: "POST", body: { amount }, operatorToken: token });
    byId("operator-token").value = ""; showError(`Saldo demo ${amount} coin ditambahkan ke wallet di ketiga node.`);
    await refreshDashboard();
  } catch (error) { byId("operator-token").value = ""; showError(error.message); }
});

byId("send-transfer").addEventListener("click", async () => {
  const button = byId("send-transfer");
  if (button.disabled) return;
  button.disabled = true;
  try {
    if (!wallet) throw new Error("Pulihkan wallet lebih dulu untuk menandatangani transaksi.");
    const receiver = byId("recipient").value;
    if (!receiver) throw new Error("Pilih profil penerima yang terdaftar.");
    const amount = Number(byId("transfer-amount").value);
    if (!Number.isSafeInteger(amount) || amount <= 0) throw new Error("Jumlah harus bilangan bulat positif.");
    const account = await api(`rs1/accounts/${wallet.address}`);
    const tx = await signTransaction(receiver, amount, account.nonce + 1);
    byId("signed-transaction").textContent = JSON.stringify(tx, null, 2);
    await api("rs1/tx/stage", { method: "POST", body: tx });
    byId("transfer-status").textContent = "Transaksi tersimpan sebagai pending. Saldo belum berubah; buka riwayat lalu tekan tombol konfirmasi untuk meneruskannya ke validator.";
    showError(""); await refreshDashboard();
  } catch (error) { showError(error.message); }
  finally { button.disabled = !wallet; }
});

byId("transactions-previous").addEventListener("click", async () => {
  if (transactionPage > 1) { transactionPage -= 1; await refreshTransactions(); }
});
byId("transactions-next").addEventListener("click", async () => {
  transactionPage += 1; await refreshTransactions();
});

byId("refresh").addEventListener("click", () => { showError(""); refreshDashboard(); });
if (localStorage.getItem(WALLET_ADDRESS_KEY)) {
  byId("display-name").value = localStorage.getItem(WALLET_NAME_KEY) ?? "";
}
async function startApp() {
  const address = localStorage.getItem(WALLET_ADDRESS_KEY);
  if (address && window.indexedDB) {
    try {
      const saved = await loadWallet(address);
      if (saved?.privateKey && saved.publicHex) {
        wallet = await validateSavedWallet(saved, address);
        showError("Wallet dimuat otomatis dari penyimpanan browser.");
      } else if (address) {
        showError("Profil masih tersimpan, tetapi kunci wallet tidak ditemukan di browser ini. Pulihkan dari file backup lama jika tersedia.");
      }
    } catch (error) { showError(`Wallet tersimpan tidak bisa dibuka: ${error.message}`); }
  }
  renderWallet();
  await refreshDashboard();
}
startApp();
window.setInterval(refreshDashboard, 10_000);
