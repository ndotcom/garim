### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = Baru-baru ini saya pergi kencan buta dengan seseorang yang istimewa—seseorang yang sungguh saya harapkan bisa menjalin hubungan baik dengan saya. Belum lama ini, ia bercerita bahwa memakai masker selama tujuh jam kelas video setiap hari benar-benar membuat kulitnya menderita.
about-readme-2 = Saya terus memikirkan apa yang bisa saya lakukan untuk membantu. Karena menulis kode hampir satu-satunya hal yang saya kuasai, saya memutuskan untuk membuatnya sendiri. Saya pikir mungkin akan sedikit lebih mudah jika Anda tampak memakai masker di layar tanpa harus benar-benar memakainya.
about-readme-3 = Karena mungkin ada orang lain yang menghadapi masalah yang sama, saya memutuskan untuk menggratiskannya bagi semua orang. Sebagai ganti membayar, jika alat ini sedikit saja membantu Anda, luangkan waktu sejenak untuk mendoakan kami. Selamat menggunakan!

# draft (A4-6): not yet confirmed by the maintainer
about-author = Dibuat oleh
# draft (U4a): not yet confirmed by the maintainer
about-name-label = Nama
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = Nama panggilan
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = Saya membuat situs web dan aplikasi serta memberikan jasa konsultasi. Permintaan pengembangan selalu diterima dengan senang hati.
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = Situs web
# draft (A4-6): not yet confirmed by the maintainer
about-email = Email
# draft (A4-6): not yet confirmed by the maintainer
about-version = Versi

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = Periksa sekarang
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = Menekan tombol ini akan menanyakan sekali kepada GitHub apakah ada versi yang lebih baru. GitHub dan otoritas sertifikat GitHub dapat melihat alamat IP komputer ini, dan server DNS jaringan dapat melihat situs mana yang ditanyakan.
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = Garim menanyakan kepada GitHub sekitar sekali sehari apakah ada versi yang lebih baru. GitHub dan otoritas sertifikat GitHub dapat melihat alamat IP komputer ini, dan server DNS jaringan dapat melihat situs mana yang ditanyakan. Anda dapat menonaktifkannya di Pengaturan.
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = Salinan Garim ini tidak memeriksa dengan sendirinya.
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = Salinan Garim ini tidak dapat memperbarui dirinya sendiri. Keluar dari Garim, buka image disk Garim yang Anda unduh, seret Garim dari sana ke folder Aplikasi (gantikan yang sudah ada di sana), lalu buka dari folder itu.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = Memeriksa pembaruan…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = Anda menggunakan versi terbaru
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = Versi baru tersedia: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = Gagal memeriksa
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = Versi Garim ini terlalu usang untuk membaca detail pembaruan. Lihat halaman rilis.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = Halaman rilis
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = Garim menyimpan log tentang apa yang dilakukannya, lengkap dengan waktunya dan tanpa gambar. Jika Anda melaporkan masalah, file di folder ini akan membantu.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = Buka folder log

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = Instal sekarang
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = Versi baru tersedia: { $version }. Garim tidak dapat menginstalnya di Mac ini.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = Versi baru tersedia: { $version }. Versi ini dapat diinstal setelah Garim Camera diaktifkan.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = Versi baru tersedia: { $version }. Garim tidak dapat diubah di tempat Garim berada.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = Versi baru tersedia: { $version }. Salinan Garim ini tidak dapat menginstal versi baru.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = Versi baru tersedia: { $version }. Tekan “Instal sekarang” untuk mengunduh dan menginstalnya.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = Mengunduh versi baru: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = Versi baru sudah diunduh: { $version }. Saat jendela Garim ditutup dan tidak ada aplikasi yang menggunakan kamera, Garim akan mencoba menginstalnya.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = Versi baru sudah diunduh: { $version }. Tekan “Instal sekarang” untuk menginstalnya.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = Versi baru sudah diunduh: { $version }. Tekan “Instal sekarang” untuk menginstalnya. Jika tidak, saat jendela Garim dibuka berikutnya dan tidak ada aplikasi yang menggunakan Garim Camera, Garim akan memberi tahu Anda lalu mencoba menginstalnya.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = Versi baru sudah diunduh: { $version }. Versi ini tidak dapat diinstal selama ada aplikasi yang menggunakan kamera.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = Menginstal: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = Gagal menginstal: { $version }. Saat Garim dimulai ulang, Garim akan mencoba lagi.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = Gagal menginstal: { $version }. Setelah Garim dimulai ulang, versi ini dapat diinstal lagi.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = Gagal menginstal: { $version }. Silakan unduh dari halaman rilis.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = Gagal mengunduh versi baru: { $version }. Garim akan mencoba lagi nanti.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = Gagal mengunduh versi baru: { $version }. Tekan “Instal sekarang” untuk mencoba lagi.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = Gagal mengunduh versi baru: { $version }. Silakan unduh dari halaman rilis.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = Meninggalkan layar ini akan menghentikan penginstalan.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = Garim sedang memulai program instalasi. Windows akan meminta persetujuan Anda.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = Ada aplikasi yang menggunakan Garim Camera, jadi Garim tetap terbuka dan program instalasi akan berhenti tanpa menginstal.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = Ada aplikasi yang menggunakan Garim Camera. Tutup aplikasi itu, lalu instal.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = Pembaruan gagal diinstal. Keluar dari Garim dan jalankan program instalasi dari halaman rilis; jika ada aplikasi yang menggunakan Garim Camera, tutup aplikasi itu terlebih dahulu.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = Pembaruan tidak jadi diinstal.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = Garim telah diperbarui ke { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = Pembaruan gagal diinstal karena tadi ada aplikasi yang sedang menggunakan Garim Camera.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = Pembaruan tidak selesai. Jalankan program instalasi dari halaman rilis.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = Pembaruan tidak selesai.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = { $version } akan diinstal sebentar lagi.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = Lewati
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Silakan instal Garim lagi
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = Pembaruan gagal diselesaikan. Silakan unduh Garim dari halaman rilis dan instal lagi. Garim akan keluar saat jendela ini ditutup.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = Pembaruan terputus
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = Garim mungkin masih ada di tempatnya, mungkin juga tidak. Jika Garim tidak mau berjalan, silakan unduh dari halaman rilis dan instal lagi. Garim akan keluar saat jendela ini ditutup.

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Lisensi sumber terbuka
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = Garim dirilis di bawah GNU General Public License, versi 3 atau yang lebih baru, dan tidak disertai jaminan apa pun. Bagian-bagian yang disertakannya tetap memakai lisensinya sendiri.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garim adalah perangkat lunak bebas: Anda boleh membagikan dan mengubahnya menurut GNU General Public License, versi 3 atau versi mana pun yang lebih baru. Garim tidak disertai jaminan apa pun.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = Bagian-bagian yang tercantum di bawah ini tetap memakai lisensinya sendiri. Teks lisensi Garim sendiri disertakan bersama Garim; GNU General Public License juga dapat dibaca di { $address }.
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = Baca GPL selengkapnya
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = Yang disertakan dalam Garim
# A name.
licences-yunet = YuNet
# A name.
licences-face-landmarks = MediaPipe Face Landmarker
# A name.
licences-selfie-landscape = MediaPipe Selfie Segmenter (landscape)
# A name.
licences-selfie-multiclass = MediaPipe Selfie Multiclass
# A name.
licences-onnx-runtime = ONNX Runtime
# A licence line in words; keep the identifier as it is.
# draft (licences screen): not yet confirmed by the maintainer
licences-onnx-runtime-licence = MIT, dengan pemberitahuan dari bagian-bagian yang disertakannya
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC; MIT untuk ikon dari Feather
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 atau MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = Gambar latar bawaan
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = Dibuat dengan generator gambar OpenAI; GPL-3.0-or-later, sejauh gambar tersebut tunduk pada hak cipta
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Domain publik
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = Pustaka Rust yang digunakan untuk membangun Garim
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Lisensinya masing-masing

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License
