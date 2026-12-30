### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = 設定
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = カメラ
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = デフォルトのカメラ
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = デフォルトのカメラ ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · 未接続
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = 名前のないカメラ
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = 使用中のカメラは、ビデオ通話アプリの接続が終わってから切り替わります。
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = 顔が見つからないとき
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = 映像全体をぼかす
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = 映像をオフにする
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = 最後の場面で止める
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = そのまま表示
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = 顔のエフェクトが [なし] の間は使われません
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = 顔が見つからないときは、映像全体を強くぼかします。
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = 顔が見つからないときは、映像全体が黒くなります。
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = 大きく横を向いたときなど、顔を覆えないときは、最後に覆えていた場面で映像を止めます。
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = 顔が見つからなくても、映像は覆われずにそのまま送られます。
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = 顔が見つからないとき、映像をそのまま表示しますか？
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = 顔が見つからない間は、覆われていない映像がそのまま会議アプリに送られます。
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body }Garimのウィンドウが最小化されている間、閉じてシステムトレイにある間、または設定、ヘルプ、設定から開いた画面を表示している間は、この設定は使われません。そうなってから少しすると、代わりに [映像全体をぼかす] が使われます。
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = 覆ったままにする
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = そのまま表示
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = 覆う範囲
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = 広め
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = ぴったり
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = かなり広め
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = システムの言語に従う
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
language-name-ja = 日本語
# draft (A4-6): not yet confirmed by the maintainer
settings-language-note = 次にGarimを開いたときに切り替わります。
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = 自動アップデート
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = オン
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = オフ
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = Garimが新しいバージョンを自分でダウンロードします。ウィンドウを開くと、Garimがそのことを知らせてからWindowsにインストールを依頼します。
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = Garimを作った理由
