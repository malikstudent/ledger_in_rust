# Ledger in Rust

Node ledger sederhana yang ditulis dengan Rust. Axum menyediakan HTTP API, PostgreSQL menyimpan state, dan koneksi TCP khusus dipakai untuk komunikasi antarnode.

## Yang sudah ada

- HTTP JSON API untuk health/readiness, akun, transaksi, mempool, chain, dan state.
- Transaksi Ed25519 dan secp256k1 dengan verifikasi tanda tangan.
- Mempool dan eksekusi transaksi ke PostgreSQL.
- Blok PoA dengan giliran validator, penyimpanan chain, dan sinkronisasi antarnode.
- Migrasi database melalui SQLx.
- Docker Compose lokal untuk tiga node dan tiga database.
- UI statis HTML/JavaScript untuk status node, chain, peer, mempool, dan invarian.

Wallet UI bersifat non-custodial: private `CryptoKey` disimpan otomatis di IndexedDB browser sebagai kunci non-exportable. API hanya menerima alamat, kunci publik, dan tanda tangan; tidak ada endpoint atau kolom database untuk private key. Refresh pada browser/perangkat yang sama mempertahankan akses wallet. Menghapus data situs atau kehilangan perangkat akan menghilangkan akses wallet baru ini; pemulihan lintas perangkat belum tersedia.

Ini masih fondasi/demo ledger. Endpoint operator sudah memakai bearer token, ukuran body dan laju request dibatasi, dan ada skrip backup database. TLS, tata kelola validator, pemantauan, dan prosedur pemulihan yang sudah diuji tetap diperlukan sebelum layanan publik.

## Cara kerja Axum di project ini

Axum menerima koneksi HTTP dan mencocokkan method serta path dengan route yang didaftarkan di `src/api.rs`. Contohnya, `POST /tx/submit` memilih handler `submit`, sementara Axum mengubah JSON request menjadi `SignedTx` melalui extractor `Json`.

`Router` menyimpan `Arc<Node>` sebagai shared state. Extractor `State` memberikan akses ke node pada handler tanpa membuat koneksi database atau node baru untuk setiap request. Handler lalu menjalankan logika aplikasi yang sudah ada—misalnya validasi dan admission transaksi—dan mengembalikan status HTTP beserta JSON.

Urutan sederhananya:

1. `main.rs` membaca konfigurasi, menghubungkan PostgreSQL, menjalankan migrasi, dan memuat state node.
2. Node menyalakan listener TCP P2P untuk peer.
3. Axum menerima HTTP di listener yang berbeda dan meneruskan request ke route.
4. Handler memakai `Node`/`Ledger`, lalu Axum menserialisasi response.

Jadi Axum adalah lapisan HTTP. Ia tidak menggantikan konsensus, database, atau protokol P2P.

## Menjalankan lokal

Perlu Rust toolchain dan Docker Compose. Untuk menjalankan cluster demo:

```sh
docker compose -f docker-compose.p8.yml up --build
```

Stack Compose memetakan API node ke `localhost:8301`, `localhost:8302`, dan `localhost:8303`. Contoh cek:

```sh
curl http://localhost:8301/health
curl http://localhost:8301/ready
curl http://localhost:8301/chain
curl http://localhost:8080/
```

UI di port `8080` dilayani Nginx dan meneruskan request `/api/*` ke API rs1. Tidak ada framework frontend atau CSS tambahan.

Untuk menjalankan tes integrasi, PostgreSQL harus tersedia dan `TEST_DATABASE_URL` harus mengarah ke database tes yang boleh dikosongkan oleh suite:

```sh
TEST_DATABASE_URL=postgresql://ledger:ledger@localhost:5432/ledger cargo test
```

Suite mengosongkan tabel database tes dan juga mengakses database `ledger_test_rs_n1` dan `ledger_test_rs_n2` pada server yang sama. Arahkan variabel itu hanya ke PostgreSQL khusus tes, jangan ke database staging atau produksi.

Demo end-to-end P10 memakai tiga node, tiga database, dan wallet Python di proyek `mini-ledger`. Skrip mereset volume hanya pada project Compose yang dipilih; default-nya `ledger-p10-demo` dan port API `8401`–`8403`:

```sh
scripts/demo_p10.sh /path/ke/mini-ledger
```

Untuk memilih identitas project dan port lain, isi `LEDGER_COMPOSE_PROJECT`, `RS1_HTTP_PORT`, `RS2_HTTP_PORT`, dan `RS3_HTTP_PORT` sebelum menjalankan skrip. Jangan memilih nama project Compose yang sedang dipakai layanan lain.

## Endpoint HTTP

