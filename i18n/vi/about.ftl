### Machine-made translation, not read by a native speaker. Corrections are welcome.

# The three information screens Settings opens (The story behind Garim,
# Made by, Version) and Settings' licence row. One message per identifier
# in `window::info_view::ABOUT_IDS`. English is the source and the
# fallback language.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph; keep its typographic dash and apostrophe.
about-readme-1 = Gần đây tôi đi xem mắt và gặp một người đặc biệt—tôi thật lòng mong mọi chuyện giữa chúng tôi sẽ suôn sẻ. Cách đây không lâu, cô ấy kể rằng ngày nào cũng phải đeo khẩu trang suốt bảy tiếng học trực tuyến khiến da cô ấy bị tổn thương nhiều.
about-readme-2 = Tôi cứ băn khoăn mãi không biết mình có thể làm gì để giúp. Vì viết code gần như là việc duy nhất tôi giỏi, tôi quyết định tự tay làm ra công cụ này. Tôi nghĩ nếu trên màn hình trông như đang đeo khẩu trang mà không cần đeo thật thì mọi chuyện có lẽ sẽ dễ chịu hơn một chút.
about-readme-3 = Nghĩ rằng chắc hẳn còn nhiều người cũng gặp vấn đề tương tự, tôi quyết định để mọi người dùng miễn phí. Thay vì trả phí, nếu công cụ này giúp ích cho bạn dù chỉ một chút, xin hãy dành chút thời gian chúc tôi và cô ấy may mắn. Chúc bạn dùng vui vẻ!

# draft (A4-6): not yet confirmed by the maintainer
about-author = Tác giả
# draft (U4a): not yet confirmed by the maintainer
about-name-label = Tên
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
# draft (U4a): not yet confirmed by the maintainer
about-nickname-label = Biệt danh
about-nickname = N.com
# draft (A4-6): not yet confirmed by the maintainer
about-author-line = Tôi làm website, ứng dụng và tư vấn. Luôn sẵn lòng nhận các yêu cầu phát triển.
# A name, the same in every language.
about-github = GitHub
# draft (A4-6): not yet confirmed by the maintainer
about-homepage = Trang chủ
# draft (A4-6): not yet confirmed by the maintainer
about-email = Email
# draft (A4-6): not yet confirmed by the maintainer
about-version = Phiên bản

# The update check (ADR-0026; ui-spec 7.1). Shown only when a key is
# compiled in. The sentence says what a press reveals; keep it whole.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = Kiểm tra ngay
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = Nhấn nút này sẽ hỏi GitHub một lần xem có phiên bản mới hơn không. GitHub và các dịch vụ xác nhận chứng chỉ của GitHub có thể thấy địa chỉ IP của máy tính này, còn máy chủ tên miền của mạng có thể thấy trang web nào được hỏi.
# The sentence while Garim also asks by itself (ADR-0029; macOS, the
# setting on). It replaces the one above; keep it whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = Khoảng mỗi ngày một lần, Garim hỏi GitHub xem có phiên bản mới hơn không. GitHub và các dịch vụ xác nhận chứng chỉ của GitHub có thể thấy địa chỉ IP của máy tính này, còn máy chủ tên miền của mạng có thể thấy trang web nào được hỏi. Bạn có thể tắt tính năng này trong mục Cài đặt.
# Information under the sentence when this copy does not check by itself.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = Bản Garim này không tự kiểm tra.
# Information under the sentence while this copy, by where it runs, cannot
# update itself (macOS), with what to do; keep it whole.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = Bản Garim này không thể tự cập nhật. Hãy thoát Garim, mở ảnh đĩa Garim bạn đã tải xuống, kéo Garim từ đó vào thư mục Ứng dụng (thay thế bản đang có ở đó), rồi mở Garim từ thư mục đó.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = Đang kiểm tra bản cập nhật…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = Bạn đang dùng phiên bản mới nhất
# The version and the release date enter as arguments, shown as given.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = Đã có phiên bản mới: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = Không kiểm tra được
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = Bản Garim này quá cũ để đọc thông tin cập nhật. Hãy xem trang phát hành.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = Trang phát hành
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = Garim ghi nhật ký những việc đã làm, kèm thời gian và không có hình ảnh nào. Khi bạn báo cáo sự cố, các tệp trong thư mục này sẽ giúp ích.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = Mở thư mục nhật ký

# The install of a newer version (ADR-0029): one line at a time in the
# result line's place, and the button under it. Each line names the version
# after a colon, as an argument shown as given. The "-automatic" lines are
# shown only while Garim installs by itself; keep each line whole.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = Cài đặt ngay
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = Đã có phiên bản mới: { $version }. Garim không thể cài đặt phiên bản này trên máy Mac này.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = Đã có phiên bản mới: { $version }. Có thể cài đặt phiên bản này sau khi Garim Camera được bật.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = Đã có phiên bản mới: { $version }. Không thể thay đổi Garim ở vị trí hiện tại.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = Đã có phiên bản mới: { $version }. Bản Garim này không thể cài đặt phiên bản mới.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = Đã có phiên bản mới: { $version }. Nhấn “Cài đặt ngay” để tải xuống và cài đặt phiên bản này.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = Đang tải xuống phiên bản mới: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = Đã tải xuống phiên bản mới: { $version }. Khi cửa sổ Garim đã đóng và không có ứng dụng nào đang dùng camera, Garim sẽ thử cài đặt phiên bản này.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = Đã tải xuống phiên bản mới: { $version }. Nhấn “Cài đặt ngay” để cài đặt phiên bản này.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = Đã tải xuống phiên bản mới: { $version }. Nhấn “Cài đặt ngay” để cài đặt phiên bản này. Nếu không, vào lần tới cửa sổ Garim được mở mà không có ứng dụng nào đang dùng Garim Camera, Garim sẽ báo cho bạn rồi thử cài đặt phiên bản này.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = Đã tải xuống phiên bản mới: { $version }. Hiện có ứng dụng đang dùng camera nên chưa thể cài đặt phiên bản này.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = Đang cài đặt phiên bản { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = Không cài đặt được phiên bản { $version }. Khi Garim được khởi động lại, Garim sẽ thử lại.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = Không cài đặt được phiên bản { $version }. Sau khi Garim được khởi động lại, có thể cài đặt lại phiên bản này.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = Không cài đặt được phiên bản { $version }. Vui lòng tải xuống từ trang phát hành.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = Không tải xuống được phiên bản mới: { $version }. Garim sẽ thử lại sau.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = Không tải xuống được phiên bản mới: { $version }. Nhấn “Cài đặt ngay” để thử lại.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = Không tải xuống được phiên bản mới: { $version }. Vui lòng tải xuống từ trang phát hành.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = Rời khỏi màn hình này sẽ dừng việc cài đặt phiên bản mới.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = Garim đang khởi chạy trình cài đặt. Windows sẽ hỏi bạn có đồng ý không.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = Có ứng dụng đang dùng Garim Camera, nên Garim vẫn mở và trình cài đặt sẽ dừng mà không cài đặt gì.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = Có ứng dụng đang dùng Garim Camera. Hãy đóng ứng dụng đó rồi cài đặt bản cập nhật.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = Không cài đặt được bản cập nhật. Hãy thoát Garim và chạy trình cài đặt từ trang phát hành; nếu có ứng dụng đang dùng Garim Camera, hãy đóng ứng dụng đó trước.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = Bản cập nhật chưa được cài đặt.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = Garim đã được cập nhật lên { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = Không cài đặt được bản cập nhật vì lúc đó có ứng dụng đang dùng Garim Camera.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = Bản cập nhật chưa hoàn tất. Hãy chạy trình cài đặt từ trang phát hành.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = Bản cập nhật chưa hoàn tất.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = Sắp cài đặt phiên bản { $version }.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = Bỏ qua
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = Vui lòng cài đặt lại Garim
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = Không thể hoàn tất bản cập nhật. Vui lòng tải Garim từ trang phát hành rồi cài đặt lại Garim. Garim sẽ thoát khi cửa sổ này được đóng.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = Bản cập nhật đã bị gián đoạn
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = Garim có thể vẫn còn ở vị trí cũ, cũng có thể không. Nếu Garim không khởi động, vui lòng tải Garim từ trang phát hành rồi cài đặt lại Garim. Garim sẽ thoát khi cửa sổ này được đóng.

# The licences row (ui-spec 7.1). Its value, the licence's SPDX id, comes
# from the crate's manifest and is not translated.
# draft (licences row): not yet confirmed by the maintainer
about-licences = Giấy phép nguồn mở
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = Garim được phát hành theo GNU General Public License, phiên bản 3 hoặc mới hơn, và không kèm bất kỳ bảo hành nào. Các thành phần đi kèm vẫn giữ giấy phép riêng của chúng.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens: the notice, on the licence's own sample
# notice, the link to the licence's full text, then what ships in Garim,
# one entry per work. A work's name is its own and the same in every
# language; the licence names and the attribution lines are quotations
# kept in the code, not here. The address enters as an argument and is
# shown as given.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = Garim là phần mềm tự do: bạn có thể chia sẻ và sửa đổi Garim theo các điều khoản của GNU General Public License, phiên bản 3 hoặc bất kỳ phiên bản nào mới hơn. Garim không kèm bất kỳ bảo hành nào.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = Các thành phần liệt kê dưới đây giữ giấy phép riêng của chúng. Văn bản giấy phép của Garim đi kèm với Garim; cũng có thể đọc GNU General Public License tại { $address }.
# draft (licences screen): not yet confirmed by the maintainer
licences-full-text-link = Đọc toàn văn GPL
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = Những gì đi kèm Garim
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
licences-onnx-runtime-licence = MIT, kèm thông báo của các thành phần bên trong
# A name.
licences-pretendard = Pretendard
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC; MIT cho các biểu tượng từ Feather
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 hoặc MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = Ảnh phông nền mặc định
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = Được tạo bằng công cụ tạo ảnh của OpenAI; GPL-3.0-or-later, trong phạm vi chúng thuộc đối tượng của quyền tác giả
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = Phạm vi công cộng
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = Các thư viện Rust dùng để xây dựng Garim
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = Giấy phép riêng của từng thư viện

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License
