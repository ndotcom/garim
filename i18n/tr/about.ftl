### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = Kısa süre önce, tanıştırıldığım çok özel biriyle buluştum—işlerin yolunda gitmesini gerçekten umduğum biriyle. Geçenlerde bana, her gün yedi saat süren görüntülü dersler boyunca maske takmanın cildini gerçekten yıprattığını anlattı.
about-readme-2 = Ona nasıl yardım edebileceğimi düşünüp durdum. Kod yazmak, iyi olduğum neredeyse tek şey olduğu için bunu kendim yapmaya karar verdim. Gerçekte maske takmadan, ekranda maske takıyormuş gibi görünmenin işleri biraz kolaylaştırabileceğini düşündüm.
about-readme-3 = Aynı sorunu yaşayan başkalarının da olduğunu tahmin ederek bunu herkes için ücretsiz yapmaya karar verdim. Bir ücret ödemek yerine, bu araç size azıcık bile yardımcı olursa lütfen bir dakikanızı ayırıp bize şans dileyin. İyi kullanımlar!

# draft (A4-6): not yet confirmed by the maintainer
about-author = Geliştiren
# draft (U4a): not yet confirmed by the maintainer
about-name-label = Ad
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = Takma ad
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = Web siteleri ve uygulamalar geliştiriyor, danışmanlık yapıyorum. Geliştirme talepleri her zaman memnuniyetle karşılanır.
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = Web sitesi
# draft (A4-6): not yet confirmed by the maintainer
about-email = E-posta
# draft (A4-6): not yet confirmed by the maintainer
about-version = Sürüm

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = Şimdi denetle
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = Bu düğmeye basıldığında GitHub’a bir kez, daha yeni bir sürüm olup olmadığı sorulur. GitHub ve GitHub’ın sertifikasına kefil olan kuruluşlar bu bilgisayarın IP adresini, ağın ad sunucusu da hangi sitenin sorulduğunu görebilir.
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = Garim, yaklaşık günde bir kez GitHub’a daha yeni bir sürüm olup olmadığını sorar. GitHub ve GitHub’ın sertifikasına kefil olan kuruluşlar bu bilgisayarın IP adresini, ağın ad sunucusu da hangi sitenin sorulduğunu görebilir. Bunu Ayarlar’da kapatabilirsiniz.
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = Garim’in bu kopyası kendiliğinden denetlemez.
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = Garim’in bu kopyası kendini güncelleyemez. Garim’den çıkın, indirdiğiniz Garim disk görüntüsünü açın, Garim’i oradan Uygulamalar klasörüne sürükleyin (oradakinin yerine geçsin), ardından oradan açın.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = Güncellemeler denetleniyor…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = En son sürümü kullanıyorsunuz
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = Yeni bir sürüm var: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = Denetlenemedi
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = Garim’in bu sürümü, güncelleme bilgilerini okuyamayacak kadar eski. Sürümler sayfasına bakın.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = Sürümler sayfası
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = Garim, yaptıklarını saatleriyle birlikte günlüğe kaydeder; günlükte hiçbir görüntü yer almaz. Bir sorun bildirirken bu klasördeki dosyalar işinize yarar.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = Günlük klasörünü aç

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = Şimdi kur
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = Yeni bir sürüm var: { $version }. Garim bu sürümü bu Mac’e kuramaz.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = Yeni bir sürüm var: { $version }. Garim Camera Sistem Ayarları’nda açıldığında kurulabilir.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = Yeni bir sürüm var: { $version }. Garim bulunduğu yerde değiştirilemez.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = Yeni bir sürüm var: { $version }. Garim’in bu kopyası yeni sürümleri kuramaz.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = Yeni bir sürüm var: { $version }. İndirip kurmak için “Şimdi kur” düğmesine basın.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = Yeni sürüm indiriliyor: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = Yeni sürüm indirildi: { $version }. Garim’in penceresi kapalıyken ve kamerayı hiçbir uygulama kullanmıyorken Garim onu kurmayı dener.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = Yeni sürüm indirildi: { $version }. Kurmak için “Şimdi kur” düğmesine basın.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = Yeni sürüm indirildi: { $version }. Kurmak için “Şimdi kur” düğmesine basın. Basmazsanız, Garim’in penceresi bir sonraki açılışında Garim Camera’yı hiçbir uygulama kullanmıyorsa Garim bunu size bildirir ve ardından kurmayı dener.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = Yeni sürüm indirildi: { $version }. Kamerayı bir uygulama kullanırken kurulamaz.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = Kuruluyor: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = Kurulamadı: { $version }. Garim yeniden başlatıldığında Garim yeniden dener.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = Kurulamadı: { $version }. Garim yeniden başlatıldıktan sonra kurulum yeniden denenebilir.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = Kurulamadı: { $version }. Lütfen sürümler sayfasından indirin.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = Yeni sürüm indirilemedi: { $version }. Garim daha sonra yeniden dener.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = Yeni sürüm indirilemedi: { $version }. Yeniden denemek için “Şimdi kur” düğmesine basın.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = Yeni sürüm indirilemedi: { $version }. Lütfen sürümler sayfasından indirin.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = Bu ekrandan ayrılırsanız kurulum durur.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = Garim kurulum yardımcısını başlatıyor. Windows sizden onay isteyecek.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = Garim Camera’yı bir uygulama kullanıyor, bu yüzden Garim açık kalıyor ve kurulum yardımcısı hiçbir şey kurmadan kapanacak.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = Garim Camera’yı bir uygulama kullanıyor. O uygulamayı kapatın, ardından kurun.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = Güncelleme kurulamadı. Garim’den çıkın ve sürümler sayfasındaki kurulum yardımcısını çalıştırın; Garim Camera’yı bir uygulama kullanıyorsa önce onu kapatın.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = Güncelleme kurulmadı.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = Garim, { $version } sürümüne güncellendi.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = Garim Camera’yı bir uygulama kullandığı için güncelleme kurulamadı.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = Güncelleme tamamlanmadı. Sürümler sayfasındaki kurulum yardımcısını çalıştırın.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = Güncelleme tamamlanmadı.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = { $version } birazdan kurulacak.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = Bu sürümü atla
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Lütfen Garim’i yeniden kurun
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = Güncelleme tamamlanamadı. Lütfen Garim’i sürümler sayfasından indirip yeniden kurun. Bu pencere kapatıldığında Garim kapanır.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = Güncelleme yarıda kesildi
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = Garim hâlâ yerinde olabilir de olmayabilir de. Garim başlamazsa lütfen sürümler sayfasından indirip yeniden kurun. Bu pencere kapatıldığında Garim kapanır.

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Açık kaynak lisansları
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = Garim, GNU General Public License sürüm 3 veya sonraki bir sürüm altında yayımlanır ve hiçbir garanti olmadan sunulur. İçerdiği parçalar kendi lisanslarına tabidir.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garim özgür bir yazılımdır: GNU General Public License sürüm 3 veya daha sonraki herhangi bir sürümün koşulları altında paylaşabilir ve değiştirebilirsiniz. Hiçbir garanti olmadan sunulur.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = Aşağıda listelenen parçalar kendi lisanslarına tabidir. Garim’in kendi lisans metni Garim ile birlikte gelir; GNU General Public License ayrıca { $address } adresinde okunabilir.
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = GPL’nin tam metnini okuyun
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = Garim ile gelenler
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
licences-onnx-runtime-licence = MIT, içerdiği parçaların bildirimleriyle
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC; Feather’dan gelen simgeler için MIT
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 veya MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = Varsayılan arka plan resimleri
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = OpenAI görüntü üretimiyle oluşturuldu; telif hakkına tabi oldukları ölçüde GPL-3.0-or-later
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Kamu malı
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = Garim’in derlendiği Rust kütüphaneleri
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Kendi lisansları

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License
