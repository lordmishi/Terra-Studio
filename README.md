# Terra Studio

Aplikasi desktop Windows (Rust) untuk kreator YouTube dokumenter: perencanaan topik & kalender, penulisan naskah berfase, voice over lokal ([VoiceStudio](src/voicestudio.rs)) maupun ElevenLabs, integrasi [Google Flow](src/flow.rs), ekspor timeline ke Adobe Premiere Pro (FCP 7 XML), serta analitik YouTube Studio.

> **Catatan:** Semua screenshot di bawah menggunakan **data sampel sintetis** (*Prehistory Sample Channel*) dan tidak menyertakan data channel atau kunci API pribadi apa pun.

## Tampilan Aplikasi (v7.1.0)

### Fitur Terbaru (v7.0 – v7.1)
- **Fix Voice Terpotong di Tengah Paragraf:** Penggabungan chunk MP3 kini membersihkan header ID3v2/ID3v1 serta frame metadata Xing/Info/VBRI di semua engine TTS, ukuran chunk Gemini TTS diturunkan ke 900 karakter, dilengkapi deteksi otomatis + *auto-retry* jika chunk terpotong, serta `silenceremove` yang lebih aman (`-48dB` + `stop_silence=0.35s`).
- **Pronunciation Dictionary (Settings → Voice over):** Kamus pelafalan (`Term = Phonetic`) otomatis sebelum teks dikirim ke ElevenLabs, Gemini TTS, maupun VoiceStudio tanpa mengubah naskah atau subtitle.
- **Patch Audio per Kalimat / Paragraf:** Re-voice satu kalimat/paragraf bermasalah lalu sambung otomatis ke file act via FFmpeg tanpa mengulang 1 act penuh.
- **ElevenLabs SFX Generator & Sound Library Preview:** Generate efek suara langsung ke folder `Sound library` dan dengarkan preview langsung di tab Editing.
- **Direct YouTube Draft Upload:** Upload video `.mp4`/`.mov` langsung sebagai *Private/Unlisted Draft* lengkap dengan judul, deskripsi, tags, thumbnail, dan subtitle `.srt`.
- **Backup & Restore Lengkap:** Ekspor/impor profil, data Studio, kalender, hasil AI, serta kamus pelafalan dan preferensi voice (tanpa mengekspor API key rahasia).

### Pembaruan 19 Desember 2026 (setelah v7.1.0)
- **Antigravity CLI (Settings → AI connection):** Menjalankan AI lewat `agy` di PC dengan login Google / Antigravity, tanpa API key. Klik **Load agy models** untuk memilih **Flagship model** (naskah, outline, script check, infografis) dan **Fast model** (judul, prompt gambar, media sosial). Claude CLI dan Gemini CLI juga tersedia.
- **Visual Bible (Edit & Timeline):** Kunci sampai 3 acuan visual per video (Main Creature, Co-Subject / Scale, Habitat / Biome) supaya hewan dan habitat konsisten di setiap shot. **Save to Channel Bank** menyimpannya untuk dipakai lagi di video lain.
- **Thumbnail A/B Lab (langkah Thumbnail):** Pratinjau ukuran ponsel (168px) dan desktop dalam mode terang/gelap, **AI CTR Critic**, serta **Save all 3 for Test & Compare** ke `06 Thumbnail`.
- **Flow batch (V1 Shot Coverage):** **Send Missing to Flow** mengirim prompt semua shot yang masih kosong (maksimal 80 sekali kirim) ke Google Flow, dan **Animate Hook** mengirim prompt video untuk gambar di 60 detik pertama.
- **Audit tempo hook:** Shot di 60 detik pertama yang lebih dari 6 detik dan masih berupa gambar diam atau kosong ditandai **Slow Hook**.
- **Publikasi otomatis ke Instagram:** Saat menerbitkan Photo Card ke Facebook dengan **Publish Now**, kartu yang sama bisa ikut terbit di akun Instagram Business yang tertaut ke Page.
- **Burn-in captions:** Rough Cut MP4 bisa memuat subtitle langsung di gambar, untuk seluruh video atau hanya hook 60 detik pertama.
- **KIE.ai dihapus:** Animasi shot dan klip video kini lewat Google Flow. Pengaturan lama yang masih memilih KIE.ai otomatis kembali ke pilihan yang tersedia.

### Dashboard (Light & Dark Look)
KPI ringkas, grafik views harian/bulanan dengan filter `7 days`, `30 days`, `90 days`, `12 months`, `All time`, pemantauan CTR setelah rilis, serta status produksi.

| Light look | Dark look |
|---|---|
| ![Dashboard Light](assets/screenshots/dashboard-light.png) | ![Dashboard Dark](assets/screenshots/dashboard-dark.png) |

### Make video (Alur 4 Fase)
Alur produksi terbagi ke 4 fase (`Plan & Hook`, `Script & Check`, `Audio & Visuals`, `SEO & Upload`) dengan `Audio & Edit pack` per-act serta tombol kontrol `Stop after this act`.

![Make Video 4-Phase Workflow](assets/screenshots/make-video.png)

### Editing & Premiere Timeline
Ringkasan kesiapan Premiere (`Narration A1`, `Video clips V1`, `Infographics V2`, `Sound library A2-A4`), timeline multi-track lengkap, dan ekspor langsung ke `edit-guide.xml`.

![Editing & Premiere Timeline](assets/screenshots/editing-timeline.png)

### Analytics & Learn
Menggabungkan laporan performa & simulasi pendapatan dengan Report Cards retensi penonton serta daftar periksa Shorts, lengkap dengan filter `7 days`, `30 days`, `90 days`, dan `All time`.

![Analytics & Learn](assets/screenshots/analytics-30d.png)

## Cara kerja

- `TerraStudio.exe` menjalankan server lokal di `127.0.0.1` (port 47815 sampai 47818) dan membuka tampilan di jendela WebView2 (atau fallback browser).
- Tampilan HTML/CSS/JS berada di `assets/` dan ditanam langsung ke dalam biner saat build.
- Pengaturan terenkripsi, data Studio, kalender, dan hasil AI terakhir tersimpan lokal di `%APPDATA%\TerraStudio` (tidak termasuk dalam repositori).
- Mendukung AI lewat Antigravity CLI, Claude CLI, Gemini CLI, Gemini API, Claude API, atau mode copy-paste ke claude.ai.
- Gambar thumbnail dibuat dengan Google Flow atau Gemini, dan klip video dengan Google Flow.
- Voice over lewat VoiceStudio (lokal, gratis), Gemini TTS, atau ElevenLabs.

## Build

```sh
# di Windows
cargo test --locked
cargo build --release --locked
```

Hasil biner rilis ada di `target/release/TerraStudio.exe` dan `target/release/TerraMCP.exe`.

## Panduan pengguna

Lihat [READ-ME-FIRST.txt](READ-ME-FIRST.txt).
