### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The main window's state view (docs/ui-spec.md sections 3 and 4): the
# badge on the preview, the strip along its bottom edge, the panel and the
# action. One message per identifier in `view_model::STATE_IDS`.
# `$app` is an application's name as the system reports it; it is never
# translated. English is the source and the fallback language.

## Badges

state-badge-face-covered = Đang che khuôn mặt
# draft (M6): not yet confirmed by the maintainer
state-badge-face-covered-with-app = Đang che khuôn mặt · { $app }
state-badge-resting = Đang nghỉ
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = Đang xem trước
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = Đang đóng camera
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = Garim vẫn giữ camera
state-badge-setup-needed = Cần thiết lập
state-badge-normal-camera = Đang dùng camera thường
# draft (M6): not yet confirmed by the maintainer
state-badge-normal-camera-with-app = Đang dùng camera thường · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = Đang tìm khuôn mặt
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face-with-app = Đang tìm khuôn mặt · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-stopped = Đã dừng
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing = Đang chuẩn bị
# draft (M6): not yet confirmed by the maintainer
state-badge-preparing-with-app = Đang chuẩn bị · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person = Không có ai trong hình
# draft (M6): not yet confirmed by the maintainer
state-badge-no-person-with-app = Không có ai trong hình · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-cannot-cover = Không che được
# draft (M6): not yet confirmed by the maintainer
state-badge-other-feeder = Hình ảnh của ứng dụng khác
# draft (M6): not yet confirmed by the maintainer
state-badge-not-connected = Chưa kết nối
# draft (A4-7): not yet confirmed by the maintainer
state-badge-check-camera = Kiểm tra camera
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = Không có camera
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = Kiểm tra camera
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = Không che khuôn mặt
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = Không che khuôn mặt · { $app }

## Strips

