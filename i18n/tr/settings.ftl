### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = Ayarlar
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = Kamera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = Varsayılan kamera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = Varsayılan kamera ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · bağlı değil
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = Adsız kamera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = Kullanılan kamera, video uygulamasının bağlantısı kesildikten sonra değişir.
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = Yüz bulunamadığında
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = Tüm görüntüyü bulanıklaştır
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = Videoyu kapat
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = Son sahnede dondur
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = Olduğu gibi göster
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = Örtme biçimi “Yok” iken kullanılmaz
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = Yüz bulunamadığında tüm görüntü güçlü biçimde bulanıklaştırılır.
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = Yüz bulunamadığında tüm görüntü siyaha döner.
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = Yüz örtülemediğinde (örneğin başınızı fazla yana çevirdiğinizde) görüntü, son örtülü sahnede durur.
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = Yüz bulunamadığında bile görüntü olduğu gibi, örtülmeden gider.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = Yüz bulunamadığında görüntü olduğu gibi gösterilsin mi?
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = Yüz bulunamadığı sürece, örtülmemiş görüntü toplantı uygulamasına olduğu gibi gider.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } Garim’in penceresi simge durumuna küçültülmüşken, kapatılmışken (Garim bu sırada sistem tepsisinde çalışmaya devam eder) ya da Ayarlar’ı, Yardım’ı veya Ayarlar’dan açılan bir ekranı gösterirken bu ayar kullanılmaz: kısa bir süre sonra onun yerine “Tüm görüntüyü bulanıklaştır” kullanılır.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = Örtülü kalsın
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = Olduğu gibi göster
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = Örtme alanı
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = Geniş
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = Dar
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = Çok geniş
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = Sistem dilini kullan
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
settings-language-note = Garim’in bir sonraki açılışında geçerli olur.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = Otomatik güncellemeler
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = Açık
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = Kapalı
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = Garim yeni sürümleri kendisi indirir. Penceresini açtığınızda bunu size bildirir, ardından Windows’tan kurmasını ister.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = Garim’in hikâyesi
