### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = 最近、紹介で素敵な人と出会いました——心からうまくいってほしいと願っている人です。少し前、毎日7時間のオンライン授業の間ずっとマスクをつけていなければならず、肌がひどく荒れてしまうと聞きました。
about-readme-2 = 自分に何ができるだろうと、ずっと考えていました。コードを書くことくらいしか得意なことがないので、自分で作ることにしました。本物のマスクをつけなくても、画面の上ではマスクをつけているように見えたら、少しは楽になるのではと思ったのです。
about-readme-3 = 同じことで悩んでいる人もきっと多いだろうと思い、誰でも無料で使えるようにしました。利用料の代わりに、もしこのツールが少しでも役に立ったら、私とその人がうまくいくよう、ほんの少し祈ってもらえるとうれしいです。どうぞ楽しんでください！

# draft (A4-6): not yet confirmed by the maintainer
about-author = 制作者
# draft (U4a): not yet confirmed by the maintainer
about-name-label = 名前
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = ニックネーム
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = Webサイトやアプリケーションの開発、コンサルティングをしています。開発のご相談はいつでも歓迎です。
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = ホームページ
# draft (A4-6): not yet confirmed by the maintainer
about-email = メール
# draft (A4-6): not yet confirmed by the maintainer
about-version = バージョン

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = 今すぐ確認
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = これを押すと、Garimが新しいバージョンがあるかどうかをGitHubに一度だけ問い合わせます。GitHubとその証明書の認証局にはこのコンピューターのIPアドレスが、ネットワークのDNSサーバーにはどのサイトに問い合わせたかがわかります。
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = Garimは1日に1回ほど、新しいバージョンがあるかどうかをGitHubに問い合わせます。GitHubとその証明書の認証局にはこのコンピューターのIPアドレスが、ネットワークのDNSサーバーにはどのサイトに問い合わせたかがわかります。これは設定でオフにできます。
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = このGarimは自動では確認しません。
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = このGarimは自分でアップデートできません。Garimを終了し、ダウンロードしたGarimのディスクイメージを開いて、中にあるGarimをアプリケーションフォルダーにドラッグし (今あるものと置き換えます)、アプリケーションフォルダーから開いてください。
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = アップデートを確認しています…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = 最新バージョンです
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = 新しいバージョンがあります: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = 確認できませんでした
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = このGarimは古すぎて、アップデート情報を読めません。リリースページを確認してください。
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = リリースページ
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = Garimは、行ったことを時刻とともにログに記録します。画像は含まれません。問題を報告するときは、このフォルダーのファイルが役に立ちます。
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = ログフォルダーを開く

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = 今すぐインストール
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = 新しいバージョンがあります: { $version }。このMacでは、Garimがこのバージョンをインストールできません。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = 新しいバージョンがあります: { $version }。Garim Cameraをオンにすると、インストールできます。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = 新しいバージョンがあります: { $version }。今の場所にあるGarimは変更できません。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = 新しいバージョンがあります: { $version }。このGarimは新しいバージョンをインストールできません。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = 新しいバージョンがあります: { $version }。[今すぐインストール] を押すと、ダウンロードしてインストールします。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = 新しいバージョンをダウンロードしています: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = 新しいバージョンのダウンロードが完了しました: { $version }。Garimのウィンドウが閉じていて、カメラを使っているアプリがないときに、Garimがインストールを試みます。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = 新しいバージョンのダウンロードが完了しました: { $version }。[今すぐインストール] を押すとインストールします。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = 新しいバージョンのダウンロードが完了しました: { $version }。[今すぐインストール] を押すとインストールします。押さなかった場合は、次にGarimのウィンドウを開いたとき、Garim Cameraを使っているアプリがなければ、Garimがそのことを知らせてからインストールを試みます。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = 新しいバージョンのダウンロードが完了しました: { $version }。カメラを使っているアプリがある間は、インストールできません。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = インストールしています: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = インストールできませんでした: { $version }。Garimを再起動すると、Garimがもう一度試みます。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = インストールできませんでした: { $version }。Garimを再起動したあとで、もう一度インストールできます。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = インストールできませんでした: { $version }。リリースページからダウンロードしてください。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = 新しいバージョンをダウンロードできませんでした: { $version }。あとでGarimがもう一度試みます。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = 新しいバージョンをダウンロードできませんでした: { $version }。[今すぐインストール] を押すと、もう一度試みます。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = 新しいバージョンをダウンロードできませんでした: { $version }。リリースページからダウンロードしてください。
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = この画面を離れると、インストールは中止されます。
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = Garimがセットアップを起動しています。Windowsが許可を求めます。
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = Garim Cameraを使っているアプリがあるため、Garimは開いたままになり、セットアップはインストールせずに終了します。
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = Garim Cameraを使っているアプリがあります。そのアプリを閉じてから、インストールしてください。
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = アップデートをインストールできませんでした。Garimを終了して、リリースページのセットアップを実行してください。Garim Cameraを使っているアプリがある場合は、先にそのアプリを閉じてください。
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = アップデートはインストールされませんでした。
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = Garimは{ $version }にアップデートされました。
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = Garim Cameraを使っているアプリがあったため、アップデートをインストールできませんでした。
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = アップデートは完了しませんでした。リリースページのセットアップを実行してください。
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = アップデートは完了しませんでした。
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = まもなく{ $version }をインストールします。
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = 今回はスキップ
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Garimをもう一度インストールしてください
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = アップデートを完了できませんでした。リリースページからGarimをダウンロードして、もう一度インストールしてください。このウィンドウを閉じると、Garimは終了します。
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = アップデートが中断されました
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = Garimが元の場所に残っているかどうかはわかりません。Garimが起動しない場合は、リリースページからダウンロードして、もう一度インストールしてください。このウィンドウを閉じると、Garimは終了します。

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = オープンソースライセンス
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = GarimはGNU General Public Licenseのバージョン3またはそれ以降のバージョンのもとで公開されており、保証はありません。Garimに含まれる部分は、それぞれのライセンスに従います。
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garimはフリーソフトウェアです。GNU General Public Licenseのバージョン3またはそれ以降の任意のバージョンのもとで、共有したり変更したりできます。保証はありません。
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = 以下に挙げる部分は、それぞれのライセンスに従います。Garim自身のライセンス文はGarimに同梱されています。GNU General Public Licenseは{ $address } でも読めます。
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = GPLの全文を読む
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = Garimに含まれるもの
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
licences-onnx-runtime-licence = MIT (含まれる部分の告知を含む)
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC (Featherから取り入れたアイコンはMIT)
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0またはMIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = デフォルトの背景画像
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = OpenAIの画像生成で作成。著作権の対象となる範囲でGPL-3.0-or-later
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = パブリックドメイン
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = Garimの構築に使っているRustライブラリ
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = それぞれのライセンス

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License
