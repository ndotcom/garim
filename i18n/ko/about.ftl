# The About screen (docs/ui-spec.md section 7.1, whose heading gives the
# Korean). One message per identifier in `window::about_view::ABOUT_IDS`.

about-title = 가림 정보
about-story = 가림을 만든 이야기

# The maker's note, ui-spec 7.1's text, one message per paragraph.
about-story-1 = 소개팅에서 만난 분이 계세요. 하루에 일곱 시간씩 화상 수업을 듣는데, 수업 내내 마스크를 쓰고 있다 보니 피부가 자꾸 상한다고 하시더라고요.
about-story-2 = 그 얘기를 듣고 참 안타까웠어요. 마스크를 직접 쓰지 않아도 화면에서는 쓴 것처럼 보이면 되지 않을까 싶어서 가림을 만들었어요.
about-story-3 = 같은 고민을 하는 분이 분명 더 계실 것 같아, 누구나 무료로 쓸 수 있게 했어요. 편하게 써 주세요.

about-author = 만든이
about-author-name = 윤성훈
about-author-line = 웹사이트와 응용프로그램 개발, 컨설팅을 하고 있어요. 개발 문의는 언제든 환영해요.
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
about-licences-note = 가림은 GNU General Public License 버전 3 또는 그 이후 버전으로 배포되고, 보증은 없어요. 가림에 포함된 다른 구성 요소는 각자의 라이선스를 따르고, 라이선스 전문은 가림과 함께 들어 있어요.
# The copyright line: the maintainer's own text. The year is part of the text; a later year is added, 2026 stays.
about-copyright = Copyright © 2026 Netwalk Studio