| Method | Path | Fungsi |
| --- | --- | --- |
| GET | `/health` | Proses HTTP hidup |
| GET | `/ready` | Memastikan PostgreSQL bisa dijangkau |
| GET | `/mempool` | Daftar ID transaksi tertunda |
| GET | `/peers` | Peer yang sedang tersambung |
| GET | `/chain` | Chain lokal dan hasil validasi |
| GET | `/state` | Panjang chain, tip, dan digest state |
| GET | `/invariant` | Membandingkan saldo total dengan total minted |
| POST | `/accounts` | Membuat akun dengan saldo awal |
| GET | `/accounts/:id` | Membaca saldo dan nonce akun |
| POST | `/accounts/:id/fund` | Menambah saldo demo akun yang sudah ada |
| GET, POST | `/profiles` | Membaca daftar profil; mendaftarkan atau mengganti nama dengan bukti tanda tangan wallet |
| GET | `/profiles/:address` | Membaca profil dan saldo akun |
| GET | `/transactions` | Riwayat transaksi terkonfirmasi dan yang masih menunggu |
| POST | `/tx/submit` | Memvalidasi dan memasukkan transaksi bertanda tangan ke antrean validator |
| POST | `/tx/stage` | Menahan transaksi dari UI sebelum konfirmasi pengguna |
| POST | `/tx/confirm` | Meneruskan transaksi tertahan setelah tanda tangan konfirmasi wallet pengirim diverifikasi |
| POST | `/tx/process` | Memicu pemrosesan manual untuk operasi dan pengujian |

`POST /profiles` membuat akun baru bersaldo nol dan menyimpan nama setelah memverifikasi tanda tangan wallet. Profil disimpan per node. Migrasi menyediakan akun penerima demo `Template user` dengan saldo nol. UI memakai `/tx/stage` untuk menyimpan transaksi bertanda tangan sebagai pending sampai pengguna menekan konfirmasi. Request `POST /tx/confirm` harus berisi `tx_id` dan `signature`; wallet menandatangani pesan `MINILEDGER-TX-CONFIRM-V1|<tx_id>|<sender>`. Server mengambil transaksi dari database dan memverifikasi tanda tangan terhadap kunci publik transaksi serta alamat pengirimnya. Karena itu mengetahui `tx_id` saja tidak cukup untuk meneruskan transaksi. Sebelum konfirmasi sah, transaksi tidak disebarkan atau diproses dan saldo tidak berubah. Setelah dikonfirmasi, validator memasukkannya ke blok; perubahan saldo dan penyimpanan blok dilakukan dalam satu transaksi database. `confirmed` hanya dipakai untuk transaksi yang sudah tercatat dalam blok. Klien lain yang memakai `/tx/submit` langsung memasukkan transaksi signed ke antrean validator.

`POST /accounts`, `POST /accounts/:id/fund`, dan `POST /tx/process` memerlukan header `Authorization: Bearer $OPERATOR_TOKEN`; tanpa token valid endpoint tersebut mengembalikan `401`. UI normal hanya menggunakan token untuk menambah saldo demo; tombol proses validator manual sudah dihapus.

## Konfigurasi node

| Variabel | Default | Keterangan |
| --- | --- | --- |
| `NODE_ID` | `local` | ID node |
| `DATABASE_URL` | wajib | URL PostgreSQL |
| `OPERATOR_TOKEN` | wajib | Bearer token untuk endpoint operator |
| `RATE_LIMIT_PER_MINUTE` | `120` | Batas request per alamat IP per node per jendela 60 detik |
| — | `1 MiB` | Batas maksimum JSON body |
| `HTTP_ADDR` | `0.0.0.0:8000` | Alamat bind HTTP; jika tidak diisi, `HTTP_PORT` dipakai |
| `HTTP_PORT` | `8000` | Port HTTP kompatibel dengan Compose |
| `P2P_ADDR` | `0.0.0.0:6000` | Alamat bind P2P; jika tidak diisi, `P2P_PORT` dipakai |
| `P2P_PORT` | `6000` | Port P2P kompatibel dengan Compose |
| `DB_MAX_CONNECTIONS` | `10` | Maksimum koneksi PostgreSQL per node |
| `BLOCK_SIZE` | `5` | Batas maksimum transaksi yang dikumpulkan ke satu blok; blok dapat berisi lebih sedikit transaksi |
| `VALIDATORS` | ID node sendiri | ID validator dipisahkan koma dengan urutan tetap |
| `PEERS` | kosong | Alamat P2P peer dipisahkan koma, misalnya `rs2:6000,rs3:6000` |

Server HTTP berhenti dengan graceful shutdown saat menerima Ctrl+C atau SIGTERM. Container produksi umumnya mengirim SIGTERM saat deployment dihentikan.

## GitHub Actions: variables dan secrets

