# The sentences of Garim's Windows installer (see en/installer.ftl): one
# line each, no attribute, no percent sign, no placeable except { $names }
# once in installer-in-use-named and installer-in-use-named-more. The app is
# "가림"; "Garim Camera" stays in Latin letters; "Garim" in Latin letters
# only where a sentence names the folder or the Start-menu entry as the
# system writes it.
# installer-needs-x64 and installer-needs-arm64, one per Setup, replace
# Inno Setup's own sentence for a computer that Setup refuses before it
# starts (the wrong processor, a 32-bit Windows, or a Windows older than
# the least it supports).

# draft (Windows installer): not yet confirmed by the maintainer
installer-no-close-applications = 가림 설치 프로그램은 다른 프로그램을 닫지 않아요. 프로그램을 닫게 하는 옵션(/CLOSEAPPLICATIONS)이나 설정 파일 없이 다시 실행해 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-garim = 가림이 열려 있어요. 트레이 아이콘에서 가림을 종료한 뒤에 다시 시도해 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named = Garim Camera를 쓰고 있는 프로그램: { $names }. 각 프로그램의 창을 모두 닫은 뒤에 다시 시도해 주세요. 이 안내가 다시 나오면 1분쯤 기다렸다가 다시 시도해 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-named-more = Garim Camera를 쓰고 있는 프로그램: { $names } 등. 각 프로그램의 창을 모두 닫은 뒤에 다시 시도해 주세요. 이 안내가 다시 나오면 1분쯤 기다렸다가 다시 시도해 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-other-account = 다른 계정의 프로그램이 Garim Camera를 쓰고 있어요. 그 계정에서 로그아웃하거나, 그 계정의 브라우저와 회의 앱을 닫은 뒤에 다시 시도해 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-in-use-generic = 가림이나, 열린 뒤에 카메라를 쓴 적이 있는 앱(브라우저나 회의 앱)이 아직 열려 있어요. 창을 모두 닫은 뒤에 다시 시도해 주세요. 이 안내가 다시 나오면 1분쯤 기다렸다가 다시 시도해 주세요. 다른 계정에서 가림이 실행 중일 수도 있어요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-downgrade = 더 새로운 버전의 가림이 이미 설치되어 있어요. 이 버전을 설치하려면 먼저 그 버전을 제거해 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-wrong-directory = 가림은 Program Files 안의 Garim 폴더에만 설치할 수 있어요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-directory-not-safe = Garim 폴더의 권한이 평소와 달라요. 폴더를 지운 뒤에 설치 프로그램을 다시 실행해 주세요.
# When a Setup for Arm is published, this sentence may name it.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-x64 = 가림 설치 프로그램은 인텔 또는 AMD 프로세서(x64)에서 실행되는 64비트 Windows 10 21H2 이상이 필요해요. 이 컴퓨터는 이 조건에 맞지 않아요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-needs-arm64 = 가림 Arm용 설치 프로그램은 Arm 프로세서(ARM64)에서 실행되는 Windows 11이 필요해요. 이 컴퓨터는 이 조건에 맞지 않아요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-registration-failed = 이 버전의 가림이 서명되지 않았다면 README를 확인해 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-settings-left = 설정은 그대로 남겨 두었어요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-finished-open-from-start = 시작 메뉴에서 Garim을 열어 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing = 가림을 쓰려면 Microsoft Visual C++ 런타임이 필요해요. Microsoft가 만든 무료 구성 요소인데, 이 컴퓨터에는 아직 없거나 오래된 버전이 있어요. 컴퓨터마다 한 번만 설치하면 돼요. 아래 주소에서 내려받아 설치한 뒤에 가림 설치 프로그램을 다시 실행해 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-button = 내려받아 설치하기
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-download-note = 위 주소의 Microsoft에서 Microsoft Visual C++ 런타임을 내려받아 설치해요. Microsoft의 소프트웨어이고 Microsoft의 약관을 따라요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-downloading = Microsoft에서 내려받는 중이에요...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-installing = Microsoft 설치 프로그램이 실행 중이에요...
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done = 런타임을 설치했어요. 계속하려면 설치를 눌러 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-done-restart = 런타임을 설치했어요. 설치를 눌러 계속한 뒤, 가림을 열기 전에 Windows를 다시 시작해 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-busy = 다른 설치가 진행 중이었거나 Microsoft 설치 프로그램이 닫혔어요. 잠시 뒤에 버튼을 다시 눌러 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-failed = 런타임을 내려받거나 설치하지 못했어요. 위 주소에서 직접 설치한 뒤에 설치를 눌러 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing = 아직 런타임이 설치되지 않았어요. 위의 버튼을 누르거나 위 주소에서 직접 설치한 뒤에 설치를 눌러 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-still-missing-manual = 아직 런타임이 설치되지 않았어요. 위 주소에서 직접 설치한 뒤에 설치를 눌러 주세요.
# draft (Windows installer): not yet confirmed by the maintainer
installer-runtime-missing-page = 가림을 쓰려면 Microsoft Visual C++ 런타임이 필요해요. Microsoft가 만든 무료 구성 요소인데, 이 컴퓨터에는 아직 없거나 오래된 버전이 있어요. 컴퓨터마다 한 번만 설치하면 돼요.
