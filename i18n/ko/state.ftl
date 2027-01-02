# The main window's state view (docs/ui-spec.md sections 3 and 4), in the
# specification's own words. `$app` is an application's name; no particle
# that depends on its final consonant follows it, so any name reads right.

## Badges

state-badge-face-covered = 얼굴 가리는 중
state-badge-face-covered-with-app = 얼굴 가리는 중 · { $app }
state-badge-resting = 쉬는 중
# draft (camera's end): not yet confirmed by the maintainer
state-badge-previewing = 미리보기 중
# draft (camera's end): not yet confirmed by the maintainer
state-badge-closing-camera = 카메라를 닫는 중
# draft (camera's end): not yet confirmed by the maintainer
state-badge-camera-not-released = 카메라를 놓지 못함
state-badge-setup-needed = 설정 필요
state-badge-normal-camera = 일반 카메라 사용 중
state-badge-normal-camera-with-app = 일반 카메라 사용 중 · { $app }
state-badge-looking-for-face = 얼굴을 찾는 중
state-badge-looking-for-face-with-app = 얼굴을 찾는 중 · { $app }
state-badge-stopped = 멈춤
state-badge-preparing = 준비 중
state-badge-preparing-with-app = 준비 중 · { $app }
state-badge-no-person = 사람 없음
state-badge-no-person-with-app = 사람 없음 · { $app }
state-badge-cannot-cover = 가리기 안 됨
state-badge-other-feeder = 다른 프로그램 영상
state-badge-not-connected = 연결 안 됨
state-badge-check-camera = 카메라 확인
# draft (K2c): not yet confirmed by the maintainer
state-badge-no-camera = 카메라 없음
# draft (camera picker): not yet confirmed by the maintainer
state-badge-chosen-camera-absent = 카메라 확인
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering = 얼굴 안 가리는 중
# draft (covering off): not yet confirmed by the maintainer
state-badge-not-covering-with-app = 얼굴 안 가리는 중 · { $app }

## Strips

