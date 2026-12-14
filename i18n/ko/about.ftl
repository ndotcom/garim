# The three information screens Settings opens (가림을 만든 이유, 만든이,
# 버전) and Settings' licence row. One message per identifier in
# `window::info_view::ABOUT_IDS`.

# The maintainer's story, README.md's text under its heading, one message
# per paragraph.
about-readme-1 = 소개팅에서 만난 분이 있는데, 저에게는 꼭 잘되고 싶은 소중한 분입니다. 얼마 전 하루에 일곱 시간씩 화상 수업을 들으면서 마스크를 계속 쓰고 있어야 해서 피부가 자꾸 상한다는 얘기를 들었어요.
about-readme-2 = 해줄 수 있는 게 뭐가 있을까 고민하다가, 제가 할 줄 아는 건 결국 코드 짜는 일뿐이라 직접 만들게 되었습니다. 마스크를 쓰지 않아도 화면에서는 쓴 것처럼 보이면 조금이나마 편하시지 않을까 싶었거든요.
about-readme-3 = 비슷한 고민을 하시는 분들도 많을 것 같아 누구나 무료로 쓰실 수 있게 열어두었습니다. 이용료 대신, 이 프로그램이 조금이라도 도움이 되셨다면 제가 그분과 예쁘게 잘될 수 있도록 잠시만 빌어주세요. 편하게 써 주시면 좋겠습니다.

about-story = 가림을 만든 이야기

# The maker's note, ui-spec 7.1's text, one message per paragraph.
about-story-1 = 소개팅에서 만난 분이 계세요. 하루에 일곱 시간씩 화상 수업을 듣는데, 수업 내내 마스크를 쓰고 있다 보니 피부가 자꾸 상한다고 하시더라고요.
about-story-2 = 그 얘기를 듣고 참 안타까웠어요. 마스크를 직접 쓰지 않아도 화면에서는 쓴 것처럼 보이면 되지 않을까 싶어서 가림을 만들었어요.
about-story-3 = 같은 고민을 하는 분이 분명 더 계실 것 같아, 누구나 무료로 쓸 수 있게 했어요. 편하게 써 주세요.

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
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-checking = 새 버전을 확인하고 있어요…
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-latest = 최신 버전이에요
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-newer = 새 버전이 나왔어요: { $version } ({ $date })
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-failed = 확인하지 못했어요
# draft (ADR-0026): not yet confirmed by the maintainer
about-update-releases = 릴리스 페이지 열기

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
# draft (licences screen): not yet confirmed by the maintainer
licences-heading = 가림에 들어 있는 것
# A name.
licences-yunet = YuNet
# draft (licences screen): not yet confirmed by the maintainer
licences-yunet-purpose = 영상에서 얼굴을 찾아요
# A name.
licences-face-landmarks = MediaPipe Face Landmarker
# draft (licences screen): not yet confirmed by the maintainer
licences-face-landmarks-purpose = 마스크를 얼굴에 맞춰요
# A name.
licences-selfie-landscape = MediaPipe Selfie Segmenter (landscape)
# draft (licences screen): not yet confirmed by the maintainer
licences-selfie-landscape-purpose = 사람과 배경을 나눠요
# A name.
licences-selfie-multiclass = MediaPipe Selfie Multiclass
# draft (licences screen): not yet confirmed by the maintainer
licences-selfie-multiclass-purpose = 사람과 배경을 나눠요
# A name.
licences-onnx-runtime = ONNX Runtime
# draft (licences screen): not yet confirmed by the maintainer
licences-onnx-runtime-purpose = 모델을 실행해요
# A licence line in words; keep the identifier as it is.
# draft (licences screen): not yet confirmed by the maintainer
licences-onnx-runtime-licence = MIT, 포함된 구성 요소의 고지와 함께
# A name.
licences-pretendard = Pretendard
# draft (licences screen): not yet confirmed by the maintainer
licences-pretendard-purpose = 창의 글꼴이에요
# A name.
licences-noto-emoji = Noto Emoji
# draft (licences screen): not yet confirmed by the maintainer
licences-noto-emoji-purpose = 얼굴을 가리는 이모지예요
# A name.
licences-lucide = Lucide
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-purpose = 창의 아이콘이에요
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-lucide-licence = ISC, Feather에서 온 아이콘은 MIT
# A name.
licences-mediapipe = MediaPipe
# draft (licences screen): not yet confirmed by the maintainer
licences-mediapipe-purpose = 얼굴의 형태 정보와 이를 옮겨 쓴 코드예요
# A name.
licences-seed = SEED Design
# draft (licences screen): not yet confirmed by the maintainer
licences-seed-purpose = 창의 색, 글자, 간격이에요
# A name.
licences-fluent-pseudo = fluent-pseudo
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-purpose = 시험용 언어의 악센트예요
# A licence line in words; keep the identifiers as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-fluent-pseudo-licence = Apache-2.0 또는 MIT
# draft (licences screen): not yet confirmed by the maintainer
licences-photographs = 배경 사진
# The three titles are the picker's own (controls.ftl); keep them equal.
# draft (licences screen): not yet confirmed by the maintainer
licences-photographs-purpose = 배경 이미지의 거실 사진, 바다, 호수예요
# A licence line in words; keep "CC0 1.0" and "Wikimedia Commons" as they are.
# draft (licences screen): not yet confirmed by the maintainer
licences-photographs-licence = CC0 1.0 (Wikimedia Commons에 게시된 대로)
# A name.
licences-libdshowcapture = libdshowcapture
# draft (licences screen): not yet confirmed by the maintainer
licences-libdshowcapture-purpose = Windows 카메라 필터의 일부예요
# A name.
licences-splitmix = splitmix
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-purpose = Windows 카메라 필터의 일부예요
# draft (licences screen): not yet confirmed by the maintainer
licences-splitmix-licence = 퍼블릭 도메인
# A name.
licences-inno-setup = Inno Setup
# draft (licences screen): not yet confirmed by the maintainer
licences-inno-setup-purpose = 설치한 뒤 남는 제거 프로그램이에요
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries = 가림을 만드는 데 쓴 Rust 라이브러리
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-purpose = 이름과 라이선스 전문은 가림 릴리스에 함께 들어 있는 라이선스 페이지에 있어요
# draft (licences screen): not yet confirmed by the maintainer
licences-rust-libraries-licence = 각자의 라이선스
