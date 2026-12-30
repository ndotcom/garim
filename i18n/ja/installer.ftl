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
installer-no-close-applications = Garimのセットアップは、ほかのアプリを閉じません。アプリを閉じるよう指示するオプション (/CLOSEAPPLICATIONS) や、同じ指示を含む設定ファイルを使わずに、もう一度実行してください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = Garimが開いています。システムトレイのアイコンからGarimを終了して、もう一度お試しください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Garim Cameraを使っているアプリ: { $names }。それぞれのウィンドウをすべて閉じて、もう一度お試しください。このメッセージがまた表示される場合は、1分ほど待ってから、もう一度お試しください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Garim Cameraを使っているアプリ: { $names }など。それぞれのウィンドウをすべて閉じて、もう一度お試しください。このメッセージがまた表示される場合は、1分ほど待ってから、もう一度お試しください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = 別のアカウントのアプリがGarim Cameraを使っています。そのアカウントをサインアウトするか、そのアカウントのブラウザーと会議アプリを閉じて、もう一度お試しください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = Garim、または開いてからカメラを使ったことのあるアプリ (ブラウザーや会議アプリ) が、まだ開いています。そのウィンドウをすべて閉じて、もう一度お試しください。このメッセージがまた表示される場合は、1分ほど待ってから、もう一度お試しください。Garimが別のアカウントで実行されている可能性もあります。
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = より新しいバージョンのGarimがすでにインストールされています。このバージョンをインストールするには、先にそちらを削除してください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = Garimは、Program Filesの下にあるGarim専用のフォルダーにのみインストールされます。
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = Garimフォルダーのアクセス許可が通常と異なります。フォルダーを削除してから、もう一度セットアップを実行してください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = Garimのセットアップには、IntelまたはAMDのプロセッサー (x64) で動作する64ビット版のWindows 10バージョン21H2以降が必要です。このコンピューターはこの条件を満たしていません。
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = Arm用のGarimのセットアップには、Armプロセッサー (ARM64) で動作するWindows 11が必要です。このコンピューターはこの条件を満たしていません。
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = このバージョンのGarimに署名がない場合は、READMEを参照してください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = 設定はそのまま残してあります。
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = スタートメニューからGarimを開いてください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = GarimにはMicrosoft Visual C++ランタイムが必要です。Microsoftが提供する無料のコンポーネントで、このコンピューターにはまだないか、古いバージョンが入っています。インストールは1台のコンピューターにつき1回で済みます。下のアドレスからダウンロードしてインストールし、もう一度Garimのセットアップを実行してください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = ダウンロードしてインストール
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = 上のアドレスでMicrosoftからMicrosoft Visual C++ランタイムをダウンロードし、インストールします。これはMicrosoftのソフトウェアで、Microsoftの条件に従います。
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Microsoftからダウンロードしています…
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = Microsoftのインストーラーを実行しています…
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = ランタイムがインストールされました。続けるには [インストール] を押してください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = ランタイムがインストールされました。[インストール] を押して続け、Garimを開く前にWindowsを再起動してください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = 別のインストールが実行中だったか、Microsoftのインストーラーが閉じられました。少し待ってから、もう一度ボタンを押してください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = ランタイムをダウンロードまたはインストールできませんでした。上のアドレスからご自身でインストールしてから、[インストール] を押してください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = ランタイムはまだインストールされていません。上のボタンを使うか、上のアドレスからご自身でインストールしてから、[インストール] を押してください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = ランタイムはまだインストールされていません。上のアドレスからご自身でインストールしてから、[インストール] を押してください。
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = GarimにはMicrosoft Visual C++ランタイムが必要です。Microsoftが提供する無料のコンポーネントで、このコンピューターにはまだないか、古いバージョンが入っています。インストールは1台のコンピューターにつき1回で済みます。

# The page that says what Setup does (English final for all seven keys as read on origin/feat/win-setup-says-what-it-does at 609a64eb, 2026-12-28)
installer-does-title = セットアップが行うこと
installer-does-subtitle = インストールを始める前にお読みください。
installer-does-files = セットアップは、Program Filesの下にあるGarim専用のフォルダーにGarimをインストールし、スタートメニューに追加します。このコンピューターのすべてのユーザーが対象です。
installer-does-camera = Garim Cameraという名前のカメラを、このコンピューターのすべてのユーザーに登録します。これで、カメラの一覧を表示するアプリにこのカメラが表示されるようになります。
installer-does-remove = これらをすべて取り除くには、Windowsの [設定] > [アプリ] にあるインストール済みアプリの一覧からGarimをアンインストールしてください。Garimの設定が入ったフォルダーは残ります。
installer-does-update = 自動アップデートがオンのとき (最初はオンです)、Garimは起動して少したってから一度、その後は実行中に1日に1回ほど、新しいバージョンがあるかどうかをGitHubに問い合わせます。新しいバージョンは自分でダウンロードし、ウィンドウでそのことを知らせてから、そのバージョンのセットアップを起動します。そのあとWindowsが許可を求めます。
installer-does-privacy = これらの要求には、どの要求にも含まれる情報以外に、ユーザーやこのコンピューターに関する情報は含まれません。GitHubにはネットワークアドレスがわかり、ダウンロードからはこのGarimが最新版ではないこともわかります。これをすべてオフにするには、Garimの設定を開いて自動アップデートをオフにしてください。プライバシーに関する声明:
