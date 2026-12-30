# The three information screens Settings opens (가림을 만든 이유, 만든이,
# 버전) and Settings' licence row. One message per identifier in
# `window::info_view::ABOUT_IDS`.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph.
about-readme-1 = 소개팅에서 만난 분이 있는데, 저에게는 꼭 잘되고 싶은 소중한 분입니다. 얼마 전 하루에 일곱 시간씩 화상 수업을 들으면서 마스크를 계속 쓰고 있어야 해서 피부가 자꾸 상한다는 얘기를 들었어요.
about-readme-2 = 해줄 수 있는 게 뭐가 있을까 고민하다가, 제가 할 줄 아는 건 결국 코드 짜는 일뿐이라 직접 만들게 되었습니다. 마스크를 쓰지 않아도 화면에서는 쓴 것처럼 보이면 조금이나마 편하시지 않을까 싶었거든요.
about-readme-3 = 비슷한 고민을 하시는 분들도 많을 것 같아 누구나 무료로 쓰실 수 있게 열어두었습니다. 이용료 대신, 이 프로그램이 조금이라도 도움이 되셨다면 제가 그분과 예쁘게 잘될 수 있도록 잠시만 빌어주세요. 편하게 써 주시면 좋겠습니다.

about-author = 만든이
about-name-label = 이름
# The maintainer's name in the one form they gave, the same in every
# language.
about-author-name = 윤성훈(Sunghoon Yoon)
about-nickname-label = 닉네임
about-nickname = N.com
about-author-line = 웹사이트와 응용프로그램 개발, 컨설팅을 하고 있어요. 개발 문의는 언제든 환영해요.
# A name, the same in every language.
about-github = GitHub
about-homepage = 홈페이지
about-email = 이메일
about-version = 버전

# The update check (ADR-0026; ui-spec 7.1). The number stands after the
# sentence: a particle on it would have to change with its last digit.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-check = 지금 확인
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-sentence = 누르면 GitHub에 새 버전이 있는지 한 번 물어봐요. 이때 GitHub와 인증서를 확인해 주는 곳은 이 컴퓨터의 IP 주소를, 네트워크의 이름 서버는 어느 사이트를 묻는지를 알 수 있어요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-sentence-automatic = 가림은 하루에 한 번쯤 GitHub에 새 버전이 있는지 물어봐요. 이때 GitHub와 인증서를 확인해 주는 곳은 이 컴퓨터의 IP 주소를, 네트워크의 이름 서버는 어느 사이트를 묻는지를 알 수 있어요. 설정에서 끌 수 있어요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-update-not-automatic = 이 가림은 스스로 확인하지 않아요.
# draft (not in Applications): not yet confirmed by the maintainer
about-update-cannot-here = 이 가림은 스스로 업데이트할 수 없어요. 가림을 종료하고, 내려받은 Garim 디스크 이미지를 열어 거기 있는 가림을 응용 프로그램 폴더로 끌어 옮긴 뒤(이미 있으면 바꾸기) 거기서 다시 여세요.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = 새 버전을 확인하고 있어요…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = 최신 버전이에요
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = 새 버전이 나왔어요: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = 확인하지 못했어요
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-cannot-read = 이 가림은 업데이트 정보를 읽기에는 너무 오래됐어요. 릴리스 페이지를 확인해 주세요.
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = 릴리스 페이지
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-sentence = 가림은 무엇을 했는지 시간과 함께 기록해요. 사진은 들어가지 않아요. 문제를 알릴 때 이 폴더의 파일이 도움이 돼요.
# draft (ADR-0032): not yet confirmed by the maintainer
about-log-folder-open = 로그 폴더 열기

