<div align="center">

<img src="assets/icon/garim-256.png" width="128" alt="가림">

# 가림 (Garim)

가림은 웹캠 화면 속 얼굴을 마스크, 모자이크, 이모지로 가려 주고 배경도 바꿔
주는 macOS·Windows용 무료 프로그램이에요. 회의 앱과 브라우저에는
**Garim Camera**라는 카메라로 보여요.

가림은 보이는 모습을 위해 얼굴을 가려요. 익명을 지켜 주는 도구는 아니에요.

[English](README.md) | 한국어

[![Latest release](https://img.shields.io/github/v/release/ndotcom/garim)](https://github.com/ndotcom/garim/releases/latest)
[![Licence: GPL-3.0-or-later](https://img.shields.io/badge/licence-GPL--3.0--or--later-blue)](LICENSE)
[![Platforms: macOS, Windows](https://img.shields.io/badge/platforms-macOS%20%7C%20Windows-lightgrey)](#내려받기)

<a href="https://github.com/ndotcom/garim/releases/latest"><img src="docs/images/main-mask-ko.png" width="420" alt="화상 통화 중인 사람의 코와 입이 그려진 마스크로 가려진 가림 창"></a>

</div>

## 내려받기

| 시스템 | 파일 | 받는 곳 |
| --- | --- | --- |
| macOS 14 이상, Apple 실리콘 | `Garim-<버전>-macos-arm64.dmg` | [최신 릴리스](https://github.com/ndotcom/garim/releases/latest) |
| Windows 10 (21H2) 이상, x64 | `garim-<버전>-windows-x64-setup.exe` | [최신 릴리스](https://github.com/ndotcom/garim/releases/latest) |

파일마다 옆에 `.sha256` 체크섬 파일이 있어요. Linux용은 내놓지 않았어요.
<!-- pending: 0.1.0 published -->

<details>
<summary>macOS에 설치하기</summary>

1. 최신 릴리스에서 `.dmg` 파일과 그 `.sha256` 파일을 내려받아요. 두 파일이
   있는 폴더에서 `shasum -a 256 -c <파일 이름>.sha256`을 실행하면 `OK`가
   나와요.
   <!-- pending: 0.1.0 published -->
2. 디스크 이미지를 열고 Finder에서 가림을 응용 프로그램(Applications)
   폴더로 끌어다 놓아요. Garim Camera는 `/Applications`에서만 설치할 수
   있고, 다른 곳에서 실행한 가림은 스스로 업데이트하지 못해요. 그때는
   창에서 알려 드려요.
3. 가림을 열어요. 가림은 메뉴 막대에 있고 Dock 아이콘은 없어요. 설정
   안내가 먼저 Garim Camera를 켜 달라고 해요. macOS 15 이상에서는 시스템
   설정의 일반 > 로그인 항목 및 확장 프로그램 > 카메라 확장 프로그램,
   macOS 14에서는 개인정보 보호 및 보안 > 보안이에요. 이때 '차단됨' 알림이
   떠도 괜찮아요. 그다음 카메라 접근을 물어요.
4. 회의 앱이나 브라우저에서 카메라로 **Garim Camera**를 골라요.

</details>

이번 릴리스의 Windows 설치 프로그램은 아직 서명되지 않았어요.

<details>
<summary>Windows에 설치하기</summary>

1. 최신 릴리스에서 `-windows-x64-setup.exe` 파일과 그 `.sha256` 파일을
   내려받아요. PowerShell에서 `Get-FileHash <파일 이름>`이 보여 주는
   SHA-256이 체크섬 파일의 값과 같아야 해요.
   <!-- pending: 0.1.0 published -->
2. 설치 프로그램을 실행해요. 서명되지 않은 프로그램이라 Microsoft Edge와
   Windows가 네 번 확인을 받아요. 그 단계는 영문 README의
   [Install on Windows](README.md#download)에 있어요. 스마트 앱 컨트롤이
   켜져 있으면 Windows가 막아서 설치할 수 없어요.
   <!-- pending: restated for the published 0.1.0 file; Smart App Control's block not seen -->
   설치 프로그램은 관리자 권한을 요청하고, 가림을 `C:\Program Files\Garim`에
   컴퓨터 전체용으로 설치하고, Garim Camera를 등록해요. Microsoft Visual
   C++ 런타임이 없거나 오래됐으면 Microsoft에서 받아 설치하자고 해요. 버튼을
   누르기 전에는 아무것도 받지 않아요.
3. 시작 메뉴에서 가림을 열어요.
4. 회의 앱이나 브라우저에서 카메라로 **Garim Camera**를 골라요.

</details>

## 하는 일

<img src="docs/images/main-mask-ko.png" width="270" alt="가림 창: 마스크 방식">
<img src="docs/images/main-mosaic-ko.png" width="270" alt="가림 창: 모자이크 방식">
<img src="docs/images/main-emoji-ko.png" width="270" alt="가림 창: 이모지 방식">

**가리는 방식.** **마스크**는 얼굴 아래쪽 절반에 입체 마스크를 그려요.
마스크 종류는 **첫 번째**와 **두 번째**, 색상은 여섯 가지예요. **모자이크**는
얼굴을 **잘게**, **보통**, **크게** 픽셀로 덮어요. **이모지**는 여섯 가지
이모지나, 직접 고른 PNG·JPEG 그림인 **내 그림**으로 얼굴을 덮어요.

<img src="docs/images/main-background-ko.png" width="420" alt="사람 뒤의 배경이 그림으로 바뀐 가림 창">

**배경**은 **그대로**, **흐림**, **이미지** 중에서 골라요. 이미지는 24장이
들어 있어요.

<img src="assets/not-running/not-running.png" width="360" alt="가림 아이콘과 빗금 친 카메라: 가림이 실행 중이 아닐 때 앱이 보는 그림">

시작할 때, 카메라를 바꿀 때, 오류가 났을 때는 회색 화면을 보내고, 카메라
원본 화면은 보내지 않아요. 가림이 실행 중이 아닐 때 Garim Camera를 읽는 앱은
최대 10초 동안 회색 화면을, 그 뒤에는 글자 없이 가림 아이콘과 빗금 친
카메라를 봐요. macOS에서는 가림 창을 직접 한 번 열고 Garim Camera를 켜 두면,
가림이 꺼져 있을 때 앱이 Garim Camera를 여는 것만으로 가림이 시작돼요.

설정에서는 얼굴을 못 찾을 때의 동작, **가리는 범위**(**넉넉하게**, **딱
맞게**, **아주 넉넉하게**), 카메라, 언어, **자동 업데이트**를 고를 수 있어요.
**영상에서 얼굴을 못 찾을 때**는 다음 중 하나예요.

- **영상 전체를 흐리게 하기** (기본값)
- **영상을 끄기**: 검은 화면을 보내요.
- **마지막 장면에서 멈추기**: 얼굴이 가려졌던 마지막 장면에서 최대 1분
  멈추고, 그 뒤에는 영상을 꺼요.
- **그대로 보여주기**: 바꾸기 전에 한 번 묻고, 이 설정이 쓰이는 동안 창에서
  알려 드려요.

**언어.** 가림의 창은 시스템 언어를 따르고, 설정에서 다른 언어로 고정할 수
있어요. 영어와 한국어는 만든 사람이 직접 썼어요. 그 밖의 열 가지(독일어,
프랑스어, 스페인어, 브라질 포르투갈어, 폴란드어, 터키어, 인도네시아어, 러시아어,
우크라이나어, 일본어)는 기계가 만든 번역이고 원어민이 읽지 않았어요. 고칠 곳이 보이면
[이슈](https://github.com/ndotcom/garim/issues)나 풀 리퀘스트로 알려 주세요.
Windows 설치 프로그램도 같은 언어로 나오고, 인도네시아어만 영어로 나와요.

## 가림을 만든 이야기

소개팅에서 만난 분이 있는데, 저에게는 꼭 잘되고 싶은 소중한 분입니다. 얼마 전 하루에 일곱 시간씩 화상 수업을 들으면서 마스크를 계속 쓰고 있어야 해서 피부가 자꾸 상한다는 얘기를 들었어요.

해줄 수 있는 게 뭐가 있을까 고민하다가, 제가 할 줄 아는 건 결국 코드 짜는 일뿐이라 직접 만들게 되었습니다. 마스크를 쓰지 않아도 화면에서는 쓴 것처럼 보이면 조금이나마 편하시지 않을까 싶었거든요.

비슷한 고민을 하시는 분들도 많을 것 같아 누구나 무료로 쓰실 수 있게 열어두었습니다. 이용료 대신, 이 프로그램이 조금이라도 도움이 되셨다면 제가 그분과 예쁘게 잘될 수 있도록 잠시만 빌어주세요. 편하게 써 주시면 좋겠습니다.

## The Story Behind Garim

I recently went on a blind date with someone special—someone I really hope things work out with. Not long ago, she mentioned that wearing a mask through seven hours of video classes every day was really taking a toll on her skin.

I kept wondering what I could do to help. Since writing code is pretty much the only thing I’m good at, I decided to build this myself. I figured it might make things a little easier if it looked like you were wearing a mask on screen without actually having to put one on.

Knowing there are probably others dealing with the same problem, I decided to make it free for everyone. Instead of paying a fee, if this tool helps you out even a little, please take a moment to wish us luck. Enjoy!

## 가림이 하지 않는 일

- **얼굴 인식은 없어요.** 가림은 얼굴이 어디 있는지만 찾고, 누구인지는
  알아내지 않아요. '내 얼굴만 가리기' 같은 기능도 없어요.
- **네트워크를 쓰지 않아요.** 업데이트를 확인하고 내려받을 때만 예외예요
  ([Updates](docs/updates.md), 영문). 사용 통계는 보내지 않아요.
- **카메라 화면을 녹화하거나 저장하거나 보내지 않아요.** 설정과 업데이트
  파일 말고 가림이 쓰는 파일은 [Privacy](docs/privacy.md)(영문)에 있어요.
- **익명을 지켜 주는 도구가 아니에요.** 가림은 통화에서 보이는 모습을 위해
  얼굴을 가려요. 마스크에서는 눈이 보이고, 목소리와 이름은 그대로예요.

## 알아 두면 좋은 점

- 마스크는 눈을 가리지 않아요.
- 시작한 뒤에 나타난 얼굴은 가림이 꾸준히 찾은 뒤(약 3분의 1초)에 가려지기
  때문에, 잠깐 가려지지 않을 수 있어요.
- 마스크에서는 첫 마스크가 그려진 뒤로 흐림 상자를 그리지 않아요. 그 순간
  마스크가 없는 얼굴은 카메라에 보이는 그대로 나가요.
- 가림은 스스로 업데이트하고, 이 기능은 처음부터 켜져 있어요.
- 이번 릴리스의 Windows 설치 프로그램은 서명되지 않았어요.
- x64 PC와 Windows 10에서는 아직 가림을 실행해 보지 않았어요.
  <!-- pending: restated when an x64 PC has run the released files -->

더 보기 (영문): [All known limits](docs/known-limits.md) ·
[How covering works](docs/how-covering-works.md) ·
[Windows: what to know](docs/windows.md) · [Updates](docs/updates.md)

## 소스에서 빌드하기

가림은 Rust 워크스페이스예요(stable 툴체인, edition 2024).

```sh
cargo build --workspace
cargo nextest run --workspace --all-features   # 또는: cargo test --workspace
cargo lint                                      # clippy, all targets, -D warnings
```

macOS 앱 번들과 Garim Camera 확장은 `platform/macos/README.md`대로 빌드,
서명, 설치해요. 확장은 `/Applications`에 있는 서명된 앱에서만 실행돼요.
Windows 필터와 설치 프로그램은 `platform/windows/installer/README.md`대로
빌드해요.

## 문제 알리기

<https://github.com/ndotcom/garim/issues>에 이슈를 열어 주세요. 저장소가
공개되어 있으니 실제 사람이 나온 사진이나 영상은 붙이지 말아 주세요.

## 라이선스

가림은 GPL-3.0-or-later로 배포해요(`LICENSE`). 복사하거나 옮겨 온 코드와
에셋은 `THIRD_PARTY.md`에, 번들 모델과 그 라이선스는 `models/`와
`models/MANIFEST.toml`에 있어요. 가림의 설정 > 오픈소스 라이선스에서도 볼
수 있어요. `docs/images/`의 그림은 스톡 사진으로 만들었고 GPL-3.0-or-later가
아니에요. 그 조건은 [`docs/images/SOURCES.md`](docs/images/SOURCES.md)에
있어요.
