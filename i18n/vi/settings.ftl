### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`. English is the
# source and the fallback language.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = Cài đặt
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = Camera
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = Camera mặc định
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = Camera mặc định ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · chưa kết nối
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = Camera không tên
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = Camera đang dùng sẽ thay đổi sau khi ứng dụng gọi video ngắt kết nối.
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost = Khi không tìm thấy khuôn mặt
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-blur = Làm mờ toàn bộ hình ảnh
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-cover = Tắt video
# draft (F3): not yet confirmed by the maintainer
settings-face-lost-freeze = Dừng hình ở cảnh cuối
# draft (A4-6): not yet confirmed by the maintainer
settings-face-lost-as-is = Hiển thị nguyên trạng
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = Không dùng khi Kiểu che là “Tắt”
# draft (face-lost lines): not yet confirmed by the maintainer
settings-blur-detail = Khi không tìm thấy khuôn mặt, toàn bộ hình ảnh được làm mờ mạnh.
# draft (face-lost lines): not yet confirmed by the maintainer
settings-cover-detail = Khi không tìm thấy khuôn mặt, toàn bộ hình ảnh chuyển thành màu đen.
# draft (F3): not yet confirmed by the maintainer
settings-freeze-detail = Khi không thể che khuôn mặt, chẳng hạn khi bạn quay mặt đi quá xa, hình ảnh dừng ở cảnh cuối cùng còn được che.
# draft (A4-6): not yet confirmed by the maintainer
settings-as-is-detail = Ngay cả khi không tìm thấy khuôn mặt, hình ảnh vẫn được gửi đi nguyên trạng, không bị che.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-title = Hiển thị hình ảnh nguyên trạng khi không tìm thấy khuôn mặt?
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-body = Trong lúc không tìm thấy khuôn mặt, hình ảnh không bị che sẽ được gửi nguyên trạng đến ứng dụng họp.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } Trong lúc cửa sổ Garim được thu nhỏ, được đóng xuống khay hệ thống, hoặc đang hiển thị mục Cài đặt, Trợ giúp hay một màn hình mở từ mục Cài đặt, Garim không dùng cài đặt này: sau một lát, “Làm mờ toàn bộ hình ảnh” sẽ được dùng thay thế.
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-keep = Tiếp tục che
# draft (A4-6): not yet confirmed by the maintainer
confirm-as-is-show = Hiển thị nguyên trạng
# draft (A4-6): not yet confirmed by the maintainer
settings-margin = Phạm vi che
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-generous = Rộng
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-snug = Vừa khít
# draft (A4-6): not yet confirmed by the maintainer
settings-margin-very-generous = Rất rộng
settings-language = Language
# draft (A4-6): not yet confirmed by the maintainer
settings-language-system = Theo ngôn ngữ hệ thống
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
settings-language-note = Thay đổi sẽ có hiệu lực vào lần tới Garim được mở.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update = Tự động cập nhật
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-on = Bật
# draft (ADR-0029): not yet confirmed by the maintainer
settings-auto-update-off = Tắt
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = Garim tự tải xuống các phiên bản mới. Khi bạn mở cửa sổ Garim, Garim sẽ thông báo điều đó, rồi yêu cầu Windows cài đặt phiên bản mới.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
# draft (U4a): not yet confirmed by the maintainer
settings-story = Câu chuyện đằng sau Garim
