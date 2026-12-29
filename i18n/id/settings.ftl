### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = Pengaturan
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = Kamera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = Kamera default
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = Kamera default ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · tidak terhubung
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = Kamera tanpa nama
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = Kamera yang digunakan akan berganti setelah aplikasi video memutus sambungan.
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = Jika wajah tidak ditemukan
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = Buramkan seluruh gambar
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = Matikan video
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = Bekukan di adegan terakhir
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = Tampilkan apa adanya
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = Tidak digunakan selama efek wajah diatur ke “Nonaktif”
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = Jika wajah tidak ditemukan, seluruh gambar diburamkan dengan kuat.
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = Jika wajah tidak ditemukan, seluruh gambar menjadi hitam.
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = Jika wajah tidak dapat ditutupi, misalnya saat menoleh jauh, gambar berhenti di adegan terakhir yang ditutupi.
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = Meskipun wajah tidak ditemukan, gambar dikirim apa adanya, tanpa ditutupi.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = Tampilkan gambar apa adanya jika wajah tidak ditemukan?
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = Selama wajah tidak ditemukan, gambar yang tidak ditutupi dikirim apa adanya ke aplikasi rapat.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } Selama jendela Garim diminimalkan, tidak terbuka (Garim tetap berjalan di baki sistem), atau menampilkan Pengaturan, Bantuan, atau layar yang dibuka dari Pengaturan, pengaturan ini tidak digunakan: tak lama kemudian “Buramkan seluruh gambar” akan digunakan sebagai gantinya.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = Biarkan wajah ditutupi
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = Tampilkan apa adanya
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = Area yang ditutupi
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = Longgar
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = Pas
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = Sangat longgar
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = Ikuti bahasa sistem
# Each language by its own name, the same text in every locale: names, not
# translations.
language-name-en = English
language-name-ko = 한국어
language-name-de = Deutsch
language-name-es = Español
language-name-fr = Français
language-name-pt-br = Português (Brasil)
language-name-id = Bahasa Indonesia
language-name-pl = Polski
language-name-tr = Türkçe
language-name-ru = Русский
language-name-uk = Українська
language-name-vi = Tiếng Việt
# draft (A4-6): not yet confirmed by the maintainer
settings-language-note = Akan berubah saat Garim dibuka lagi.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = Pembaruan otomatis
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = Aktif
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = Nonaktif
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = Garim mengunduh sendiri setiap versi baru. Saat Anda membuka jendelanya, Garim memberi tahu Anda, lalu meminta Windows untuk menginstalnya.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = Kisah di balik Garim
