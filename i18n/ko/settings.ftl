# The Settings screen (docs/ui-spec.md section 7). One message per
# identifier in `window::settings_view::SETTINGS_IDS`.

# draft (A4-6): not yet confirmed by the maintainer
settings-title = 설정
# draft (camera picker): not yet confirmed by the maintainer
settings-camera = 카메라
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default = 기본 카메라
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-default-named = 기본 카메라 ({ $name })
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-absent = { $name } · 연결되지 않음
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-unnamed = 이름 없는 카메라
# draft (camera picker): not yet confirmed by the maintainer
settings-camera-note-in-use = 지금 쓰는 카메라는 화상 앱이 연결을 끝낸 뒤에 바뀌어요
settings-face-lost = 영상에서 얼굴을 못 찾을 때
settings-face-lost-blur = 영상 전체를 흐리게 하기
settings-face-lost-cover = 영상을 끄기
settings-face-lost-freeze = 마지막 장면에서 멈추기
settings-face-lost-as-is = 그대로 보여주기
# draft (covering off): not yet confirmed by the maintainer
settings-face-lost-off-note = 가리는 방식이 비활성인 동안에는 쓰이지 않아요
settings-blur-detail = 얼굴을 찾을 수 없으면 전체를 강하게 흐리게 만들어요.
settings-cover-detail = 얼굴을 찾을 수 없으면 영상 통째로 검은색으로 바꿔요.
settings-freeze-detail = 너무 옆을 보는 등 얼굴 가리기가 안 되는 상황일 때는 얼굴이 마지막으로 가려졌던 장면으로 잠시 멈춰요.
settings-as-is-detail = 얼굴을 찾을 수 없어도 지금 영상 그대로 나가요.
confirm-as-is-title = 얼굴을 못 찾으면 영상을 그대로 보여줄까요?
confirm-as-is-body = 얼굴을 찾지 못하는 동안에는 얼굴이 가려지지 않은 영상이 회의 앱에 그대로 나가요.
# draft (windows, not shown): not yet confirmed by the maintainer
confirm-as-is-body-windows = { confirm-as-is-body } 가림 창을 최소화했거나, 닫아서 트레이에 둔 동안, 그리고 설정이나 도움말, 설정에서 연 화면을 띄워 둔 동안에는 이 설정이 쓰이지 않아요. 그때는 곧 '영상 전체를 흐리게 하기'가 대신 쓰여요.
confirm-as-is-keep = 가린 채로 두기
confirm-as-is-show = 그대로 보여주기
settings-margin = 가리는 범위
settings-margin-generous = 넉넉하게
settings-margin-snug = 딱 맞게
settings-margin-very-generous = 아주 넉넉하게
settings-language = Language
settings-language-system = 시스템 언어 따르기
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
settings-language-note = 다음에 가림을 열 때 바뀌어요.
# 자동 업데이트 (ADR-0029), shown on macOS and Windows (not on Linux).
settings-auto-update = 자동 업데이트
settings-auto-update-on = 켜기
settings-auto-update-off = 끄기
# Under the group, on Windows only: how Garim updates by itself there.
# draft (update on Windows): not yet confirmed by the maintainer
settings-auto-update-windows = 가림이 새 버전을 스스로 받아요. 창을 열면 알려 드린 뒤 Windows에 설치를 요청해요.
# The first of the list's last four rows, and the title of the screen it
# opens; the other three are named in about.ftl.
settings-story = 가림을 만든 이유
