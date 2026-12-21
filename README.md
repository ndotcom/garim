# 가림 (Garim)

## 가림을 만든 이야기

소개팅에서 만난 분이 있는데, 저에게는 꼭 잘되고 싶은 소중한 분입니다. 얼마 전 하루에 일곱 시간씩 화상 수업을 들으면서 마스크를 계속 쓰고 있어야 해서 피부가 자꾸 상한다는 얘기를 들었어요.

해줄 수 있는 게 뭐가 있을까 고민하다가, 제가 할 줄 아는 건 결국 코드 짜는 일뿐이라 직접 만들게 되었습니다. 마스크를 쓰지 않아도 화면에서는 쓴 것처럼 보이면 조금이나마 편하시지 않을까 싶었거든요.

비슷한 고민을 하시는 분들도 많을 것 같아 누구나 무료로 쓰실 수 있게 열어두었습니다. 이용료 대신, 이 프로그램이 조금이라도 도움이 되셨다면 제가 그분과 예쁘게 잘될 수 있도록 잠시만 빌어주세요. 편하게 써 주시면 좋겠습니다.

## The Story Behind Garim

I recently went on a blind date with someone special—someone I really hope things work out with. Not long ago, she mentioned that wearing a mask through seven hours of video classes every day was really taking a toll on her skin.

I kept wondering what I could do to help. Since writing code is pretty much the only thing I’m good at, I decided to build this myself. I figured it might make things a little easier if it looked like you were wearing a mask on screen without actually having to put one on.

Knowing there are probably others dealing with the same problem, I decided to make it free for everyone. Instead of paying a fee, if this tool helps you out even a little, please take a moment to wish us luck. Enjoy!

**Status: in development; no release yet.** Garim builds and runs from source on macOS (Apple silicon), and signed test builds have been rehearsed there. The first release, 0.1.0, is for macOS. Windows follows it: its code and checks are in this repository. Linux work is paused; its code stays and keeps building.

## What it does today

- Finds the faces in the camera picture and covers each of them (with two exceptions), in one of three styles: a health mask (the eyes stay visible), a mosaic, or an emoji. With the health mask, faces are blurred until Garim places its first mask; after that a face it cannot mask (a third person, someone who has just come into the picture, a face turned far aside) shows without one, and nothing is blurred in its place. Faces in view when Garim starts are covered at once, and so is any face that appears before Garim has seen one steadily, also after the camera has stalled for a moment. A face that appears later, such as someone sitting down beside you, is covered once Garim has seen it steadily for about a third of a second; until then it may show, and a face Garim sees only now and then may not be covered at all (under the health mask a frame that shows it may stand for up to 11 seconds). This keeps covers off hands and things that look like a face for a moment. There is no "only my face" mode.
- Keeps the cover on when a face is partly hidden, turned away or briefly lost (with the health mask, after its first mask, a face whose mask cannot be placed may be shown on a stopped picture for up to 11 seconds, or 1 second when other faces are masked, and then shows unless its mask fits again; a face that comes back after more than half a second out of view shows until its mask is placed). When a person is there but no face can be found (or only a face Garim has not yet seen steadily), the user's setting decides what is sent: a strong blur (the default), a black frame, the last covered frame held still, or the picture as is. An error never shows the uncovered picture.
- Publishes the result as a virtual camera, Garim Camera, that Zoom, Meet, Teams and browsers can select.
- Sits in the menu bar, works only while an app reads the camera or its own window is open, and sleeps afterwards.
- No face recognition, no telemetry, nothing stored: it finds where a face is, never whose it is, and frames never leave the machine.

Garim covers faces for how its user looks in front of others. It is not an anonymity tool.

## Being built for 0.1.0

- A background effect: blur, or a picture behind the person.
- A second mask shape.
- Updates on macOS: Garim checks GitHub Releases, verifies the signed release data and the new app's code signature, and installs by itself. This is the only time it uses the network, and it can be switched off.

## How it is made

A Rust host (capture, detection with ONNX Runtime through `ort`, tracking, the cover policy, rendering, the menu-bar app) with native virtual-camera drivers: a Swift Core Media I/O camera extension on macOS and a C++ DirectShow filter on Windows.

| Path | What it is |
| --- | --- |
| `crates/` | The Rust workspace |
| `platform/` | The macOS camera extension and release scripts, the Windows filter and installer, the Linux helper |
| `models/` | Bundled model files, each with its licence and model card |
| `docs/adr/` | Architecture Decision Records |
| `docs/roadmap.md` | What was done and what is next |
| `reports/`, `research_notes/` | The research behind the decisions |
| `CLAUDE.md`, `.claude/` | Instructions and rules for the coding agents that build Garim |

## License

GPL-3.0-or-later. See `LICENSE`. Bundled model weights carry their own licenses under `models/`; copied third-party code is listed in `THIRD_PARTY.md`.