# The install of a newer version (ADR-0029). The version stands after a
# colon, never before a particle.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-now = 지금 설치
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-mac = 새 버전이 나왔어요: { $version }. 이 Mac에서는 가림이 설치할 수 없어요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-camera-off = 새 버전이 나왔어요: { $version }. Garim Camera를 켜면 설치할 수 있어요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-cannot-change = 새 버전이 나왔어요: { $version }. 이 위치의 가림은 바꿀 수 없어요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-not-this-copy = 새 버전이 나왔어요: { $version }. 이 가림은 새 버전을 설치할 수 없어요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-offered = 새 버전이 나왔어요: { $version }. 지금 설치를 누르면 받아서 설치해요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-downloading = 새 버전을 받고 있어요: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-automatic = 새 버전을 받았어요: { $version }. 가림 창을 닫아 두고 카메라를 쓰는 앱이 없으면 가림이 설치를 시도해요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready = 새 버전을 받았어요: { $version }. 지금 설치를 누르면 설치해요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-at-opening = 새 버전을 받았어요: { $version }. 지금 설치를 누르면 설치해요. 누르지 않아도 다음에 가림 창을 열 때 가림 카메라를 쓰는 프로그램이 없으면 가림이 알린 뒤 설치를 시도해요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-ready-held = 새 버전을 받았어요: { $version }. 카메라를 쓰는 앱이 있어서 지금은 설치할 수 없어요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-installing = 설치하고 있어요: { $version }
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again-automatic = 설치하지 못했어요: { $version }. 가림을 다시 시작하면 가림이 다시 시도해요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-again = 설치하지 못했어요: { $version }. 가림을 다시 시작한 뒤에 다시 설치할 수 있어요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-failed-by-hand = 설치하지 못했어요: { $version }. 릴리스 페이지에서 받아 주세요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-again = 새 버전을 받지 못했어요: { $version }. 나중에 가림이 다시 시도해요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-press = 새 버전을 받지 못했어요: { $version }. 지금 설치를 누르면 다시 받아요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-fetch-failed-by-hand = 새 버전을 받지 못했어요: { $version }. 릴리스 페이지에서 받아 주세요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-install-leaving = 이 화면을 벗어나면 설치를 멈춰요.
# The pressed install on Windows: the line in place of the install state's
# own while the installer runs or after it ended.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-waiting = 가림이 설치 프로그램을 시작하고 있어요. Windows가 승인을 물어봐요.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-stayed = 가림 카메라를 쓰는 프로그램이 있어서 가림은 열린 채로 있고, 설치 프로그램은 설치하지 않고 끝나요.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-reader = 가림 카메라를 쓰는 프로그램이 있어요. 그 프로그램을 닫은 뒤 설치하세요.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-refused = 업데이트를 설치하지 못했어요. 가림을 종료하고 릴리스 페이지의 설치 프로그램을 실행하세요. 가림 카메라를 쓰는 프로그램이 있으면 먼저 닫으세요.
# draft (update on Windows): not yet confirmed by the maintainer
about-setup-not-installed = 업데이트가 설치되지 않았어요.
# What the installer said became of the update, once, when it started Garim
# again; $version is the running version.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-installed = 가림이 { $version } 버전으로 업데이트됐어요.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-in-use = 가림 카메라를 쓰는 프로그램이 있어서 업데이트를 설치하지 못했어요.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-failed = 업데이트가 끝나지 않았어요. 릴리스 페이지의 설치 프로그램을 실행하세요.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-outcome-unknown = 업데이트가 끝나지 않았어요.
# The row over the preview before Garim installs an update by itself on
# Windows, and its button.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice = { $version } 버전을 곧 설치해요.
# draft (update on Windows): not yet confirmed by the maintainer
about-update-notice-skip = 이 버전 건너뛰기
# The last window, shown when an update left no Garim at its path.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-title = 가림을 다시 설치해 주세요
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-body = 업데이트를 마치지 못했어요. 릴리스 페이지에서 가림을 받아 다시 설치해 주세요. 이 창을 닫으면 가림이 종료돼요.
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-title = 업데이트가 중단됐어요
# draft (ADR-0029): not yet confirmed by the maintainer
about-last-unknown-body = 가림이 그대로 있을 수도 있고 없을 수도 있어요. 가림이 시작되지 않으면 릴리스 페이지에서 받아 다시 설치해 주세요. 이 창을 닫으면 가림이 종료돼요.

# The licences row (ui-spec 7.1). The licence keeps its English name, the
# name it bears itself.
# draft (licences row): not yet confirmed by the maintainer
about-licences = 오픈소스 라이선스
# draft (licences row): not yet confirmed by the maintainer
about-licences-note = 가림은 GNU General Public License 버전 3 또는 그 이후 버전으로 배포되고, 보증은 없어요. 가림에 포함된 다른 구성 요소는 각자의 라이선스를 따라요.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio

# The licence screen the row opens. A work's name is its own and the same
# in every language; the licence names and the attribution lines are
# quotations kept in the code. The address enters as an argument; no
# particle follows it directly.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-terms = 가림은 자유 소프트웨어예요. GNU General Public License 버전 3 또는 그 이후 버전에 따라 누구나 나누고 고쳐 쓸 수 있고, 보증은 없어요.
# draft (licences screen): not yet confirmed by the maintainer
licences-notice-texts = 아래 구성 요소는 각자의 라이선스를 따라요. 가림의 라이선스 전문은 가림과 함께 들어 있어요. GNU General Public License는 { $address } 에서도 볼 수 있어요.
# The link to the licence's full text: the maintainer's own words.
licences-full-text-link = GPL 전문 보기
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = 가림에 들어 있는 것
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
licences-onnx-runtime-licence = MIT, 포함된 구성 요소의 고지와 함께
# A name.
licences-pretendard = Pretendard JP
# A name.
licences-noto-emoji = Noto Emoji
# A name.
licences-lucide = Lucide
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC, Feather에서 온 아이콘은 MIT
# A name.
licences-mediapipe = MediaPipe
# A name.
licences-seed = SEED Design
# A name.
licences-fluent-pseudo = fluent-pseudo
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 또는 MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds = 기본 배경 이미지
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-backgrounds-licence = OpenAI 이미지 생성으로 만든 이미지예요. 저작권이 미치는 범위에서 GPL-3.0-or-later
# A name.
licences-libdshowcapture = libdshowcapture
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = 퍼블릭 도메인
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = 가림을 만드는 데 쓴 Rust 라이브러리
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = 각자의 라이선스

# The full text's screen: its title is the licence's own name, the same in
# every language.
licence-text-title = GNU General Public License