state-strip-normal-camera = { $app }에는 얼굴이 그대로 보이고 있어요
state-strip-face-lost-blurred = 얼굴을 못 찾아서 영상을 흐리게 했어요
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-face-lost-blurred-no-tray = 얼굴을 못 찾았어요. 가림 아이콘이 시스템 트레이에 있는지 확인되지 않는 동안에는 영상을 흐리게 해요
state-strip-face-lost-solid = 얼굴을 못 찾아서 검은 영상을 보내고 있어요
state-strip-face-lost-frozen = 얼굴을 못 찾아서 마지막 영상을 멈춰 보내고 있어요
state-strip-face-lost-as-is = 얼굴을 못 찾아서 영상이 그대로 나가고 있어요
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-standing = 지금은 마스크를 씌울 수 없어서 마지막 영상을 보내고 있어요
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-blurred = 아직 마스크를 씌우지 못해서 얼굴을 흐리게 가렸어요
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unavailable = 마스크 방식을 쓸 수 없어서 얼굴을 흐리게 가렸어요
# draft (mask hold): not yet confirmed by the maintainer
state-strip-mask-unmasked = 지금 마스크를 씌우지 못한 얼굴이 그대로 보이고 있어요
# draft (tray not confirmed): not yet confirmed by the maintainer
state-strip-off-not-in-effect-no-tray = 가리는 방식이 비활성이지만, 가림 아이콘이 시스템 트레이에 있는지 확인되지 않는 동안에는 적용되지 않아요
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-blur = 배경을 준비하고 있어서 영상 전체를 흐리게 했어요
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-image = 배경을 준비하고 있어서 배경 이미지만 보내고 있어요
# draft (background): not yet confirmed by the maintainer
state-strip-background-waiting-solid = 배경을 준비하고 있어서 단색 영상만 보내고 있어요
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-blur = 배경 효과를 쓸 수 없어서 영상 전체를 흐리게 했어요
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-image = 배경 효과를 쓸 수 없어서 배경 이미지만 보내고 있어요
# draft (background): not yet confirmed by the maintainer
state-strip-background-unavailable-solid = 배경 효과를 쓸 수 없어서 단색 영상만 보내고 있어요
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-large = 15MB보다 큰 그림은 쓸 수 없어요
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-too-wide = 한 변이 4096픽셀보다 긴 그림은 쓸 수 없어요
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-unreadable = 이 파일은 PNG나 JPEG 그림으로 읽을 수 없어요
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-empty = 이 그림에는 그릴 부분이 없어요
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-kept = 내 그림을 저장하지 못해서 쓰지 않았어요
# draft (own picture): not yet confirmed by the maintainer
state-strip-own-not-removed = 내 그림 파일을 지우지 못했어요
state-strip-own-missing = 내 그림을 찾을 수 없어요. 다시 골라 주세요
state-strip-own-covers-little = 내 그림이 얼굴을 다 가리지 못해요
state-strip-as-is-not-sent = 얼굴을 못 찾았어요. 지금 설정으로는 영상이 그대로 나가요
state-strip-as-is-last-sent = 가림이 멈췄어요. 회의 앱에 얼굴이 그대로 보이는 마지막 영상이 남아 있을 수 있어요
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-sent = 가리는 방식이 비활성이라 얼굴을 가리지 않고 보내고 있어요
# draft (covering off): not yet confirmed by the maintainer
state-strip-not-covering-not-sent = 가리는 방식이 비활성이에요. 얼굴을 가리지 않아요
state-strip-stopped = 영상을 보내지 못하고 있어요
# draft (detector given up): not yet confirmed by the maintainer
state-strip-stopped-cannot-cover = 얼굴을 가릴 수 없어서 카메라를 껐어요
# draft (capture process): not yet confirmed by the maintainer
state-strip-stopped-not-started = 가림이 카메라를 열 준비를 하지 못했어요. 다시 시도하거나, 가림을 종료한 뒤 다시 열어 주세요
state-strip-cannot-cover = 얼굴 가리기를 시작하지 못해서 빈 영상을 보내고 있어요
state-strip-other-feeder = 다른 프로그램이 Garim Camera에 영상을 보내고 있어요. 가림의 영상이 아니에요
state-strip-not-feeding = Garim Camera에 영상을 보내지 못하고 있어요. 회의 앱에는 나가지 않아요
state-strip-cannot-open-camera = 카메라를 열 수 없어요. 다른 앱이 쓰고 있거나 연결이 끊겼어요
# draft (camera silent): not yet confirmed by the maintainer
state-strip-camera-silent = 카메라에서 가림이 쓸 수 있는 영상이 오지 않아요
# draft (K2c): not yet confirmed by the maintainer
state-strip-no-camera = 연결된 카메라가 없어요. 카메라를 연결한 뒤 다시 시도를 눌러 주세요
# draft (A4-7): not yet confirmed by the maintainer
state-strip-camera-format = 이 카메라의 영상 형식은 가림이 쓸 수 없어요
state-strip-cover-not-started = 얼굴 가리기를 시작하지 못했어요. 카메라는 켜지 않았어요
state-strip-camera-access-asking = 카메라 사용을 허용하면 바로 시작해요
# draft (camera picker): not yet confirmed by the maintainer
state-strip-chosen-camera-absent = 고른 카메라를 찾을 수 없어요. 연결하거나 다른 카메라를 골라 주세요
# draft (camera's end): not yet confirmed by the maintainer
state-strip-camera-not-released = 가림이 카메라를 놓지 못했어요. 가림을 종료하면 풀려요
# draft (FR-1): not yet confirmed by the maintainer
state-strip-guide = 회의 앱의 카메라 설정에서 Garim Camera를 골라 주세요
# draft (not in Applications): not yet confirmed by the maintainer
state-strip-cannot-update = 이 가림은 스스로 업데이트할 수 없어요. 설정의 버전 화면에서 방법을 볼 수 있어요
# draft (update on Windows): not yet confirmed by the maintainer
state-strip-update-not-installed = 업데이트가 설치되지 않았어요. 설정의 버전 화면에서 방법을 볼 수 있어요
# draft (a11y): not yet confirmed by the maintainer
state-strip-close = 안내 닫기

## Camera permission panel

# Worded per system: `$system` is macos, windows or linux. Linux's wording is
# the default variant, so an unknown value never claims a permission switch
# exists.

state-panel-permission-title =
    { $system ->
        [macos] 카메라 권한이 꺼져 있어요
        [windows] 카메라 권한이 꺼져 있어요
       *[linux] 카메라를 열 권한이 없어요
    }
# draft (K2b2a-1): the macos variant's second sentence
state-panel-permission-body =
    { $system ->
        [macos] 시스템 설정에서 가림의 카메라 사용을 켜 주세요. 켠 뒤에는 가림을 종료했다가 다시 열어 주세요
        [windows] 설정에서 데스크톱 앱의 카메라 사용을 켜 주세요
       *[linux] 이 계정이 카메라를 쓸 수 있는지 확인해 주세요
    }

## Actions

state-action-open-camera-settings = 카메라 설정 열기
state-action-how-to-switch = 바꾸는 방법
state-action-try-again = 다시 시도
# draft (camera picker): not yet confirmed by the maintainer
state-action-choose-camera = 카메라 선택
