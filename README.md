# 가림 (Garim)

> 단체 화상회의·온라인 강의에서 얼굴을 드러내고 싶지 않은 사람을 위한 무료 오픈소스 캠 필터.
> A free, open-source webcam filter that covers your face for people who do not want to show it bare in group video calls and online lectures.

**Status: research and planning.** No code yet. The research that drives every decision lives in this repository:

| Path | What it is |
| --- | --- |
| `reports/가림 캠 필터 공개코드 조사.md` | Consolidated research report (Korean): public models, crates, drivers, licenses, legal notes, architecture, roadmap |
| `reports/garim-research.html` | Visual summary of the report |
| `research_notes/` | Nine per-topic research notes with inline sources |
| `docs/adr/` | Architecture Decision Records (GPL-3.0-or-later, Rust core + native drivers, direct distribution) |
| `CLAUDE.md`, `.claude/` | Agent instructions, rules, skills, hooks for Claude Code |

## What Garim will do

- Detect the face and cover it with a 3D-shaded solid mask (white, beige, pink, blue, sky blue, black) or a blur, matched to the scene's lighting and colour tone.
- Remove or replace the background.
- Keep the cover on when the face is partially hidden, turned away or briefly lost. When the face cannot be found at all, the user chooses what is sent: strong blur (default), a solid frame or a chosen image, or the picture as is.
- Publish the result as a virtual camera that Zoom, Meet, Teams, Webex, Discord and browsers can select, on Windows, macOS and Linux.
- Wake only while an app reads the virtual camera, and sleep afterwards.
- Update itself from GitHub Releases, opt-in and signature-verified. No telemetry, no network otherwise, no face recognition.

## Planned stack

Rust host (capture, inference with `ort`/`tract`, tracking, cover policy, rendering, tray UI) with native virtual-camera drivers: a Swift Core Media I/O camera extension on macOS, a C++ DirectShow filter plus a Media Foundation virtual camera on Windows, and v4l2loopback/PipeWire on Linux.

## License

GPL-3.0-or-later. See `LICENSE`. Bundled model weights carry their own licenses under `models/`; copied third-party code is listed in `THIRD_PARTY.md`.
