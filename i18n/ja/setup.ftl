### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The setup view's steps, shown in place of the preview and the controls
# on first run (ui-spec section 4.1). One message per identifier in
# `window::setup_view::SETUP_IDS`. English is the source and the fallback
# language.

# draft (FR-2): not yet confirmed by the maintainer
setup-access-title = カメラへのアクセスを許可してください
# draft (FR-2): not yet confirmed by the maintainer
setup-access-body = 許可すると、映像の中のあなたの顔にGarimがマスクを描きます。
# draft (FR-2): not yet confirmed by the maintainer
setup-access-button = はじめる

# The step label and the progress bar's accessible name.
# draft (FR-3): not yet confirmed by the maintainer
setup-step-1 = ステップ1
# draft (FR-3): not yet confirmed by the maintainer
setup-step-2 = ステップ2
# draft (FR-3): not yet confirmed by the maintainer
setup-progress-1 = ステップ1 (全2ステップ)
# draft (FR-3): not yet confirmed by the maintainer
setup-progress-2 = ステップ2 (全2ステップ)

# The frame shown while Garim Camera's state is not known yet, or while
# Garim waits for it to settle; `-update` while an update's replacement of
# Garim Camera is not finished.
# draft (FR-3): not yet confirmed by the maintainer
setup-checking = Garim Cameraを準備しています。しばらくお待ちください。
# draft (FR-3): not yet confirmed by the maintainer
setup-checking-update = アップデートを仕上げています。しばらくお待ちください。

# The Garim Camera step (macOS): one headline and sentence per screen; where the path in
# System Settings differs, `-15` is macOS 15 and later, `-14` macOS 14.
# draft (FR-3): not yet confirmed by the maintainer
setup-install-title = カメラの前でマスク姿に見せるのに、もう本物のマスクはいりません
# draft (FR-3): not yet confirmed by the maintainer
setup-install-body-15 = まずGarim Cameraをインストールしてください。システム設定の一般 > ログイン項目と機能拡張 > カメラ機能拡張でオンにすると完了します。[ブロック] の通知が出ても問題ありません。
# draft (FR-3): not yet confirmed by the maintainer
setup-install-body-14 = まずGarim Cameraをインストールしてください。システム設定のプライバシーとセキュリティ > セキュリティで許可すると完了します。[ブロック] の通知が出ても問題ありません。
# draft (FR-3): not yet confirmed by the maintainer
setup-open-settings = システム設定を開く
# draft (FR-3): not yet confirmed by the maintainer
setup-switch-on-title = Garim Cameraはまだオフです
# draft (FR-3): not yet confirmed by the maintainer
setup-switch-on-body-15 = システム設定の一般 > ログイン項目と機能拡張 > カメラ機能拡張でオンにしてください。
# draft (FR-3): not yet confirmed by the maintainer
setup-switch-on-body-14 = システム設定のプライバシーとセキュリティ > セキュリティで許可してください。
# draft (FR-3): not yet confirmed by the maintainer
setup-restart-garim-title = Garimを再起動してください
# draft (FR-3): not yet confirmed by the maintainer
setup-restart-garim-body = Garim Cameraはオンになりました。Garimを再起動すると完了します。
# draft (FR-3): not yet confirmed by the maintainer
setup-restart = 再起動
# A restarted Garim still does not list Garim Camera: first the switch in
# System Settings, then (once it was seen off) quit and open again; on
# macOS 14 only the second, under the first headline.
# draft (FR-3): not yet confirmed by the maintainer
setup-still-missing-title = GarimがまだGarim Cameraを見つけられません
# draft (FR-3): not yet confirmed by the maintainer
setup-still-missing-body = Garimは再起動しました。システム設定でGarim Cameraをいったんオフにして、もう一度オンにしてください。
# draft (FR-3): not yet confirmed by the maintainer
setup-reopen-title = Garimを終了して、もう一度開いてください
# draft (FR-3): not yet confirmed by the maintainer
setup-reopen-body = それでもGarim Cameraが見つからない場合は、Macを再起動してください。
# draft (FR-3): not yet confirmed by the maintainer
setup-reopen-body-14 = Garimを終了して、もう一度開いてください。それでもGarim Cameraが見つからない場合は、Macを再起動してください。
# draft (FR-3): not yet confirmed by the maintainer
setup-restart-failed-body = Garimを再起動できませんでした。Garimを終了して、もう一度開いてください。
# draft (FR-3): not yet confirmed by the maintainer
setup-quit = Garimを終了
# draft (FR-3): not yet confirmed by the maintainer
setup-restart-mac-title = Macを再起動してください
# draft (FR-3): not yet confirmed by the maintainer
setup-restart-mac-body = 再起動すると、Garim Cameraのインストールが完了します。
# draft (FR-3): not yet confirmed by the maintainer
setup-move-title = Garimをアプリケーションフォルダーに移動してください
# draft (FR-3): not yet confirmed by the maintainer
setup-move-body = そのあとGarimをもう一度開くと、Garim Cameraをインストールできます。
# draft (FR-3): not yet confirmed by the maintainer
setup-blocked-title = このMacにはGarim Cameraをインストールできません
# draft (FR-3): not yet confirmed by the maintainer
setup-blocked-body = 管理者によってブロックされています。
# draft (FR-3): not yet confirmed by the maintainer
setup-failed-title = Garim Cameraをインストールできませんでした
# draft (FR-3): not yet confirmed by the maintainer
setup-failed-body = 再試行しても解決しない場合は、Garimを再インストールしてください。
# draft (FR-3): not yet confirmed by the maintainer
setup-try-again = 再試行
# draft (FR-3): not yet confirmed by the maintainer
setup-finding-title = Garim Cameraを探しています
# draft (FR-3): not yet confirmed by the maintainer
setup-finding-body = Garim Cameraはオンになっています。Garimが見つけるまで、少しお待ちください。
# draft (FR-3): not yet confirmed by the maintainer
setup-unreadable-title = Garim Cameraを確認できませんでした
# draft (FR-3): not yet confirmed by the maintainer
setup-unreadable-body = 少したってから、もう一度お試しください。