Frontend HTML/JavaScript diterbitkan sebagai static assets ke Cloudflare Worker `spring-frog-618d` (`workers.dev`). Tiga node dan PostgreSQL berjalan di devsec; GitHub Actions menghubungi devsec melalui Tailscale dan SSH sebagai user `ledger_rust`. Buat GitHub **Environment** bernama `devsec`, lalu taruh credential deploy di **Environment secrets** dan nilai publik di **Environment variables**.

| Environment secret | Isi |
| --- | --- |
| `OPERATOR_TOKEN` | Token acak untuk genesis dan operasi validator staging. Buat dengan `openssl rand -hex 32`. |
| `DATABASE_URL_RS1`, `DATABASE_URL_RS2`, `DATABASE_URL_RS3` | URL database lengkap dengan password unik per node. Host Compose yang benar adalah `pg1`, `pg2`, dan `pg3`; workflow mengambil password dari URL. |
| `TS_OAUTH_CLIENT_ID`, `TS_OAUTH_SECRET` | OAuth credential Tailscale untuk menghubungkan runner GitHub sementara ke tailnet. |
| `DEVSEC_SSH_KEY` | Private SSH key untuk user deploy `ledger_rust`. |
| `CLOUDFLARE_API_TOKEN` | API token dengan izin Workers Scripts → Edit (Workers Editor) untuk Worker yang sudah ada. |
| `CLOUDFLARE_ACCOUNT_ID` | Account ID Cloudflare pemilik Worker. |

`GITHUB_TOKEN` **tidak perlu dibuat manual**. Workflow membangun image di runner GitHub lalu mengirimkannya langsung ke devsec melalui SSH di Tailscale, jadi deploy backend tidak memerlukan GHCR.

Secret `CF_ACCESS_CLIENT_ID` dan `CF_ACCESS_CLIENT_SECRET` tidak dipakai oleh rancangan ini; keduanya hanya untuk policy Cloudflare Access. Akses SSH deploy memakai Tailscale. Publikasi Worker memakai `CLOUDFLARE_API_TOKEN` dan `CLOUDFLARE_ACCOUNT_ID`, credential Cloudflare yang berbeda.

### Membuat secrets dan menghubungkan layanan

1. Buat tiga password berbeda, misalnya dengan menjalankan `openssl rand -hex 24` tiga kali, lalu simpan URL lengkap ke `DATABASE_URL_RS1`, `DATABASE_URL_RS2`, dan `DATABASE_URL_RS3`. Contoh bentuk URL pertama: `postgresql://ledger:<password-rs1>@pg1:5432/ledger`; untuk node lainnya gunakan host `pg2` dan `pg3`. Workflow mengambil password dari URL, jadi tidak perlu secret password duplikat. Nama host tersebut hanya berlaku di jaringan Compose devsec.
2. Di Tailscale Admin Console, buat OAuth client berizin membuat auth keys. Izinkan tag `tag:ci` untuk client itu dan buat ACL agar `tag:ci` dapat SSH ke devsec. Simpan ID dan secret ke `TS_OAUTH_CLIENT_ID` serta `TS_OAUTH_SECRET`. Workflow membuat koneksi tailnet sementara; SSH ke devsec tidak lewat Cloudflare Access.
3. Buat key deploy: `ssh-keygen -t ed25519 -C ledger-rust-github-deploy -N '' -f ledger_rust_deploy_key`. Pasang public key di `/home/ledger_rust/.ssh/authorized_keys` dan seluruh private key ke `DEVSEC_SSH_KEY`. Key tanpa passphrase dipakai oleh job non-interaktif.
4. Buat akun server sekali melalui [bootstrap_devsec_ledger_rust.sh](/home/iknowhoami/Project/ledger_in_rust/scripts/bootstrap_devsec_ledger_rust.sh). Skrip menyiapkan user dan group `ledger_rust`, key SSH, serta Docker rootless tanpa menambahkannya ke group `sudo` atau `docker`. File bootstrap dan public key sudah disalin ke devsec; jalankan `sudo bash /tmp/bootstrap_devsec_ledger_rust.sh /tmp/ledger_rust_deploy_key.pub` dari SSH devsec.
5. Buat atau pilih Worker static assets di Cloudflare. Nama pada screenshot adalah `spring-frog-618d`; simpan nama Worker persis itu di variable `CLOUDFLARE_PAGES_PROJECT` (nama variable lama yang workflow masih gunakan). Buat API token dengan izin Workers Scripts Edit dan simpan beserta Account ID. Workflow mengirim HTML/JavaScript dengan `wrangler deploy --assets` ke Worker tersebut.
6. Pada Cloudflare Tunnel yang sudah aktif, buat Published application route hostname API menuju `http://localhost:18091` di devsec. Simpan origin website Worker (`https://spring-frog-618d.almalikakbaradly.workers.dev`) di `LEDGER_WEB_ORIGIN` dan HTTPS origin API tunnel di `LEDGER_API_BASE_URL`.

UI meminta `OPERATOR_TOKEN` hanya saat menambah saldo demo. Jangan bagikan token itu kepada penguji publik. Secret runtime hanya disimpan di GitHub; workflow mengirimkannya lewat SSH lalu menulis file `.env` terbatas di home user deploy untuk Compose.

Workflow di `.github/workflows/ci-cd.yml` menjalankan tes pada pull request. Push ke `develop` membangun image backend, mengirim dan menjalankannya di devsec melalui SSH di Tailscale, lalu mengunggah file statis ke Cloudflare Worker melalui Wrangler. `workflow_dispatch` melakukan urutan deploy yang sama.

Simpan nilai publik berikut sebagai GitHub Environment variables:

| Variable | Isi |
| --- | --- |
| `DEVSEC_TAILSCALE_HOST` | Tailscale IP devsec yang saat ini dipakai alias `sshdev`: `100.66.213.28`. |
| `LEDGER_WEB_ORIGIN` | Origin website Worker, tanpa slash akhir. |
| `LEDGER_API_BASE_URL` | HTTPS origin hostname API Cloudflare Tunnel, tanpa slash akhir. |
| `CLOUDFLARE_PAGES_PROJECT` | Nama Worker static assets (variable ini masih dipakai workflow). |

Untuk demo lokal, `docker-compose.p8.yml` tetap memakai kredensial lokal. Jangan gunakan nilai demo tersebut di server publik.

## Jika ingin dipublikasikan ke internet

Kode dapat dibangun sebagai image Docker, tetapi “bisa di-deploy” belum berarti aman atau siap sebagai layanan publik. Endpoint genesis dan pemrosesan operator sudah memerlukan token; endpoint baca dan submit transaksi tetap dapat dijangkau oleh klien yang dapat mengakses API. Tetapkan kebijakan akses, suplai saldo awal, dan operasi validator sebelum membuka node ke internet.

Sebelum membuka layanan ke publik, pekerjaan minimum yang masih perlu dilakukan:

1. Tentukan model produk dan ancaman: apakah ini jaringan demo, testnet, atau memegang nilai nyata.
2. Tentukan kebijakan endpoint genesis/mint dan operasi admin. Token operator, rate limit, dan batas body sudah ada; sebelum publikasi tetap perlu meninjau otorisasi, distribusi token, dan perlindungan trafik.
3. Tempatkan TLS dan reverse proxy/load balancer di depan Axum; buka hanya port yang dibutuhkan. P2P sebaiknya tidak diekspos tanpa aturan jaringan dan identitas peer yang jelas.
4. Ganti kredensial demo, simpan rahasia di secret manager, batasi akses PostgreSQL, dan siapkan backup serta uji pemulihan.
5. Jalankan tes integrasi/cluster, pemeriksaan keamanan, logging/metrics, alert, dan prosedur rollback di staging.
6. Rilis bertahap dengan backup dan cara kembali ke versi sebelumnya.

Kalau ada fitur yang belum selesai atau hasilnya belum sesuai, deployment bisa dihentikan atau dibatasi: gunakan staging/private access, batasi jumlah pengguna, tampilkan bahwa layanan masih beta, lalu rollback jika ada masalah. Hindari memproses nilai nyata sebelum perilaku ledger, konsensus, keamanan, dan pemulihan data sudah diverifikasi. Data yang sudah ditulis oleh versi baru mungkin tidak selalu bisa dibaca versi lama, jadi migrasi database perlu diuji sebelum rollback.

Compose yang disediakan adalah cluster demo lokal, bukan konfigurasi produksi: ia memakai kredensial sederhana dan port API yang hanya dipetakan ke loopback.

## Backup dan pemulihan database demo

Jalankan backup sebelum perubahan atau pemeliharaan:

```sh
scripts/backup_databases.sh
```

Skrip menghentikan tiga node secara graceful, membuat dump PostgreSQL format custom untuk tiap node di `backups/<timestamp>/`, lalu menyalakan node kembali. Simpan salinan backup di lokasi terpisah dari host aplikasi.

Untuk pemulihan, hentikan node, lalu pulihkan dump ke database node yang sesuai. Contoh untuk `pg1`:

```sh
docker compose -f docker-compose.p8.yml stop rs1 rs2 rs3
cat backups/<timestamp>/pg1.dump | docker compose -f docker-compose.p8.yml exec -T pg1 pg_restore -U ledger -d ledger --clean --if-exists --no-owner
```

Ulangi untuk `pg2` dan `pg3`, lalu jalankan `docker compose -f docker-compose.p8.yml start rs1 rs2 rs3`. `--clean` menghapus objek yang dipulihkan sebelum dibuat ulang, jadi pastikan target database yang dipilih memang database pemulihan. Uji restore secara berkala pada lingkungan terpisah.
