### Machine-made translation, not read by a native speaker. Corrections are welcome.

# Help (docs/ui-spec.md section 2, item 5): one page of question rows,
# each a title that opens to its paragraphs. One message per identifier in
# `window::help_view::HELP_IDS`. English is the source and the fallback
# language. Quoted Settings labels must stay equal to their Settings
# strings.

# draft (help): not yet confirmed by the maintainer
help-title = ヘルプ
# draft (help): not yet confirmed by the maintainer
help-choose-title = Garim Cameraを選ぶ
# draft (help): not yet confirmed by the maintainer
help-choose-1 = 会議アプリのカメラ設定でGarim Cameraを選んでください。
# draft (help): not yet confirmed by the maintainer
help-choose-2 = ブラウザーで参加する会議では、サイトやブラウザーがどのカメラを使うか尋ねてきたときに、Garim Cameraを選んでください。
# draft (help): not yet confirmed by the maintainer
help-missing-title = 一覧にGarim Cameraがない
# draft (help): not yet confirmed by the maintainer
help-missing-1 = 会議アプリを完全に終了して、もう一度開いてください。
# The next two are shown on macOS only.
# draft (help): not yet confirmed by the maintainer
help-missing-2 = それでもない場合は、Garimを終了して、もう一度開いてください。macOS 15以降では、その前にシステム設定でGarim Cameraをいったんオフにしてから、もう一度オンにしてください。オフの間は、どのアプリもGarim Cameraを使えません。
# draft (help): not yet confirmed by the maintainer
help-missing-3 = それでも解決しない場合は、Macを再起動してください。まだ解決しない場合は、システム設定でGarim Cameraを削除してMacを再起動し、Garimを開いてGarim Cameraをもう一度インストールしてください。
# draft (help): not yet confirmed by the maintainer
help-grey-title = 相手には灰色の映像しか見えない
# draft (help): not yet confirmed by the maintainer
help-grey-1 = Garimが送れる映像がないときは、Garim Cameraが灰色の映像を送ります。
# draft (help): not yet confirmed by the maintainer
help-grey-2 = Garimが実行中であることを確かめてから、Garimのウィンドウを開いて、表示されている状態を確認してください。
# draft (help): not yet confirmed by the maintainer
help-blurred-title = 映像全体がぼかされている
# draft (help): not yet confirmed by the maintainer
help-blurred-1 = 映像全体がぼかされている場合は、Garimが顔を見つけられていません。画面のほうに顔を向けて、顔を明るく照らしてください。
# draft (help): not yet confirmed by the maintainer
help-blurred-2 = 顔が見つからないときに何を表示するかは、設定の [顔が見つからないとき] で変更できます。
# draft (help): not yet confirmed by the maintainer
help-mask-blur-title = 顔がぼかされる、マスクが描かれずに映る、または映像が一瞬止まる
# draft (help): not yet confirmed by the maintainer
help-mask-blur-1 = 顔のエフェクトが [マスク] のときは、カメラが起動してから最初のマスクを描けるようになるまで、Garimは顔をぼかします。それ以降は顔をぼかしません。マスクを描けない顔 (映像に入ってきたばかりの人、3人目の人、大きく横を向いた顔) は、マスクが描かれないまま映ります。描いたマスクが信頼できなくなったときは、Garimがまず数秒間、少し前の映像を送ることがあります。
# draft (help): not yet confirmed by the maintainer
help-mask-blur-2 = マスクをまったく使えない場合は、顔はぼかされたままになります。別のエフェクトを選んでから、もう一度 [マスク] を選ぶと、Garimがもう一度試みます。Garimのウィンドウを閉じている間は、マスクを使えないことを知らせる表示は画面に出ません。
# draft (help): not yet confirmed by the maintainer
help-bare-title = 顔がそのまま映っている
# draft (help): not yet confirmed by the maintainer
help-bare-1 = 会議アプリがGarim Camera以外のカメラを使っている可能性があります。会議アプリのカメラ設定を確認してください。
# draft (help): not yet confirmed by the maintainer
help-bare-2 = 設定で [そのまま表示] を選んでいる場合は、顔が見つからない間、映像は覆われずに送られます。
# draft (help): not yet confirmed by the maintainer
help-bare-off = 顔のエフェクトで [なし] を選んでいる場合は、どの顔も覆わずに映像が送られます。
# draft (help): not yet confirmed by the maintainer
help-bare-windows = Garimのウィンドウが最小化されている間、閉じてシステムトレイにある間、または設定、ヘルプ、設定から開いた画面を表示している間は、[そのまま表示] と [なし] は使われません。そうなってから少しすると、[なし] の代わりに顔が覆われ、[そのまま表示] の代わりに [映像全体をぼかす] が使われます。
# draft (help): not yet confirmed by the maintainer
help-bare-later = すでに覆われている顔があるとき、新しく現れた顔 (映像に入ってきた人や、すばやく動いた自分の顔) は、Garimが安定して見つけるまで、少しの間覆われないことがあります。Garimがときどきしか見つけられない顔は、覆われないままになることがあります。その間もGarimは、顔を覆っていると表示し続けます。
# draft (help): not yet confirmed by the maintainer
help-show-title = あえて顔を見せたいとき
# draft (help): not yet confirmed by the maintainer
help-show-1 = 会議アプリで、いつも使っているカメラを選んでください。
# draft (help): not yet confirmed by the maintainer
help-show-off = または、顔のエフェクトで [なし] を選んでください。もう一度ほかのエフェクトを選ぶか、Garimを再起動するまで、顔は覆われません。
# draft (help): not yet confirmed by the maintainer
help-stop-title = 映像を止めたいとき
# draft (help): not yet confirmed by the maintainer
help-stop-1 = 会議アプリにあるビデオ停止ボタンを使ってください。
# draft (help): not yet confirmed by the maintainer
help-exam-title = 試験・試験監督用のソフトウェア
# draft (help): not yet confirmed by the maintainer
help-exam-1 = 試験・試験監督用のソフトウェアは、仮想カメラを受け付けなかったり、仮想カメラの使用を規則違反とみなしたりすることがあります。Garimは、そのようなソフトウェアで動作することを保証しません。
