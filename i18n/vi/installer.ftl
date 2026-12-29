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
installer-no-close-applications = Trình cài đặt Garim không đóng các ứng dụng khác. Hãy chạy lại mà không dùng tùy chọn (/CLOSEAPPLICATIONS) hoặc tệp cấu hình yêu cầu đóng chúng.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = Garim đang mở. Hãy thoát Garim từ biểu tượng của Garim trong khay hệ thống rồi thử lại.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Các ứng dụng đang dùng Garim Camera: { $names }. Hãy đóng tất cả cửa sổ của từng ứng dụng rồi thử lại. Nếu thông báo này vẫn hiện lại, hãy đợi một phút rồi thử lại.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Các ứng dụng đang dùng Garim Camera: { $names } và các ứng dụng khác. Hãy đóng tất cả cửa sổ của từng ứng dụng rồi thử lại. Nếu thông báo này vẫn hiện lại, hãy đợi một phút rồi thử lại.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = Một ứng dụng trong tài khoản khác đang dùng Garim Camera. Hãy đăng xuất tài khoản đó, hoặc đóng trình duyệt và các ứng dụng họp trong tài khoản đó, rồi thử lại.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = Garim, hoặc một ứng dụng đã dùng camera kể từ khi được mở (trình duyệt hoặc ứng dụng họp), vẫn đang mở. Hãy đóng tất cả cửa sổ của ứng dụng đó rồi thử lại. Nếu thông báo này vẫn hiện lại, hãy đợi một phút rồi thử lại. Garim cũng có thể đang chạy trong một tài khoản khác.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = Một phiên bản Garim mới hơn đã được cài đặt. Hãy gỡ cài đặt phiên bản đó trước để cài đặt phiên bản này.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = Garim chỉ có thể được cài đặt vào thư mục riêng của Garim trong Program Files.
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = Thư mục Garim có quyền truy cập bất thường. Hãy xóa thư mục đó rồi chạy lại trình cài đặt.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = Trình cài đặt Garim cần Windows 10 64 bit phiên bản 21H2 trở lên trên bộ xử lý Intel hoặc AMD (x64). Máy tính này không đáp ứng yêu cầu đó.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = Trình cài đặt Garim cho Arm cần Windows 11 trên bộ xử lý Arm (ARM64). Máy tính này không đáp ứng yêu cầu đó.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = Hãy xem tệp README nếu phiên bản Garim này chưa được ký.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = Các tùy chọn của bạn trong mục Cài đặt của Garim vẫn được giữ lại.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = Hãy mở Garim từ menu Bắt đầu.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = Garim cần thư viện runtime Microsoft Visual C++, một thành phần miễn phí do Microsoft phát triển mà máy tính này chưa có, hoặc đang có phiên bản cũ hơn. Mỗi máy tính chỉ cần cài đặt thư viện này một lần. Hãy tải xuống và cài đặt thư viện này từ địa chỉ bên dưới, rồi chạy lại trình cài đặt Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = Tải xuống và cài đặt
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = Nút này tải thư viện runtime Microsoft Visual C++ từ Microsoft, tại địa chỉ ở trên, rồi cài đặt thư viện đó. Đây là phần mềm của Microsoft và tuân theo các điều khoản của Microsoft.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Đang tải xuống từ Microsoft...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = Trình cài đặt của Microsoft đang chạy...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = Đã cài đặt thư viện runtime. Nhấn nút “Install” để tiếp tục.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = Đã cài đặt thư viện runtime. Nhấn nút “Install” để tiếp tục, và khởi động lại Windows trước khi mở Garim.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = Đã có một quá trình cài đặt khác đang chạy, hoặc trình cài đặt của Microsoft đã bị đóng. Hãy đợi một lát rồi nhấn lại nút.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = Không thể tải xuống hoặc cài đặt thư viện runtime. Hãy tự cài đặt thư viện này từ địa chỉ ở trên, rồi nhấn nút “Install”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = Thư viện runtime vẫn chưa được cài đặt. Hãy dùng nút ở trên, hoặc tự cài đặt thư viện này từ địa chỉ ở trên, rồi nhấn nút “Install”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = Thư viện runtime vẫn chưa được cài đặt. Hãy tự cài đặt thư viện này từ địa chỉ ở trên, rồi nhấn nút “Install”.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = Garim cần thư viện runtime Microsoft Visual C++, một thành phần miễn phí do Microsoft phát triển mà máy tính này chưa có, hoặc đang có phiên bản cũ hơn. Mỗi máy tính chỉ cần cài đặt thư viện này một lần.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-title = Trình cài đặt làm gì
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-subtitle = Hãy đọc phần này trước khi bất cứ thứ gì được cài đặt.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-files = Trình cài đặt cài Garim vào thư mục riêng của Garim trong Program Files và thêm Garim vào menu Bắt đầu, cho mọi người dùng của máy tính này.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-camera = Trình cài đặt đăng ký một camera tên là Garim Camera cho mọi người dùng của máy tính này. Khi đó, các ứng dụng liệt kê camera có thể hiển thị camera này.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-remove = Để gỡ bỏ tất cả những điều này, hãy gỡ cài đặt Garim khỏi danh sách ứng dụng đã cài đặt của Windows, trong Cài đặt > Ứng dụng. Thư mục chứa các tùy chọn của bạn trong mục Cài đặt của Garim vẫn được giữ lại.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-update = Khi bật tự động cập nhật (mặc định là bật), Garim hỏi GitHub xem có phiên bản mới hơn không, ngay sau khi khởi động và khoảng mỗi ngày một lần trong lúc chạy. Garim tự tải xuống phiên bản mới hơn và, sau khi thông báo trong cửa sổ của mình, khởi chạy trình cài đặt của phiên bản đó. Sau đó Windows sẽ hỏi bạn có cho phép không.
# draft (Windows installer): not yet confirmed by the maintainer
installer-does-privacy = Các yêu cầu này không mang thông tin gì về bạn hay máy tính này ngoài những gì mọi yêu cầu đều mang: GitHub thấy địa chỉ mạng của bạn, và một lần tải xuống cho thấy bản Garim này không phải bản mới nhất. Để tắt tất cả những điều này, hãy mở mục Cài đặt của Garim và tắt Tự động cập nhật. Tuyên bố về quyền riêng tư:
