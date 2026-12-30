### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = 顔を覆っています
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = 顔を覆っています · { $app }
state-badge-resting = 休止中
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = プレビュー中
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = カメラを閉じています
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = カメラ未解放
state-badge-setup-needed = 初期設定が必要
state-badge-normal-camera = 通常のカメラを使用中
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = 通常のカメラを使用中 · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = 顔を探しています
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = 顔を探しています · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = 停止中
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = 準備中
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = 準備中 · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = 誰も映っていません
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = 誰も映っていません · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = 覆えません
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = 別のアプリの映像
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = 未接続
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = カメラを確認
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = カメラがありません
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = カメラを確認
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = 顔を覆っていません
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = 顔を覆っていません · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = { $app }には、顔が覆われずに映っています
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = 顔が見つからないため、映像をぼかしています
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = 顔が見つかりません。Garimのアイコンがシステムトレイにあることを確認できない間は、映像をぼかしたままにします
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = 顔が見つからないため、黒い映像を送っています
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = 顔が見つからないため、最後の映像を静止画として送っています
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = 顔が見つからないため、映像をそのまま送っています
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = 今はマスクを描けないため、最後の映像を静止画として送っています
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = まだマスクを描けていないため、顔をぼかしています
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = [マスク] を使えないため、顔をぼかしています
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = 今マスクを描けていない顔が、そのまま映っています
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = 顔のエフェクトは [なし] ですが、Garimのアイコンがシステムトレイにあることを確認できない間は適用されません
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = 背景を準備しているため、映像全体をぼかしています
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = 背景を準備しているため、背景画像だけを送っています
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = 背景を準備しているため、単色の映像だけを送っています
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = 背景効果が動作しないため、映像全体をぼかしています
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = 背景効果が動作しないため、背景画像だけを送っています
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = 背景効果が動作しないため、単色の映像だけを送っています
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = 15MBを超える画像は使えません
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = 一辺が4096ピクセルを超える画像は使えません
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = このファイルは、PNGまたはJPEGの画像として読み込めません
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = この画像には、描ける部分がありません
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = 自分の画像を保存できなかったため、使っていません
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = 自分の画像のコピーを削除できませんでした
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = 自分の画像が見つかりません。もう一度選んでください
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = 自分の画像では、顔全体を覆いきれません
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = 顔が見つかりません。アプリがGarim Cameraを使っていれば、この設定では映像がそのまま送られます
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = Garimは停止しました。会議アプリには、顔が覆われていない最後の映像がまだ表示されている可能性があります
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = 顔のエフェクトが [なし] のため、顔を覆わずに送っています
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = 顔のエフェクトは [なし] です。顔を覆いません
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = Garimは映像を送っていません
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = 顔を覆えなかったため、Garimがカメラをオフにしました
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = Garimはカメラを開く準備ができませんでした。再試行するか、Garimを終了して、もう一度開いてください
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = 顔を覆う処理を開始できなかったため、空白の映像を送っています
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = 別のアプリがGarim Cameraに映像を送っています。これはGarimの映像ではありません
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = GarimはGarim Cameraに映像を送れません。会議アプリには何も送られていません
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = カメラを開けません。別のアプリが使っているか、接続が切れた可能性があります
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = カメラから、Garimが使える映像が届いていません
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = カメラが接続されていません。カメラを接続してから、[再試行] を押してください
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = Garimはこのカメラの映像形式を使えません
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = 顔を覆う処理を開始できませんでした。Garimはカメラをオンにしていません
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = カメラへのアクセスを許可すると、すぐにGarimが起動します
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = 選んだカメラが見つかりません。接続するか、別のカメラを選んでください
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = Garimはカメラを解放できませんでした。Garimを終了すると解放されます
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = 会議アプリのカメラ設定でGarim Cameraを選んでください
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = このGarimは自分でアップデートできません。[設定] > [バージョン] に方法が表示されます
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = アップデートはインストールされませんでした。[設定] > [バージョン] に方法が表示されます
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = メッセージを閉じる

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] カメラへのアクセスがオフです
        [windows] カメラへのアクセスがオフです
       *[linux] カメラを開く権限がありません
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] システム設定でGarimのカメラへのアクセスをオンにしてください。そのあとGarimを終了して、もう一度開いてください
        [windows] 設定でデスクトップアプリのカメラへのアクセスをオンにしてください
       *[linux] このアカウントでカメラを使えるか確認してください
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = カメラ設定を開く
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = 切り替え方法
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = 再試行
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = カメラを選ぶ
