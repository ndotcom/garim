### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = Yüz örtülüyor
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = Yüz örtülüyor · { $app }
state-badge-resting = Beklemede
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = Önizlemede
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = Kamera kapatılıyor
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = Kamera bırakılamadı
state-badge-setup-needed = Kurulum gerekli
state-badge-normal-camera = Normal kamera kullanımda
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Normal kamera kullanımda · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Yüz aranıyor
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Yüz aranıyor · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = Durdu
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = Hazırlanıyor
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = Hazırlanıyor · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = Görüntüde kimse yok
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = Görüntüde kimse yok · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = Örtülemiyor
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = Başka bir uygulamanın görüntüsü
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = Bağlı değil
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = Kamerayı denetleyin
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = Kamera yok
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = Kamerayı denetleyin
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = Yüzler örtülmüyor
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = Yüzler örtülmüyor · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = Yüzünüz { $app } uygulamasında örtülmeden görünüyor
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = Yüz bulunamadı, bu yüzden görüntü bulanıklaştırılıyor
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = Yüz bulunamadı. Garim, simgesinin sistem tepsisinde olduğunu doğrulayamadığı sürece görüntü bulanık kalır
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = Yüz bulunamadı, bu yüzden siyah bir görüntü gönderiliyor
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = Yüz bulunamadı, bu yüzden son görüntü dondurulmuş olarak gönderiliyor
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = Yüz bulunamadı, bu yüzden görüntü olduğu gibi gönderiliyor
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = Maske şu anda yerleştirilemiyor, bu yüzden son görüntü dondurulmuş olarak gönderiliyor
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = Yüze henüz maske yerleştirilmedi, bu yüzden yüz bulanıklaştırılıyor
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = “Maske” biçimi kullanılamıyor, bu yüzden yüzler bulanıklaştırılıyor
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = Bir yüzde şu anda maske yok, bu yüzden o yüz görünüyor
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = Örtme biçimi “Yok”, ancak Garim simgesinin sistem tepsisinde olduğunu doğrulayamadığı sürece bu geçerli değil
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = Arka plan hazırlanıyor, bu yüzden tüm görüntü bulanıklaştırılıyor
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = Arka plan hazırlanıyor, bu yüzden yalnızca arka plan resmi gönderiliyor
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = Arka plan hazırlanıyor, bu yüzden yalnızca düz renkli bir görüntü gönderiliyor
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = Arka plan efekti çalışamıyor, bu yüzden tüm görüntü bulanıklaştırılıyor
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = Arka plan efekti çalışamıyor, bu yüzden yalnızca arka plan resmi gönderiliyor
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = Arka plan efekti çalışamıyor, bu yüzden yalnızca düz renkli bir görüntü gönderiliyor
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = 15 MB üzerindeki resimler kullanılamaz
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = Bir kenarı 4096 pikselden uzun olan resimler kullanılamaz
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = Bu dosya PNG ya da JPEG resmi olarak okunamıyor
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = Bu resimde çizilecek bir şey yok
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = Resminiz kaydedilemedi, bu yüzden kullanılmıyor
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = Resminizin kopyası silinemedi
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = Resminiz bulunamıyor. Resmi yeniden seçin
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = Resminiz yüzün tamamını örtmüyor
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = Yüz bulunamadı. Bir uygulama Garim Camera’yı kullansaydı, şu anki ayarla görüntü olduğu gibi gönderilirdi
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = Garim durdu. Toplantı uygulaması, yüzünüzün örtülmediği son görüntünüzü hâlâ gösteriyor olabilir
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = Örtme biçimi “Yok”, bu yüzden yüzler örtülmeden gönderiliyor
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = Örtme biçimi “Yok”. Yüzler örtülmüyor
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = Garim video göndermiyor
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = Yüzler örtülemedi, bu yüzden kamera kapatıldı
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = Garim kamerayı açmaya hazırlanamadı. Yeniden deneyin ya da Garim’den çıkıp Garim’i yeniden açın
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = Yüz örtme başlatılamadı, bu yüzden boş bir görüntü gönderiliyor
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = Garim Camera’ya başka bir uygulama görüntü gönderiyor. Bu, Garim’in görüntüsü değil
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = Garim, görüntüyü Garim Camera’ya gönderemiyor. Toplantı uygulamalarına hiçbir şey gitmiyor
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = Kamera açılamıyor. Kamerayı başka bir uygulama kullanıyor olabilir ya da kameranın bağlantısı kesilmiş olabilir
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = Kamera, Garim’in kullanabileceği bir görüntü vermiyor
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = Bağlı kamera yok. Bir kamera bağlayın, ardından “Yeniden dene” düğmesine basın
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = Garim bu kameranın görüntü biçimini kullanamıyor
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = Yüz örtme başlatılamadı. Garim kamerayı açmadı
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = Kamera erişimine izin verdiğiniz anda Garim başlar
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = Seçtiğiniz kamera bulunamıyor. Kamerayı bağlayın ya da başka bir kamera seçin
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = Garim kamerayı bırakamadı. Garim’den çıkarsanız kamera bırakılır
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = Toplantı uygulamanızın kamera ayarlarında Garim Camera’yı seçin
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = Garim’in bu kopyası kendini güncelleyemiyor. Ne yapılacağı “Ayarlar” > “Sürüm” ekranında anlatılıyor
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = Güncelleme kurulmadı. Ne yapılacağı “Ayarlar” > “Sürüm” ekranında anlatılıyor
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = İletiyi kapat

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] Kamera erişimi kapalı
        [windows] Kamera erişimi kapalı
       *[linux] Kamerayı açma izni yok
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] Sistem Ayarları’nda Garim için kamera erişimini açın. Ardından Garim’den çıkıp Garim’i yeniden açın
        [windows] Ayarlar’da masaüstü uygulamaları için kamera erişimini açın
       *[linux] Hesabınızın kamerayı kullanma izni olup olmadığını denetleyin
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Kamera ayarlarını aç
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = Nasıl geçilir
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = Yeniden dene
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = Kamera seç
