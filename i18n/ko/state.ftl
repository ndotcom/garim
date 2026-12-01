# The main window's state view (docs/ui-spec.md sections 3 and 4), in the
# specification's own words. `$app` is an application's name; no particle
# that depends on its final consonant follows it, so any name reads right.

## Badges

state-badge-face-covered = 얼굴 가리는 중
state-badge-face-covered-with-app = 얼굴 가리는 중 · { $app }
state-badge-resting = 쉬는 중
state-badge-setup-needed = 설정 필요
state-badge-normal-camera = 일반 카메라 사용 중
state-badge-normal-camera-with-app = 일반 카메라 사용 중 · { $app }
# draft (M6): not yet confirmed by the maintainer
state-badge-looking-for-face = 얼굴을 찾는 중
state-badge-looking-for-face-with-app = 얼굴을 찾는 중 · { $app }

## Strips

state-strip-normal-camera = { $app }에는 얼굴이 그대로 보이고 있어요
state-strip-face-lost-blurred = 얼굴을 못 찾아서 화면을 흐리게 했어요
state-strip-face-lost-solid = 얼굴을 못 찾아서 단색 화면을 보내고 있어요
state-strip-face-lost-image = 얼굴을 못 찾아서 배경 이미지를 보내고 있어요
state-strip-face-lost-as-is = 얼굴을 못 찾아서 화면이 그대로 나가고 있어요

## Camera permission panel

state-panel-permission-title = 카메라 권한이 꺼져 있어요
# macOS wording; per-system text is decided with the window task (Firefox selects with PLATFORM(), Chromium keeps per-system strings)
state-panel-permission-body = 시스템 설정에서 가림의 카메라 사용을 켜 주세요

## Actions

state-action-open-camera-settings = 카메라 설정 열기
state-action-how-to-switch = 바꾸는 방법