# draft (M6): not yet confirmed by the maintainer
state-strip-normal-camera = Khuôn mặt bạn đang hiện ra mà không bị che trong { $app }
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-blurred = Không tìm thấy khuôn mặt nên hình ảnh đang được làm mờ
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = Không tìm thấy khuôn mặt. Hình ảnh vẫn được làm mờ chừng nào Garim chưa xác nhận được biểu tượng của mình có trong khay hệ thống
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-solid = Không tìm thấy khuôn mặt nên một hình ảnh màu đen đang được gửi đi
# draft (F3): not yet confirmed by the maintainer
state-strip-face-lost-frozen = Không tìm thấy khuôn mặt nên hình ảnh cuối cùng đang được gửi đi ở trạng thái dừng hình
# draft (M6): not yet confirmed by the maintainer
state-strip-face-lost-as-is = Không tìm thấy khuôn mặt nên hình ảnh đang được gửi đi nguyên trạng
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = Hiện không thể vẽ khẩu trang nên hình ảnh cuối cùng đang được gửi đi ở trạng thái dừng hình
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = Khuôn mặt chưa được vẽ khẩu trang nên đang được làm mờ
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = Không dùng được kiểu “Khẩu trang” nên các khuôn mặt đang được làm mờ
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = Lúc này một khuôn mặt chưa được vẽ khẩu trang nên vẫn đang hiện ra
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = Kiểu che là “Tắt”, nhưng cài đặt này không có hiệu lực chừng nào Garim chưa xác nhận được biểu tượng của mình có trong khay hệ thống
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = Phông nền đang được chuẩn bị nên toàn bộ hình ảnh đang được làm mờ
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = Phông nền đang được chuẩn bị nên chỉ có ảnh phông nền đang được gửi đi
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = Phông nền đang được chuẩn bị nên chỉ có một hình ảnh một màu đang được gửi đi
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = Hiệu ứng phông nền không chạy được nên toàn bộ hình ảnh đang được làm mờ
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = Hiệu ứng phông nền không chạy được nên chỉ có ảnh phông nền đang được gửi đi
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = Hiệu ứng phông nền không chạy được nên chỉ có một hình ảnh một màu đang được gửi đi
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = Không dùng được ảnh lớn hơn 15 MB
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = Không dùng được ảnh có một cạnh dài hơn 4096 pixel
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = Không đọc được tệp này dưới dạng ảnh PNG hoặc JPEG
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = Ảnh này không có gì để vẽ
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = Không lưu được ảnh của bạn nên ảnh không được dùng
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = Không xóa được bản sao ảnh của bạn
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-missing = Không tìm thấy ảnh của bạn. Hãy chọn lại ảnh
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-covers-little = Ảnh của bạn không che hết khuôn mặt
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-not-sent = Không tìm thấy khuôn mặt. Giả sử có ứng dụng đang dùng Garim Camera, thì với cài đặt hiện tại hình ảnh sẽ được gửi đi nguyên trạng
# draft (M6): not yet confirmed by the maintainer
state-strip-as-is-last-sent = Garim đã dừng. Ứng dụng họp có thể vẫn đang hiển thị hình ảnh cuối cùng của bạn, với khuôn mặt không bị che
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = Kiểu che là “Tắt” nên các khuôn mặt đang được gửi đi mà không bị che
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = Kiểu che là “Tắt”. Các khuôn mặt không bị che
# draft (M6): not yet confirmed by the maintainer
state-strip-stopped = Garim hiện không gửi video
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = Không thể che khuôn mặt nên camera đã được tắt
# draft (M6): not yet confirmed by the maintainer
state-strip-cannot-cover = Không thể bắt đầu che khuôn mặt nên một hình ảnh trống đang được gửi đi
# draft (M6): not yet confirmed by the maintainer
state-strip-other-feeder = Một ứng dụng khác đang cấp hình ảnh cho Garim Camera. Đây không phải hình ảnh của Garim
# draft (M6): not yet confirmed by the maintainer
state-strip-not-feeding = Garim không thể gửi hình ảnh đến Garim Camera. Không có gì đang được gửi đến các ứng dụng họp
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cannot-open-camera = Không mở được camera. Có thể một ứng dụng khác đang dùng camera, hoặc camera đã bị ngắt kết nối
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = Camera không cung cấp hình ảnh mà Garim dùng được
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = Không có camera nào được kết nối. Hãy kết nối một camera, rồi nhấn “Thử lại”
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = Garim không dùng được định dạng hình ảnh của camera này
# draft (A4-7): not yet confirmed by the maintainer
state-strip-cover-not-started = Không thể bắt đầu che khuôn mặt. Garim đã không bật camera
# draft (K2b2b): not yet confirmed by the maintainer
state-strip-camera-access-asking = Garim sẽ bắt đầu ngay khi bạn cho phép truy cập camera
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = Không tìm thấy camera bạn đã chọn. Hãy kết nối camera đó hoặc chọn camera khác
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = Garim không giải phóng được camera. Nếu bạn thoát Garim, camera sẽ được giải phóng
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = Chọn Garim Camera trong cài đặt camera của ứng dụng họp
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = Bản Garim này không thể tự cập nhật. Màn hình “Phiên bản” trong mục “Cài đặt” cho biết cần làm gì
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = Bản cập nhật chưa được cài đặt. Màn hình “Phiên bản” trong mục “Cài đặt” cho biết cần làm gì
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = Đóng thông báo

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

# draft (M6): not yet confirmed by the maintainer
state-panel-permission-title =
    { $system ->
        [macos] Quyền truy cập camera đang tắt
        [windows] Quyền truy cập camera đang tắt
       *[linux] Không có quyền mở camera
    }
# draft (M6, and K2b2a-1: the macos variant's second sentence): not yet confirmed by the maintainer
state-panel-permission-body =
    { $system ->
        [macos] Hãy bật quyền truy cập camera cho Garim trong Cài đặt hệ thống. Sau đó hãy thoát Garim rồi mở lại
        [windows] Hãy bật quyền truy cập camera cho các ứng dụng trên máy tính trong ứng dụng Cài đặt
       *[linux] Hãy kiểm tra xem tài khoản của bạn có được phép dùng camera không
    }

## Actions

# draft (M6): not yet confirmed by the maintainer
state-action-open-camera-settings = Mở cài đặt camera
# draft (M6): not yet confirmed by the maintainer
state-action-how-to-switch = Cách chuyển
# draft (A4-7): not yet confirmed by the maintainer
state-action-try-again = Thử lại
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = Chọn camera
