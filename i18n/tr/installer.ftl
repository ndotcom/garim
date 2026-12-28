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
installer-no-close-applications = Garim’in kurulum yardımcısı diğer uygulamaları kapatmaz. Onu, uygulamaları kapatmasını söyleyen seçenek (/CLOSEAPPLICATIONS) ya da ayar dosyası olmadan yeniden çalıştırın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = Garim açık. Garim’den, sistem tepsisindeki simgesini kullanarak çıkın ve yeniden deneyin.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Garim Camera’yı kullanan uygulamalar: { $names }. Her birinin tüm pencerelerini kapatıp yeniden deneyin. Bu ileti yeniden çıkarsa bir dakika bekleyip yeniden deneyin.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Garim Camera’yı kullanan uygulamalar: { $names } ve diğerleri. Her birinin tüm pencerelerini kapatıp yeniden deneyin. Bu ileti yeniden çıkarsa bir dakika bekleyip yeniden deneyin.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = Başka bir hesaptaki bir uygulama Garim Camera’yı kullanıyor. O hesabın oturumunu kapatın ya da o hesaptaki tarayıcıyı ve toplantı uygulamalarını kapatıp yeniden deneyin.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = Garim ya da açıldığından beri bir kamera kullanmış bir uygulama (bir tarayıcı ya da toplantı uygulaması) hâlâ açık. Tüm pencerelerini kapatıp yeniden deneyin. Bu ileti yeniden çıkarsa bir dakika bekleyip yeniden deneyin. Garim başka bir hesapta da çalışıyor olabilir.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = Garim’in daha yeni bir sürümü zaten kurulu. Bu sürümü kurmak için önce onu kaldırın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = Garim yalnızca Program Files altındaki kendi klasörüne kurulabilir.
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = Garim klasörünün izinleri olağan dışı. Klasörü silip kurulum yardımcısını yeniden çalıştırın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = Garim’in kurulum yardımcısı, Intel ya da AMD işlemcili (x64) 64 bit Windows 10 sürüm 21H2 veya sonrasını gerektirir. Bu bilgisayar bunu karşılamıyor.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = Garim’in Arm için kurulum yardımcısı, Arm işlemcili (ARM64) Windows 11 gerektirir. Bu bilgisayar bunu karşılamıyor.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = Garim’in bu sürümü imzalı değilse README dosyasına bakın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Ayarlarınız yerinde bırakıldı.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Garim’i Başlat menüsünden açın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = Garim, Microsoft Visual C++ çalışma zamanını gerektirir. Bu, Microsoft’un yaptığı ücretsiz bir bileşendir ve bu bilgisayarda henüz yoktur ya da eski bir sürümü vardır. Her bilgisayara bir kez kurulur. Aşağıdaki adresten indirip kurun, ardından Garim’in kurulum yardımcısını yeniden çalıştırın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = İndir ve kur
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = Bu düğme, Microsoft Visual C++ çalışma zamanını yukarıdaki adresten Microsoft’tan indirir ve kurar. Bu, Microsoft’un yazılımıdır ve Microsoft’un koşullarına tabidir.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Microsoft’tan indiriliyor...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = Microsoft’un kurulum programı çalışıyor...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = Çalışma zamanı kuruldu. Devam etmek için “Kur” düğmesine basın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = Çalışma zamanı kuruldu. Devam etmek için “Kur” düğmesine basın ve Garim’i açmadan önce Windows’u yeniden başlatın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = Başka bir kurulum çalışıyordu ya da Microsoft’un kurulum programı kapatıldı. Biraz bekleyip düğmeye yeniden basın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = Çalışma zamanı indirilemedi ya da kurulamadı. Yukarıdaki adresten kendiniz kurun, ardından “Kur” düğmesine basın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = Çalışma zamanı henüz kurulmadı. Yukarıdaki düğmeyi kullanın ya da yukarıdaki adresten kendiniz kurun, ardından “Kur” düğmesine basın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = Çalışma zamanı henüz kurulmadı. Yukarıdaki adresten kendiniz kurun, ardından “Kur” düğmesine basın.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = Garim, Microsoft Visual C++ çalışma zamanını gerektirir. Bu, Microsoft’un yaptığı ücretsiz bir bileşendir ve bu bilgisayarda henüz yoktur ya da eski bir sürümü vardır. Her bilgisayara bir kez kurulur.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-title = Kurulum yardımcısı ne yapar
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-subtitle = Herhangi bir şey kurulmadan önce bunu okuyun.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-files = Kurulum yardımcısı Garim’i Program Files altındaki kendi klasörüne kurar ve bu bilgisayarın tüm kullanıcıları için Başlat menüsüne ekler.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-camera = Bu bilgisayarın tüm kullanıcıları için Garim Camera adında bir kamera kaydeder. Kameraları listeleyen uygulamalar bundan sonra onu gösterebilir.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-remove = Bunların hepsini kaldırmak için Garim’i, Windows’un Ayarlar > Uygulamalar altındaki yüklü uygulamalar listesinden kaldırın. Garim ayarlarınızın bulunduğu klasör yerinde kalır.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-update = Otomatik güncellemeler açıkken (başlangıçta açıktır) Garim, başladıktan kısa süre sonra ve çalıştığı sürece yaklaşık günde bir kez GitHub’a daha yeni bir sürüm olup olmadığını sorar. Daha yeni bir sürümü kendisi indirir ve bunu penceresinde bildirdikten sonra o sürümün kurulum yardımcısını başlatır. Windows ardından sizden izin ister.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-privacy = Bu istekler, her istekte zaten bulunanlar dışında sizin ya da bu bilgisayar hakkında hiçbir bilgi taşımaz: GitHub ağ adresinizi görür ve bir indirme, bu kopyanın en yeni sürüm olmadığını gösterir. Bunların hepsini kapatmak için Garim’de Ayarlar’ı açın ve Otomatik güncellemeler ayarını kapatın. Gizlilik bildirimi:
