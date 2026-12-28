### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The sentences of Garim's Windows installer. The app never shows them:
# platform/windows/scripts/installer_messages.ps1 turns them into the
# installer's messages when it is built, and accepts only one-line
# messages: no attribute, no percent sign, and no placeable except
# { $names } (the programs found holding Garim's files) in
# installer-in-use-named and installer-in-use-named-more, once each.
# installer-registration-failed is appended to the installer's own error.
# installer-needs-x64 and installer-needs-arm64, one per Setup, replace
# Inno Setup's own sentence for a computer that Setup refuses before it
# starts (the wrong processor, a 32-bit Windows, or a Windows older than
# the least it supports).

# draft (Windows installer): not yet confirmed by the maintainer
installer-no-close-applications = Program instalasi Garim tidak menutup aplikasi lain. Jalankan lagi tanpa opsi (/CLOSEAPPLICATIONS) atau file pengaturan yang menyuruhnya menutup aplikasi tersebut.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = Garim sedang terbuka. Keluar dari Garim melalui ikonnya di baki sistem, lalu coba lagi.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Aplikasi yang menggunakan Garim Camera: { $names }. Tutup semua jendela setiap aplikasi itu, lalu coba lagi. Jika pesan ini muncul lagi, tunggu satu menit lalu coba lagi.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Aplikasi yang menggunakan Garim Camera: { $names } dan lainnya. Tutup semua jendela setiap aplikasi itu, lalu coba lagi. Jika pesan ini muncul lagi, tunggu satu menit lalu coba lagi.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = Ada aplikasi di akun lain yang menggunakan Garim Camera. Keluar dari akun itu, atau tutup browser dan aplikasi rapat di akun itu, lalu coba lagi.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = Garim, atau aplikasi yang telah menggunakan kamera sejak dibuka (browser atau aplikasi rapat), masih terbuka. Tutup semua jendelanya, lalu coba lagi. Jika pesan ini muncul lagi, tunggu satu menit lalu coba lagi. Garim mungkin juga sedang berjalan di akun lain.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = Versi Garim yang lebih baru sudah diinstal. Hapus dulu versi itu untuk menginstal versi ini.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = Garim hanya dapat diinstal ke foldernya sendiri di dalam Program Files.
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = Folder Garim memiliki izin yang tidak biasa. Hapus folder itu dan jalankan program instalasi lagi.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = Program instalasi Garim membutuhkan Windows 10 64-bit versi 21H2 atau yang lebih baru pada prosesor Intel atau AMD (x64). Komputer ini tidak memenuhinya.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = Program instalasi Garim untuk Arm membutuhkan Windows 11 pada prosesor Arm (ARM64). Komputer ini tidak memenuhinya.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = Lihat README jika versi Garim ini tidak ditandatangani.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Pengaturan Anda tetap disimpan.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Buka Garim dari menu Mulai.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = Garim membutuhkan Microsoft Visual C++ runtime, komponen gratis buatan Microsoft yang belum ada di komputer ini atau versinya masih lama. Komponen ini diinstal sekali per komputer. Unduh dari alamat di bawah dan instal, lalu jalankan program instalasi Garim lagi.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = Unduh dan instal
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = Tombol ini mengunduh Microsoft Visual C++ runtime dari Microsoft, di alamat di atas, lalu menginstalnya. Ini adalah perangkat lunak Microsoft dan tunduk pada ketentuan Microsoft.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Mengunduh dari Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = Program instalasi Microsoft sedang berjalan...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = Runtime sudah diinstal. Klik “Install” untuk melanjutkan.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = Runtime sudah diinstal. Klik “Install” untuk melanjutkan, lalu mulai ulang Windows sebelum Anda membuka Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = Instalasi lain sedang berjalan saat itu, atau program instalasi Microsoft telah ditutup. Tunggu sebentar lalu klik tombol itu lagi.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = Runtime gagal diunduh atau diinstal. Instal sendiri dari alamat di atas, lalu klik “Install”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = Runtime belum diinstal. Gunakan tombol di atas, atau instal sendiri dari alamat di atas, lalu klik “Install”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = Runtime belum diinstal. Instal sendiri dari alamat di atas, lalu klik “Install”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = Garim membutuhkan Microsoft Visual C++ runtime, komponen gratis buatan Microsoft yang belum ada di komputer ini atau versinya masih lama. Komponen ini diinstal sekali per komputer.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-title = Yang dilakukan program instalasi
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-subtitle = Baca ini sebelum apa pun diinstal.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-files = Program instalasi menginstal Garim ke foldernya sendiri di dalam Program Files dan menambahkannya ke menu Mulai, untuk setiap pengguna komputer ini.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-camera = Program ini mendaftarkan kamera bernama Garim Camera untuk setiap pengguna komputer ini. Aplikasi yang menampilkan daftar kamera kemudian dapat menampilkannya.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-remove = Untuk menghapus semua ini, hapus instalan Garim dari daftar aplikasi yang diinstal di Windows, di Pengaturan > Aplikasi. Folder berisi pengaturan Garim Anda tetap disimpan.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-update = Dengan pembaruan otomatis aktif, seperti pengaturan awalnya, Garim menanyakan kepada GitHub apakah ada versi yang lebih baru, sesaat setelah Garim dimulai dan sekitar sekali sehari selama Garim berjalan. Garim mengunduh versi yang lebih baru dengan sendirinya dan, setelah memberitahukannya di jendelanya, menjalankan program instalasi versi tersebut. Windows lalu meminta izin Anda.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-privacy = Permintaan ini tidak membawa apa pun tentang Anda atau komputer ini selain yang dibawa setiap permintaan: GitHub melihat alamat jaringan Anda, dan sebuah unduhan menunjukkan bahwa salinan ini bukan yang terbaru. Untuk menonaktifkan semua ini, buka Pengaturan di Garim dan nonaktifkan Pembaruan otomatis. Pernyataan privasi:
