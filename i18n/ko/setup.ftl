# The setup view's steps, shown in place of the preview and the controls
# on first run (ui-spec section 4.1). One message per identifier in
# `window::setup_view::SETUP_IDS`.

setup-access-title = 카메라 사용을 허용해 주세요
setup-access-body = 허용하면 화면 속 얼굴에 마스크를 씌워 드려요.
setup-access-button = 시작하기

# The step label and the progress bar's accessible name.
# draft (FR-3): not yet confirmed by the maintainer
setup-step-1 = 1단계
# draft (FR-3): not yet confirmed by the maintainer
setup-step-2 = 2단계
# draft (FR-3): not yet confirmed by the maintainer
setup-progress-1 = 2단계 중 1단계
# draft (FR-3): not yet confirmed by the maintainer
setup-progress-2 = 2단계 중 2단계

# The frame shown while Garim Camera's state is not known yet, or while
# Garim waits for it to settle; `-update` while an update's replacement of
# Garim Camera is not finished.
setup-checking = Garim Camera를 준비하고 있어요. 잠시만 기다려 주세요.
setup-checking-update = 업데이트를 마무리하고 있어요. 잠시만 기다려 주세요.

# The Garim Camera step (macOS): one headline and sentence per screen; where the path in
# System Settings differs, `-15` is macOS 15 and later, `-14` macOS 14.
setup-install-title = 이제 마스크를 직접 쓰지 않아도 돼요
setup-install-body-15 = 먼저 Garim Camera를 설치해 주세요. 시스템 설정의 일반 > 로그인 항목 및 확장 프로그램 > 카메라 확장 프로그램에서 Garim Camera를 켜면 설치가 끝나요. '차단됨' 알림이 떠도 괜찮아요.
# draft (FR-3): not yet confirmed by the maintainer
setup-install-body-14 = 먼저 Garim Camera를 설치해 주세요. 시스템 설정의 개인정보 보호 및 보안 > 보안에서 Garim Camera를 허용하면 설치가 끝나요. '차단됨' 알림이 떠도 괜찮아요.
# draft (FR-3): not yet confirmed by the maintainer
setup-open-settings = 시스템 설정 열기
# draft (FR-3): not yet confirmed by the maintainer
setup-switch-on-title = Garim Camera가 아직 꺼져 있어요
# draft (FR-3): not yet confirmed by the maintainer
setup-switch-on-body-15 = 시스템 설정의 일반 > 로그인 항목 및 확장 프로그램 > 카메라 확장 프로그램에서 켜 주세요.
# draft (FR-3): not yet confirmed by the maintainer
setup-switch-on-body-14 = 시스템 설정의 개인정보 보호 및 보안 > 보안에서 허용해 주세요.
# draft (FR-3): not yet confirmed by the maintainer
setup-restart-garim-title = 가림을 다시 시작해 주세요
setup-restart-garim-body = Garim Camera는 켜졌어요. 가림을 다시 시작하면 돼요.
setup-restart = 다시 시작
# A restarted Garim still does not list Garim Camera: first the switch in
# System Settings, then (once it was seen off) quit and open again; on
# macOS 14 only the second, under the first headline.
# draft (FR-3): not yet confirmed by the maintainer
setup-still-missing-title = Garim Camera를 아직 찾지 못했어요
# draft (FR-3): not yet confirmed by the maintainer
setup-still-missing-body = 가림을 다시 시작했어요. 시스템 설정에서 Garim Camera를 껐다가 다시 켜 주세요.
# draft (FR-3): not yet confirmed by the maintainer
setup-reopen-title = 가림을 종료한 뒤 다시 열어 주세요
# draft (FR-3): not yet confirmed by the maintainer
setup-reopen-body = 그래도 Garim Camera를 찾지 못하면 Mac을 다시 시작해 주세요.
# draft (FR-3): not yet confirmed by the maintainer
setup-reopen-body-14 = 가림을 종료한 뒤 다시 열어 주세요. 그래도 찾지 못하면 Mac을 다시 시작해 주세요.
setup-restart-failed-body = 가림을 다시 시작하지 못했어요. 가림을 종료한 뒤 다시 열어 주세요.
# draft (FR-3): not yet confirmed by the maintainer
setup-quit = 가림 종료
# draft (FR-3): not yet confirmed by the maintainer
setup-restart-mac-title = Mac을 다시 시작해 주세요
# draft (FR-3): not yet confirmed by the maintainer
setup-restart-mac-body = 다시 시작하면 Garim Camera 설치가 끝나요.
# draft (FR-3): not yet confirmed by the maintainer
setup-move-title = 가림을 응용 프로그램 폴더로 옮겨 주세요
# draft (FR-3): not yet confirmed by the maintainer
setup-move-body = 옮긴 뒤 가림을 다시 열면 Garim Camera를 설치할 수 있어요.
# draft (FR-3): not yet confirmed by the maintainer
setup-blocked-title = 이 Mac에서는 설치할 수 없어요
# draft (FR-3): not yet confirmed by the maintainer
setup-blocked-body = 관리자가 Garim Camera 설치를 막아 두었어요.
# draft (FR-3): not yet confirmed by the maintainer
setup-failed-title = Garim Camera를 설치하지 못했어요
# draft (FR-3): not yet confirmed by the maintainer
setup-failed-body = 다시 시도해도 안 되면 가림을 다시 설치해 주세요.
# draft (FR-3): not yet confirmed by the maintainer
setup-try-again = 다시 시도
# draft (FR-3): not yet confirmed by the maintainer
setup-finding-title = Garim Camera를 찾고 있어요
# draft (FR-3): not yet confirmed by the maintainer
setup-finding-body = Garim Camera가 켜졌어요. 가림이 찾을 때까지 잠시만 기다려 주세요.
# draft (FR-3): not yet confirmed by the maintainer
setup-unreadable-title = Garim Camera의 상태를 확인하지 못했어요
# draft (FR-3): not yet confirmed by the maintainer
setup-unreadable-body = 잠시 뒤에 다시 시도해 주세요.
