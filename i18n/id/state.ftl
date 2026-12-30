### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = Menutupi wajah
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = Menutupi wajah · { $app }
state-badge-resting = Siaga
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = Menampilkan pratinjau
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = Mematikan kamera
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = Gagal melepaskan kamera
state-badge-setup-needed = Perlu penyiapan
state-badge-normal-camera = Menggunakan kamera biasa
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Menggunakan kamera biasa · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Mencari wajah
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Mencari wajah · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = Terhenti
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = Menyiapkan
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = Menyiapkan · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = Tidak ada orang
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = Tidak ada orang · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = Tidak dapat menutupi
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = Gambar dari aplikasi lain
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = Tidak terhubung
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = Periksa kamera
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = Tidak ada kamera
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = Periksa kamera
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = Wajah tidak ditutupi
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = Wajah tidak ditutupi · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = Wajah Anda tampil tanpa ditutupi di { $app }
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = Wajah tidak ditemukan, jadi gambar sedang diburamkan
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = Wajah tidak ditemukan. Gambar tetap diburamkan selama Garim belum dapat memastikan ikonnya ada di baki sistem
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = Wajah tidak ditemukan, jadi gambar hitam sedang dikirim
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = Wajah tidak ditemukan, jadi gambar terakhir sedang dikirim sebagai gambar beku
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = Wajah tidak ditemukan, jadi gambar sedang dikirim apa adanya
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = Masker tidak dapat diberikan saat ini, jadi gambar terakhir sedang dikirim sebagai gambar beku
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = Wajah belum diberi masker, jadi wajah itu sedang diburamkan
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = Efek “Masker” tidak dapat digunakan, jadi wajah sedang diburamkan
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = Ada wajah yang saat ini tidak diberi masker, jadi wajah itu terlihat
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = Efek wajah diatur ke “Nonaktif”, tetapi itu tidak berlaku selama Garim belum dapat memastikan ikonnya ada di baki sistem
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = Latar belakang sedang disiapkan, jadi seluruh gambar sedang diburamkan
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = Latar belakang sedang disiapkan, jadi hanya gambar latar belakang yang sedang dikirim
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = Latar belakang sedang disiapkan, jadi hanya gambar satu warna yang sedang dikirim
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = Efek latar belakang tidak dapat berjalan, jadi seluruh gambar sedang diburamkan
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = Efek latar belakang tidak dapat berjalan, jadi hanya gambar latar belakang yang sedang dikirim
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = Efek latar belakang tidak dapat berjalan, jadi hanya gambar satu warna yang sedang dikirim
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = Gambar yang lebih besar dari 15 MB tidak dapat digunakan
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = Gambar dengan sisi lebih panjang dari 4096 piksel tidak dapat digunakan
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = File ini tidak dapat dibaca sebagai gambar PNG atau JPEG
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = Gambar ini tidak memuat bagian yang dapat ditampilkan
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = Gambar Anda gagal disimpan, jadi tidak digunakan
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = Salinan gambar Anda gagal dihapus
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = Gambar Anda tidak ditemukan. Pilih lagi
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = Gambar Anda tidak menutupi seluruh wajah
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = Wajah tidak ditemukan. Seandainya ada aplikasi yang membaca Garim Camera, dengan pengaturan saat ini gambar akan dikirim apa adanya
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = Garim telah berhenti. Aplikasi rapat mungkin masih menampilkan gambar terakhir Anda, dengan wajah tidak ditutupi
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = Efek wajah diatur ke “Nonaktif”, jadi wajah dikirim tanpa ditutupi
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = Efek wajah diatur ke “Nonaktif”. Wajah tidak ditutupi
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = Garim tidak sedang mengirim video
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = Garim gagal menutupi wajah, jadi Garim telah mematikan kamera
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = Garim gagal bersiap untuk membuka kamera. Coba lagi, atau keluar dari Garim lalu buka lagi
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = Garim gagal mulai menutupi wajah, jadi gambar kosong sedang dikirim
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = Aplikasi lain sedang mengirim gambar ke Garim Camera. Ini bukan gambar Garim
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = Garim tidak dapat mengirim gambar ke Garim Camera. Tidak ada yang dikirim ke aplikasi rapat
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = Kamera tidak dapat dibuka. Mungkin ada aplikasi lain yang menggunakannya, atau sambungannya terputus
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = Saat ini kamera tidak memberikan gambar yang dapat digunakan Garim
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = Tidak ada kamera yang terhubung. Hubungkan kamera, lalu tekan “Coba lagi”
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = Garim tidak dapat menggunakan format gambar kamera ini
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = Garim gagal mulai menutupi wajah. Garim tidak jadi menyalakan kamera
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = Garim akan mulai begitu Anda mengizinkan akses kamera
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = Kamera yang Anda pilih tidak ditemukan. Hubungkan kamera itu atau pilih kamera lain
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = Garim tidak dapat melepaskan kamera. Jika Anda keluar dari Garim, kamera akan dilepaskan
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = Pilih Garim Camera di pengaturan kamera aplikasi rapat Anda
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = Salinan Garim ini tidak dapat memperbarui dirinya sendiri. Lihat caranya di “Pengaturan” > “Versi”
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = Pembaruan tidak jadi diinstal. Lihat caranya di “Pengaturan” > “Versi”
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = Tutup pesan

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] Akses kamera nonaktif
        [windows] Akses kamera nonaktif
       *[linux] Tidak ada izin untuk membuka kamera
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] Aktifkan akses kamera untuk Garim di Pengaturan Sistem. Lalu keluar dari Garim dan buka lagi
        [windows] Aktifkan akses kamera untuk aplikasi desktop di Pengaturan
       *[linux] Pastikan akun Anda boleh menggunakan kamera
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Buka pengaturan kamera
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = Cara beralih
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = Coba lagi
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = Pilih kamera
