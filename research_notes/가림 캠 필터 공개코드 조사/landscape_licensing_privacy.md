# Garim (가림) — Landscape, Licensing, Privacy-Law and Trust/UX Research Notes

Scope: competitive/prior-art landscape, model & virtual-camera-stack licensing, privacy/biometric law, platform ToS and proctoring, trust/UX requirements for a planned MIT-licensed freeware desktop app that covers the user's face (mask/blur/avatar) and replaces the background in a webcam stream on Windows/macOS/Linux. Research date: 2026-11-29. Method note: web search budget for this session was exhausted part-way through round 3; license facts below were verified directly from repository LICENSE files and the GitHub API where stated. Items I could not verify are listed under Gaps.

---

## A1. Commercial competitors / comparable products — do they already solve "hide my face in a call"?

### Takeaway
No mainstream commercial product today is positioned as a *privacy-first face-covering* virtual camera that works in any app: Snap Camera (the only widely used free cross-app face-filter tool) was killed in Jan 2023 with no stated reason beyond a web-strategy shift; the remaining tools are either background-only (XSplit VCam, ChromaCam, NVIDIA Broadcast, Camo), VTuber avatar tools (VTube Studio, Animaze), paid "presenter" tools (Airtime/mmhmm), or built-in meeting-platform effects (Zoom avatars, Meet/Webex/Teams blur) that are platform-specific, admin-controllable, hardware-gated, and (Zoom realistic avatars) watermarked. The gap Garim targets — a free, open, platform-agnostic, fail-safe face cover — is real.

### Cited Findings
**Snap Camera (discontinued)**
- Snap Camera stopped working on January 25, 2023; Snap "did not say why"; its only statement (to a creator on Twitter) was that it was "adjusting our web-based investments for the AR creator & developer community to focus on expanding access to Camera Kit for Web", pointing users to Snapchat for Web (Chrome/Edge only). The app launched in 2018 for Windows and Mac and worked with Skype, YouTube, Hangouts, Zoom. — [TechCrunch](https://techcrunch.com/2023/01/05/snap-is-shutting-down-its-desktop-camera-app-that-allows-users-to-apply-filters-during-video-calls)
- The shutdown coincided with Snap laying off ~20% of staff and closing several small divisions. — [TechRadar](https://www.techradar.com/news/snap-is-closing-its-zoom-video-filter-tool)
- Snap's own community thread lists the user-suggested replacements as OBS Studio, ManyCam, XSplit VCam and the built-in OS camera app (none of which offer Snap-style face lenses). — [Snap Community](https://community.snap.com/snapar/discussion/2166/what-are-the-possible-alternatives-now-that-snapcamera-has-been-shut-down)
- Third-party "Snap Camera alternative" pages note unofficial community workarounds that revive old installers with self-hosted servers ("technical, unofficial, and require trusting a custom setup"); closest face-filter replacements named are FilterOnMe and SplitCam. — [Streamfog](https://streamfog.com/beauty/snap-camera-alternative/); [AlternativeTo Snap Camera](https://alternativeto.net/software/snap-camera/)

**Background-only virtual cameras**
- XSplit VCam: background blur/replace/removal virtual camera, "works with every video conferencing tool"; freemium (watermark on free tier per user comments; ~$70 full), not compatible with Safari web camera apps. — [XSplit VCam buy page](https://www.xsplit.com/vcam/buy); [XSplit support](https://support.xsplit.com/en/article/getting-started-with-xsplit-vcam-1f0rcnh); [AlternativeTo](https://alternativeto.net/software/xsplit/)
- ChromaCam: Windows-only background removal, freemium (~$50 unlock per user comment). ManyCam: rated 3.4/5 (27 reviews) on G2, weakest of group in 2026 roundups. NVIDIA Broadcast: free, proprietary, requires an RTX GPU; consistently top-ranked for AI effects in 2026 roundups. — [AlternativeTo XSplit VCam](https://alternativeto.net/software/xsplit/); [G2 ManyCam vs vMix](https://www.g2.com/compare/manycam-vs-vmix); [Gitnux 2026 roundup](https://gitnux.org/best/ai-webcam-software/) (aggregator; treat rankings loosely)
- Camo (Reincubate; also distributed as "Razer Camo"): privacy option is a *blur* ("cloaks your surroundings with a diffused image effect"), plus background replacement and face tracking; no face-hiding mode. — [Razer Camo](https://www.razer.com/mena-en/software/camo); [Reincubate Camo 2 launch](https://reincubate.com/blog/launching-camo-2)
- Insta360 Link 2/2C: hardware "Privacy Mode" (lens faces down 10 s or physical switch) and an "Insta360 Virtual Camera" with virtual background, whiteboard, makeup — hardware-bound. — [Insta360 Privacy Mode](https://onlinemanual.insta360.com/link/en-us/operating-tutorials/function-mode/privacy-mode); [Insta360 Virtual Camera](https://onlinemanual.insta360.com/link2/en-us/faq/functions/virtualcamera)
- mmhmm rebranded to Airtime on April 23–24, 2025; "Airtime Camera" (virtual camera with lighting, backgrounds, name boxes) initially $20 one-time, now only within a $10/mo (annual) or $12/mo subscription. — [TechCrunch](https://techcrunch.com/2025/04/24/evernote-founders-video-startup-mmhmm-becomes-airtime-launches-new-products); [Airtime blog](https://www.airtime.com/blog/mmhmm-becomes-airtime)

**OS-level effects**
- Windows Studio Effects: built into Windows, runs only on NPU devices (full set needs Copilot+ PC with >40 TOPS; background blur / portrait blur / eye contact / auto-framing on lesser NPUs); supports third-party cameras; "might have a significant effect on performance and battery life". No face-hiding effect listed. — [Microsoft Support](https://support.microsoft.com/en-us/windows/ai/ai-features/windows-studio-effects)
- Apple Continuity Camera effects: not covered by my searches (gap).

**Meeting-platform built-ins**
- Zoom (blog dated July 1, 2026): avatar types = Realistic (AI from photo), Stylized, Cartoon (works camera-off, lower HW needs), Animal (Win/macOS/iOS). "Admins control avatar availability at the account, group, or user level"; realistic/stylized avatars "include built-in authentication and liveness detection" and "A visible watermark makes it clear to participants when someone is using a realistic or stylized avatar"; "feature availability varies by plan and region". — [Zoom blog: avatars](https://www.zoom.com/en/blog/avatars/)
- Zoom community (Oct 2026): avatars/video filters/Studio Effects missing entirely on an M1 Mac Zoom Workplace client for some users — availability varies by device/account. — [Zoom Community](https://community.zoom.com/meetings-2/3d-animal-avatars-video-filters-studio-effects-missing-on-m1-mac-82613)
- Google Meet visual effects: blur, replace (custom/AI/immersive), styles/filters, "Portrait touch-up, Studio makeup, Studio lighting, Studio look, Framing" (edition-dependent); no avatars or face masks; needs WebGL, Chrome M114+/Firefox 110+/Edge 114+/Safari 16.4+; devices with ≤4 cores get cloud processing (limited to certain Workspace editions/regions); availability "depends on … settings from Google Workspace admins". — [Google Meet Help](https://support.google.com/meet/answer/10058482)
- Webex: blur/preset/custom backgrounds in calls, meetings and webinars; 8 GB RAM, 2 GB VRAM for dGPU, 8+ cores for non-Intel/AMD/Apple CPUs; "Administrators determine which blur and background options users see"; no face filters/avatars/masks. — [Webex Help](https://help.webex.com/en-us/article/0p4gb1)
- Microsoft Teams: avatars GA for M365 Business/Enterprise since May 2023; Microsoft Mesh retired December 1, 2025 (Immersive space view, Mesh web/PC/Quest apps) replaced by "immersive events" where participants join as avatars. — [TechCrunch 2023](https://techcrunch.com/2023/05/23/microsoft-brings-avatars-to-teams-enterprise-customers-to-spruce-up-meetings); [Microsoft Mesh adoption page](https://adoption.microsoft.com/en-us/mesh/); [Computerworld](https://www.computerworld.com/article/4100319/microsoft-retires-mesh-app-launches-immersive-spaces-for-teams.html)
- Naver Works (Korea): background blur / virtual background / screen filter available in video calls ("화면 효과") and in the pre-join preview; requires Naver Works Core plan; up to 200 participants. No avatar/face mask found. — [Naver Works Help: 음성·영상통화](https://help.worksmobile.com/kr/message/voice-video-call/); [Naver Works 화상 회의 체크리스트](https://help.worksmobile.com/ko/tips/virtual-meeting-checklist/)

### Inferences
- Every built-in effect is (a) per-platform, (b) admin-disable-able, (c) often hardware-/plan-gated, and (d) absent for attendee roles that cannot send video anyway. A generic virtual camera sidesteps (a)–(c), which is Garim's structural advantage; but it inherits virtual-camera detection/whitelisting risk (see B4).
- The Snap Camera void (free, cross-app, face-level effects) has been filled only by niche freemium tools (FilterOnMe, SplitCam) or avatar/VTuber tools; none is open-source or privacy-positioned.
- Zoom's watermark + liveness policy for realistic avatars signals that platforms treat face replacement as a deception risk; Garim's "obviously a cover" (mask/blur, not a deepfake) positioning avoids that policy conflict.

### Gaps
- Apple Continuity Camera effects, Logi Tune/Logitech G HUB virtual camera, Krisp video features, Animaze/FaceRig status, VTube Studio price/terms, Classum, KakaoWork and Gooroomee video-effect features: not reached before the search budget ran out.
- Current Teams avatar availability for Education tenants, and whether Meet effects are available on Workspace for Education: not stated in fetched docs.
- No head-to-head benchmark of VCam/ChromaCam/ManyCam/NVIDIA Broadcast exists in the sources found (only aggregator rankings).

---

## A2. Open-source prior art — what exists, under which license, and what it lacks

### Takeaway
Open-source pieces exist for every layer (face detection, segmentation, virtual camera, avatars) but no single project combines a *face cover* + background replacement + cross-platform virtual camera under a permissive license; the strongest building blocks compatible with MIT are MediaPipe (Apache-2.0 code and model cards), YuNet (MIT), CenterFace (MIT, used by deface), BackgroundMattingV2 (MIT), MODNet/U²-Net (Apache-2.0), softcam (MIT, Windows); the virtual-camera kernel/driver layer on Linux is GPL-2.0 (v4l2loopback/akvcam) and OBS is GPL-2.0.

### Cited Findings
License/stars/last push verified via GitHub API (search endpoint) and raw LICENSE files on 2026-11-29:
| Project | License (verified) | Stars | Last push | Notes |
|---|---|---|---|---|
| google-ai-edge/mediapipe | Apache-2.0 | 37,920 | 2026-11-26 | Framework; model cards for Selfie Segmentation and BlazeFace (short range) state "LICENSED UNDER Apache License, Version 2.0" — [Selfie Seg model card PDF](https://storage.googleapis.com/mediapipe-assets/Model%20Card%20MediaPipe%20Selfie%20Segmentation.pdf); [BlazeFace model card PDF](https://storage.googleapis.com/mediapipe-assets/MediaPipe%20BlazeFace%20Model%20Card%20(Short%20Range).pdf). Image Segmenter task ships selfie (256×256 / 144×256 landscape), hair, multiclass (face skin etc.), DeepLab-v3 models for Web/Android/iOS/Python — [MediaPipe docs](https://developers.google.com/edge/mediapipe/solutions/vision/image_segmenter) |
| emilianavt/OpenSeeFace | BSD-2-Clause | 2,119 | 2026-09-18 | "The code and models are distributed under the BSD 2-clause license"; trained on LS3D-W, WFLW, MPIIGaze, UnityEyes, WIDER FACE plus non-redistributable custom data; a tracking library (UDP output), no virtual camera/face cover — [OpenSeeFace README](https://github.com/emilianavt/OpenSeeFace). A commentary notes "much of the data used by OpenSeeFace comes with serious restrictions on commercial use" — [Pipedot](https://pipedot.org/700DK) |
| floe/backscrub | Apache-2.0 | 748 | 2023-01-04 | Linux-only (v4l2loopback), default model is the *Google Meet person segmentation* model (needs a MediaPipe custom op); README has "no statement about model licensing"; tested on Ubuntu 18.04/20.04; effectively stale — [backscrub README](https://github.com/floe/backscrub) |
| fangfufu/Linux-Fake-Background-Webcam | GPL-3.0 | 1,702 | 2026-02-24 | Uses MediaPipe selfie segmentation (moved from BodyPix for speed); v4l2loopback or akvcam; needs `exclusive_caps=1` for Zoom/Chrome; Secure Boot may block modules — [LFBW README](https://github.com/fangfufu/Linux-Fake-Background-Webcam) |
| locaal-ai/obs-backgroundremoval (ex royshil/occ-ai) | GPL-3.0 (LICENSE © 2025 Roy Shilkrot) | n/a (API 403) | — | OBS plugin; license history: switched to GPLv2 in v0.5.15 (#201), current LICENSE file is GPLv3 — [LICENSE](https://github.com/locaal-ai/obs-backgroundremoval/blob/main/LICENSE); [OBS forum resource](https://obsproject.com/forum/resources/background-removal-virtual-green-screen-low-light-enhance.1260/updates) |
| webcamoid/webcamoid | GPL-3.0 | 2,575 | 2026-11-29 | Cross-platform webcam app with virtual camera |
| webcamoid/akvcam | GPL-2.0 | 699 | 2026-10-18 | Linux kernel virtual camera module |
| umlaeute/v4l2loopback | GPL-2.0 | n/a (API 403) | — | COPYING = GPL-2.0 |
| tshino/softcam | MIT | 220 | 2026-11-27 | Windows DirectShow virtual camera library |
| obsproject/obs-studio | GPL-2.0 | 80,187 | — | Includes Windows/macOS/Linux virtual camera |
| PeterL1n/RobustVideoMatting | **GPL-3.0** | 9,652 | 2024-04-02 | Confirmed GPL-3.0 — [LICENSE](https://github.com/PeterL1n/RobustVideoMatting/blob/master/LICENSE) |
| ZHKKKe/MODNet | Apache-2.0 | 4,391 | 2024-05-06 | Confirmed — [LICENSE](https://github.com/ZHKKKe/MODNet/blob/master/LICENSE) |
| PeterL1n/BackgroundMattingV2 | MIT (© 2020 Univ. of Washington) | 7,217 | 2024-06-19 | [LICENSE](https://github.com/PeterL1n/BackgroundMattingV2/blob/master/LICENSE) |
| xuebinqin/U-2-Net | Apache-2.0 | 9,903 | 2024-06-26 | [LICENSE](https://github.com/xuebinqin/U-2-Net/blob/master/LICENSE) |
| ORB-HD/deface | MIT | 1,645 | 2024-10-13 | CLI video/photo face anonymizer (blur/solid/mosaic); detector = CenterFace (MIT), trained on WIDER FACE; ships `centerface.onnx` unmodified — [deface README](https://github.com/ORB-HD/deface); [CenterFace LICENSE](https://github.com/Star-Clouds/CenterFace/blob/36afed/LICENSE) |
| opencv/opencv_zoo YuNet | MIT (model dir), repo Apache-2.0 | 1,153 | 2026-10-20 | [YuNet LICENSE](https://github.com/opencv/opencv_zoo/blob/main/models/face_detection_yunet/LICENSE) |
| vladmandic/human | MIT | 3,400 | 2025-12-13 | JS face/body library |
| jeeliz/jeelizFaceFilter | Apache-2.0 | 2,956 | 2025-11-14 | Browser face-filter engine |
| alievk/avatarify-python | NOASSERTION (no LICENSE file at master; README license lines not found) | 16,502 | 2024-08-30 | Status/licence unclear — treat as unusable |
| iperov/DeepFaceLive | GPL-3.0, **archived** | 31,020 | 2024-11-08 | Real-time face swap (deepfake) |
| deepinsight/insightface | code MIT; **models non-commercial** | 30,323 | 2026-10-19 | "The training data … (and the models trained with these data) are available for non-commercial research purposes only"; 2025-11-24 update: contact recognition-oss-pack@insightface.ai for buffalo_l licensing — [InsightFace README](https://github.com/deepinsight/insightface#license) |
| ultralytics/ultralytics | AGPL-3.0 | n/a | — | See B1 |
| slint-ui/slint | GPL-3.0 / Royalty-free / Commercial (triple) | n/a | — | See B2 |

- Google's 2020 Meet segmentation model: Google described it as a 193K-parameter, 400 KB TFLite model built with MediaPipe, and promised a model card, but the post states no license for the model file. — [Google Research blog](https://research.google/blog/background-features-in-google-meet-powered-by-web-ml/)

### Inferences
- A clean MIT-compatible stack is feasible: MediaPipe Face Detector/Selfie Segmentation (Apache-2.0, model cards explicit) or YuNet (MIT) + BackgroundMattingV2 (MIT) / MODNet (Apache-2.0) for matting; softcam (MIT) on Windows. Apache-2.0 components can be bundled in an MIT app provided NOTICE/attribution obligations are kept.
- The Google Meet model that backscrub ships is a licensing hazard (no stated license; extracted from Meet's web bundle); avoid.
- Linux virtual camera unavoidably touches GPL-2.0 kernel modules (v4l2loopback/akvcam); loading a separately-distributed kernel module from an MIT app is normal practice (LFBW/backscrub do it) but Garim cannot ship its own fork under MIT. On macOS, OBS's camera extension code is GPL-2.0 so cannot be copied into an MIT app.
- deface is the closest *conceptual* prior art (detect → cover), but offline/CLI only; no live virtual camera.

### Gaps
- Star counts for obs-backgroundremoval, v4l2loopback, ultralytics, slint, obs-studio could not be read (GitHub API 403 for direct repo endpoint in this sandbox; search endpoint missed some).
- Whether "model weights inherit dataset licenses" (WIDER FACE, CelebA non-commercial): no authoritative legal source found in this session; the OpenSeeFace commentary and InsightFace's own policy show *projects* often treat weights as bound by data terms, but no court ruling was found. Treat as unsettled; prefer models whose authors explicitly license weights (MediaPipe model cards, YuNet, CenterFace).
- VSeeFace (closed), Avatarify license text, "mediapipe virtual mask demos": not verified.

---

## A3. Evidence of demand (camera-on mandates, Korea, accessibility angles)

### Takeaway
Demand evidence is strong but mostly 2020–2021 (pandemic schooling): majority of US educators penalised camera-off; Korean teachers reported attendance credited "only when video is on" and recommended filters/masks to hide faces; academic and HCI sources document anxiety, hijab, neurodivergence and gender-dysphoria reasons for not showing one's face, and name avatars/face filters as the missing middle option. Fresh 2024–2026 Korean community evidence (에브리타임/클리앙/디시) was not reachable in this session.

### Cited Findings
- 한국교육신문 (2020-10-19): teachers report students refusing video; reasons "부끄러워서", "집 배경이 적나라하게 드러나서 곤란한 경우도 있고"; workarounds included "비디오 필터가 생겼어요. 스노우 카메라처럼요" (filters partly hiding the face), masks/hats, showing only "코 위" or hands; one teacher: "출석 인정은 비디오를 켰을 때만 된다고 하고"; another said per-period video "can feel like surveillance". — [한국교육신문](https://www.hangyo.com/mobile/article.html?no=92463)
- 서울신문 (2020-07): undergraduates mostly turned cameras off in remote classes, frustrating professors; graduate classes mostly camera-on. — [서울신문](https://m.seoul.co.kr/news/2020/07/06/20200706500204)
- EdWeek survey (Oct 2020): 60% of US teachers/principals/district leaders say students face consequences for turning cameras off; notes hijab-wearing students must cover before turning cameras on at home. — [EdWeek](https://edweek.org/teaching-learning/most-educators-require-kids-to-turn-cameras-on-in-virtual-class-despite-equity-concerns/2020/10)
- Brown University guidance: "feelings of fear and anxiety can be exacerbated for some students by a mandate to turn their cameras on". — [Brown DLD](https://dld.brown.edu/a/1422789-student-camera-use-during-zoom-class-sessions)
- Harvard GSE suggests partial framing (top of head/shoulder) or pre-recorded video as alternatives; UW English dept: students turn cameras off for reasons from tech problems to "discomfort with their face on screen". — [Harvard GSE](https://www.gse.harvard.edu/ideas/ed-magazine/21/05/lights-camera-uh-camera-hello-action); [UW English](https://english.washington.edu/instructors-faculty-guidelines-student-camera-use-classrooms)
- Korean-language Flat.social post: mandatory cameras raise anxiety per educational-psychology research; "카메라 상태는 규칙에 순응한 사람을 알려줄 뿐, 배우고 있는 사람은 알려주지 않아요". — [Flat.social (ko)](https://flat.social/ko/blog/distance-learning-engagement)
- Trans users: constant video calls increase self-image exposure that can be triggering; voice-only is the main coping option. — [Well+Good](https://www.wellandgood.com/?p=641719). U. Michigan study: "effectively no face filters made for trans people to feel good using", people end up dysphoric. — [Deep Blue](https://deepblue.lib.umich.edu/handle/2027.42/196550?show=full). Social-VR study: voice changers reduced voice-related harassment and produced gender euphoria (small HCI study). — [arXiv 2402.08217](https://arxiv.org/abs/2402.08217)
- Microsoft Research "AllTogether": avatars "expand the binary choice of camera on and off into a spectrum". — [MSR](https://www.microsoft.com/en-us/research/?p=876450). Zoom frames avatars as letting neurodivergent employees express themselves "without the pressure of being on camera". — [Zoom blog](https://www.zoom.com/vi/blog/neurodiversity-at-zoom/)

### Inferences
- The teacher-side workaround already in use in Korea in 2020 ("필터로 얼굴을 조금 가려보면") is literally Garim's feature; a tool that makes it reliable and platform-independent has an identified user base (students under attendance rules, teachers wanting a compliant middle ground).
- Accessibility positioning (anxiety, religious covering, dysphoria, children) is well-supported by literature and widens the audience beyond "privacy nerds".

### Gaps
- No 2024–2026 Korean community threads (에브리타임, 클리앙, 디시, 더쿠) or news on camera-on mandates in Korean universities/companies were retrieved (search budget). No 국가인권위 ruling on camera mandates found. Children's-privacy-specific sources not retrieved.

---

## B1. Model & dataset license pitfalls

### Takeaway
Confirmed: MediaPipe code and its Selfie-Segmentation/BlazeFace models are Apache-2.0; RVM is GPL-3.0 (incompatible with an MIT binary distribution); Ultralytics YOLO (code **and** weights, including custom-trained) is AGPL-3.0 unless an Enterprise licence is bought; InsightFace models are non-commercial-research-only despite MIT code; BackgroundMattingV2 MIT, MODNet and U²-Net Apache-2.0, deface/CenterFace/YuNet MIT. Whether weights inherit dataset licences is unsettled; prefer models whose authors explicitly license the weights.

### Cited Findings
- Ultralytics: "All Ultralytics YOLO trained models fall under the AGPL-3.0 License by default. The AGPL-3.0 License covers the training code and the models produced by that training code"; applies "even if you: Train your own model from scratch / Do not use pretrained weights". — [Ultralytics License](https://www.ultralytics.com/license). Roboflow (authorised licensor): "Custom trained versions of AGPL-3.0 models are still AGPL-3.0". — [Roboflow YOLO26 licensing](https://roboflow.com/model-licenses/yolo26); [Roboflow blog](https://blog.roboflow.com/why-agpl-3-0-is-a-risk-for-computer-vision-teams/). Community discussion: AGPL weights + non-AGPL inference script "technically does result in a combined work that is subject to the AGPL" (contributor opinion, contested). — [ultralytics issue #2129](https://github.com/ultralytics/ultralytics/issues/2129)
- InsightFace: code MIT, but "The training data containing the annotation (and the models trained with these data) are available for non-commercial research purposes only"; applies to manual and auto-downloaded models (buffalo_l, antelopev2). — [InsightFace README](https://github.com/deepinsight/insightface#license); [model_zoo README](https://github.com/deepinsight/insightface/blob/e68b8b076fb11e9f75c87244d234385f0f318181/model_zoo/README.md)
- RVM LICENSE = GNU GPL v3; MODNet = Apache-2.0; BackgroundMattingV2 = MIT; U²-Net = Apache-2.0 (raw LICENSE files, see A2 table links).
- MediaPipe Selfie Segmentation & BlazeFace model cards: "LICENSED UNDER Apache License, Version 2.0" (PDF links in A2).
- OpenSeeFace: BSD-2 code+models but trained on LS3D-W/WFLW/WIDER FACE etc. and custom non-redistributable data — [README](https://github.com/emilianavt/OpenSeeFace); third-party notes data "comes with serious restrictions on commercial use" — [Pipedot](https://pipedot.org/700DK)
- deface/CenterFace: CenterFace code and `centerface.onnx` are MIT although trained on WIDER FACE. — [deface README](https://github.com/ORB-HD/deface)
- Google Meet segmentation model: no license stated by Google — [Google Research blog](https://research.google/blog/background-features-in-google-meet-powered-by-web-ml/)

### Inferences
- For MIT Garim: use MediaPipe Face Detector/Selfie Segmentation (Apache-2.0, bundle NOTICE) or YuNet/CenterFace (MIT) for detection; BackgroundMattingV2 (MIT) or MODNet (Apache-2.0) for matting. Exclude RVM (GPL-3.0), Ultralytics (AGPL), InsightFace models (non-commercial), Google Meet model (unlicensed), Avatarify (no licence).
- Face *recognition/embedding* models are unnecessary for covering a face; avoiding them also removes the biometric-identification legal surface (see B3).

### Gaps
- No authoritative source on dataset-licence inheritance (WIDER FACE / CelebA) into weights; no CelebA terms fetched. Mark as legal uncertainty and avoid models whose authors do not expressly license weights.

---

## B2. Virtual-camera and UI stack licences

### Takeaway
Linux virtual camera (v4l2loopback GPL-2.0, akvcam GPL-2.0) and OBS (GPL-2.0, incl. its virtual cameras) are copyleft; softcam (Windows DirectShow) is MIT; Slint is triple-licensed (GPLv3 / Royalty-free with attribution for desktop/mobile/web / commercial), so an MIT app can use Slint under the Royalty-free licence with the Slint badge or under GPLv3.

### Cited Findings
- v4l2loopback COPYING: GPL v2; akvcam COPYING: GPL v2; Webcamoid: GPL v3; OBS Studio COPYING: GPL v2; softcam LICENSE: MIT (© 2020 tshino). (Raw LICENSE files, verified 2026-11-29; links in A2 table.)
- Slint: "You can use the Slint framework under any of the following licenses, at your choice: 1. Royalty-free License – Permits use in proprietary desktop, mobile, and web applications at no cost. Use in embedded systems is excluded. 2. GNU GPLv3 … 3. Commercial license"; for open-source apps "your own files can stay MIT or Apache-2.0"; Royalty-free requires disclosure "(for example with the `AboutSlint` widget or the Slint badge)"; the Royalty-free licence text requires displaying the "Made with Slint" badge on a public webpage, preferably where binaries are downloaded, and excludes Embedded Systems. — [Slint LICENSE.md](https://github.com/slint-ui/slint/blob/master/LICENSE.md); [Slint Royalty-free 2.0](https://github.com/slint-ui/slint/blob/master/LICENSES/LicenseRef-Slint-Royalty-free-2.0.md); [Slint pricing](https://slint.dev/pricing)
- Linux practicalities: v4l2loopback must be loaded with `exclusive_caps=1` for Zoom/Chrome; Secure Boot may block unsigned modules; akvcam added as alternative because v4l2loopback failed on some Ubuntu versions. — [LFBW README](https://github.com/fangfufu/Linux-Fake-Background-Webcam)
- Snap-packaged OBS may not detect v4l2loopback virtual cameras. — [backscrub README](https://github.com/floe/backscrub)

### Inferences
- An MIT Garim should *depend on* (not vendor) v4l2loopback/akvcam on Linux and document the kernel-module/Secure-Boot friction; on Windows it can embed softcam (MIT); on macOS it must write its own CMIO Camera Extension (cannot copy OBS GPL code) — this is also where Apple signing is mandatory (see C).

### Gaps
- macOS Camera Extension (CMIOExtension) requirements vs legacy DAL plug-ins, and whether unsigned camera extensions can load at all, were not verified (search budget). Flag as a must-verify engineering/legal item.

---

## B3. Privacy / biometric law for on-device face processing

### Takeaway
Under GDPR, "biometric data" requires data that "allow or confirm the unique identification" of a person (Art. 4(14)); the EU AI Act defines biometric data more broadly but regulates *identification, verification, categorisation and emotion recognition* systems, not detection-for-covering; Korea's PIPA treats as sensitive data (시행령 §18 ③) only "특징정보" generated "특정 개인을 알아볼 목적으로", not raw detection; Illinois BIPA covers "scans of … face geometry" and its 2024 amendment limited damages without adding an on-device exemption. A detection-only, on-device, no-storage, no-network design keeps Garim outside the identification regimes, but the *user* remains the only party processing their own image, and app-store privacy labels must truthfully say "Data Not Collected".

### Cited Findings
- GDPR Art. 4(14): "'biometric data' means personal data resulting from specific technical processing relating to the physical, physiological or behavioural characteristics of a natural person, which allow or confirm the unique identification of that natural person, such as facial images or dactyloscopic data"; Art. 4(7) controller = who "determines the purposes and means of the processing". — [gdpr-info.eu Art. 4](https://gdpr-info.eu/art-4-gdpr/)
- EU AI Act Art. 3(34) biometric data definition omits the GDPR phrase "which allow or confirm the unique identification"; (35) biometric identification = "comparing biometric data of that individual to biometric data of individuals stored in a database"; (36) verification = one-to-one; (39) emotion recognition; (40) biometric categorisation "unless it is ancillary to another commercial service and strictly necessary for objective technical reasons"; (41) remote biometric identification compares against a reference database. — [AI Act Art. 3](https://artificialintelligenceact.eu/article/3/); divergence noted by [Leiden Law newsletter](https://scholarlypublications.universiteitleiden.nl/access/item%3A4291646/view). Recital 17 distinguishes real-time vs post identification. — [AI Act Recital 17](https://artificialintelligenceact.eu/recital/17/)
- Scholarly position paper argues age-estimation (non-identifying) models do not process biometric data under GDPR-style definitions (illustrates the detection≠identification debate; not binding). — [arXiv 2605.17347](https://arxiv.org/pdf/2605.17347)
- Korea: 시행령 제18조 제3호 sensitive data = "개인의 신체적, 생리적, 행동적 특징에 관한 정보로서 특정 개인을 알아볼 목적으로 일정한 기술적 수단을 통해 생성한 정보" (added by 2020 데이터3법 decree). — [보안뉴스 데이터3법 해설](https://m.boannews.com/html/detail.html?idx=93185). PIPC's 생체정보 보호 가이드라인 (revised, released Sept 2021) distinguishes 생체정보 (incl. inference of age/gender/emotion) vs 생체인식정보 (processed "특정 개인을 인증·식별할 목적으로"), and 원본정보 vs 특징정보; only 특징정보 "'개인정보 보호법 시행령' 제18조제3호에 따른 민감 정보에 해당". — [보안뉴스 2021-11-02](http://www.boannews.com/news/articleView.html?idxno=102064). Sensitive data may be processed only with separate explicit consent or legal basis (법 §23). — [CIO Korea](https://www.cio.com/article/3523253/%EA%B0%95%EC%9D%80%EC%84%B1%EC%9D%98-%EB%B3%B4%EC%95%88-%EC%95%84%ED%82%A4%ED%85%8D%ED%8A%B8%E3%85%A3%EC%83%9D%EC%B2%B4%EC%9D%B8%EC%8B%9D%EA%B8%B0%EC%88%A0%EA%B3%BC-%EA%B8%80%EB%A1%9C%EB%B2%8C-2.html)
- Korea 2023 amendment: PIPA amended 2023-03-14, main provisions in force 2023-09-15; included refined 영상정보처리기기 (CCTV/mobile) rules; PIPC announced in Feb 2024 a plan to legislate a separate 개인영상정보법. — [Shin & Kim newsletter](https://shinkim.com/kor/media/newsletter/pdf/2182); [법률신문 2023-07-20](https://www.lawtimes.co.kr/news/articleView.html?idxno=189930); [스마트시티 종합포털 (PIPC 2024 plan)](https://smartcity.go.kr/2024/02/16/개인정보-보호하는-ai시대-연다단계별-6대-가이드라/). PIPC published AI-stage personal-data principles in Aug 2023. — [PIPC AI guidance release (MLex copy)](https://content.mlex.com/Attachments/2023-08-03_EC8H1823BB7N04SZ%2f230803+PIPC_AI_GUIDANCE_RELEASE.pdf). A 시행령 amendment (대통령령 제36671호) took effect 2026-09-11; its effect on §18 not verified. — [law.go.kr revision list](https://www.law.go.kr/lsRvsDocListP.do?lsId=011468)
- Illinois BIPA: SB 2979 signed Aug 2, 2024 limits damages to per-person (response to Cothron v. White Castle) and allows electronic signatures for "written release"; definition of biometric identifiers (incl. "scan of hand or face geometry") unchanged; retroactivity split among N.D. Ill. judges. — [Greenberg Traurig](https://www.gtlaw.com/ko/insights/2024/8/bipa-update-illinois-limits-liability-and-clarifies-electronic-consent-for-biometric-data-collection); [WilmerHale 2024 review](https://www.wilmerhale.com/en/insights/blogs/wilmerhale-privacy-and-cybersecurity-law/20250219-year-in-review-2024-bipa-litigation-takeaways)
- Apple App Store: privacy details are mandatory to submit apps/updates; "Data Not Collected" means the developer collects no data from the app; 2020 guidance also required a public privacy-policy link. A study found 97% of apps labelled "Data Not Collected" had privacy policies indicating otherwise. — [Apple developer support](https://developer.apple.com/support/app-privacy-on-the-app-store); [Loeb & Loeb](https://www.loeb.com/zh-hans/insights/publications/2020/11/new-ios-privacy-disclosure-requirements-effective-dec-8); [arXiv 2206.02658](https://arxiv.org/html/2206.02658v3)

### Inferences
- Garim (detection → mask, no templates, no comparison, no storage, no transmission) does not perform biometric identification/verification/categorisation under AI Act Art. 3(35)/(36)/(40), and generates no "특징정보 for identifying a specific individual" under Korean 시행령 §18 ③; under GDPR the user is the sole processor of their own image, and Garim's developer is not a controller because no data reaches them. This should be stated plainly in a short privacy notice ("no data collected; all processing on device; only network call is optional update check").
- Beware feature creep: adding face *recognition* (e.g., "only cover faces other than mine" via embeddings) would create 특징정보/biometric templates and pull the app into BIPA/PIPA sensitive-data territory; if ever added, keep templates local, encrypted, with explicit consent.
- Multiclass face-skin segmentation or emotion-adjacent features (e.g., tracking expressions for avatars) are "biometric data" under AI Act Art. 3(34) but not regulated systems unless used to infer emotions/categories — avoid emotion inference claims.

### Gaps
- No EDPB/Commission guidance specifically on face *blurring/detection* found; no Korean PIPC statement on detection-only processing. The Korean 2026-09 decree change was not analysed. Microsoft Store privacy-policy requirements not fetched.

---

## B4. Platform ToS, virtual-camera whitelisting, MDM and proctoring

### Takeaway
No source found showing Zoom/Teams/Meet *ToS* forbid virtual cameras, but Zoom (macOS, 2020) disabled then re-enabled virtual cameras only for a code-signed whitelist, Teams has repeatedly broken virtual cameras (2020, 2024 "New Teams" on Mac), and Zoom community reports in 2024–2026 show OBS/ManyCam/Wirecast/NVIDIA Broadcast virtual cameras failing after OS/Zoom updates; exam proctoring (Respondus LockDown Browser/Monitor) explicitly refuses virtual cameras. Garim must warn users and cannot promise universal compatibility.

### Cited Findings
- UCLA IT (2020): Zoom disabled virtual camera support on macOS then re-enabled only for a whitelist (OBS, Snap Camera, ManyCam, Wirecast, Logitech, …); whitelisting "requires a valid code signature, which can exclude open-source tools" (page returned 403 on direct fetch; content from search snippet — may be outdated). — [UCLA DTS](https://dts.ucla.edu/news/virtual-camera-support-zoom-macos); OBS forum thread on Zoom re-enabling virtual cams. — [OBS forum](https://obsproject.com/forum/threads/zoom-re-enabled-virtual-cams-but-obs-virtual-cam-still-doesnt-work.123165/post-461694)
- Zoom community: OBS Virtual Camera not working in Zoom on Surface Laptop 7 (Snapdragon) while working in Meet; Zoom staff reply that OBS Virtual Camera is not a certified input; ManyCam not detected on macOS Sonoma/Sequoia (legacy system extensions); Wirecast virtual camera unavailable on Sequoia; Sept 2026 report of NVIDIA Broadcast & OBS virtual cams failing to start in Zoom on Windows. — [Zoom Community (Surface)](https://community.zoom.com/meetings-2/obs-virtual-camera-video-not-working-in-zoom-using-a-surface-laptop-7-with-snapdragon-processer-15399); [ManyCam](https://community.zoom.com/t5/Zoom-Meetings/ManyCam-not-being-recognized-by-zoom/td-p/155174); [Wirecast](https://community.zoom.com/t5/Zoom-Meetings/Wirecast-Virtual-Camera-not-available-in-Zoom-Workplace-Meetings/td-p/212088); [NVIDIA Broadcast](https://community.zoom.com/meetings-2/nvidia-broadcast-camera-is-not-working-properly-82126)
- Teams: July 2020 update (1.3.00.18164) broke virtual cameras on macOS (Microsoft suggested using Teams in a browser); 2024 thread: "New Teams" shows no video from virtual cameras on Mac while Classic Teams works. — [Microsoft Tech Community 2020](https://techcommunity.microsoft.com/t5/microsoft-teams/7-17-2020-latest-teams-update-breaks-virtual-cameras-microsoft/m-p/1527271); [Tech Community 2024](https://techcommunity.microsoft.com/discussions/microsoftteams/new-microsoft-teams-has-broken-virtual-cameras-again-/4062479)
- Proctoring: "Virtual cameras and virtual camera software are not supported with LockDown Browser" (OBS Virtualcam named; must use a physical webcam). ASUS Virtual Camera must be uninstalled before Respondus Monitor continues. Antivirus can trigger false "VM detected" blocks. — [Rockhurst Univ. help](https://help.rockhurst.edu/support/solutions/articles/17000166486); [UCA KB](https://uca.teamdynamix.com/TDClient/1923/Portal/KB/Article/172571/When-starting-LockDown-Browser-I-receive-a-message-instructing-me-to-uninstall-Asus-Virtual-Camera); [TAMU KB](https://service.tamu.edu/TDClient/36/Portal/KB/PrintArticle?ID=637)
- Zoom's realistic/stylized avatars carry authentication, liveness detection and a visible watermark — Zoom's stance on undisclosed face replacement. — [Zoom blog](https://www.zoom.com/en/blog/avatars/)

### Inferences
- Code signing is not just an adoption issue but a *functional* one on macOS: unsigned virtual cameras have historically been excluded by Zoom and are now subject to Apple's camera-extension model. Budget for Apple Developer ID ($99/yr) and Windows signing from day one.
- Garim should ship a visible, honest "virtual camera / proctoring" warning: using it in exam proctoring may be treated as cheating or block the exam; it should also auto-detect LockDown Browser-like processes only if it can do so without spyware-like behaviour (judgement call).
- Corporate MDM blocking virtual cameras: no primary source found (gap), but Zoom/Meet/Webex admin controls over *effects* are documented, which suggests organisations expect to control such features.

### Gaps
- No Zoom/Teams/Meet Terms-of-Service text addressing virtual cameras found; no ProctorU-specific policy found; no MDM/Intune policy documentation found (search budget).
- Zoom Webinar attendee roles (attendees view-only, cannot send video unless promoted) was not confirmed from a Zoom doc in this session — well known but unsourced here.

---

## B5. Freeware + open source: funding and MIT vs Apache-2.0

### Takeaway
GitHub Sponsors is fee-free for personal accounts (orgs pay up to 6%); Open Collective charges nothing beyond payment processing unless the fiscal host takes a host fee (platform then keeps 15% of that fee). MIT has no explicit patent grant; Apache-2.0 includes a patent licence with litigation-termination and is GPLv2-incompatible per FSF — relevant because Garim will bundle Apache-2.0 models and depend on GPL-2.0 kernel modules.

### Cited Findings
- GitHub Sponsors: personal-account sponsorships carry no fee; organisation sponsorships up to 6%; invoice payment avoids card fee. — [GitHub Docs](https://docs.github.com/en/sponsors/sponsoring-open-source-contributors/about-sponsorships-fees-and-taxes)
- Open Collective: collectives pay only card fees unless the host charges a host fee; platform takes 15% of host-fee revenue (e.g., 10% host fee on $1,000 → $100 host fee, $15 to platform). — [Open Collective docs](https://docs.opencollective.com/help/product/comparison)
- Apache-2.0 grants a patent licence that "terminates if the recipient files patent litigation alleging that the work or a contribution infringes a patent"; MIT "says nothing about patents, so any patent permission … has to be implied"; FSF considers Apache-2.0 incompatible with GPLv2. — [Snyk](https://snyk.io/learn/apache-license/); [FOSSA](https://fossa.com/blog/open-source-licenses-101-apache-license-2-0.md); [FossHub](https://www.fosshub.com/resources/licensing/mit-vs-apache/)

### Inferences
- For an ML desktop app that redistributes Apache-2.0 models, licensing Garim's own code as MIT is fine (permissive-to-permissive), but contributors' patent exposure is clearer under Apache-2.0; a common compromise is "MIT OR Apache-2.0" dual licensing (Rust ecosystem convention). Keep GPL-2.0 kernel modules as external dependencies, not vendored.
- Donations: GitHub Sponsors (personal) is cheapest; Open Collective adds transparent treasury and expense handling if multiple maintainers.

### Gaps
- Open Source Collective's current host fee (10% reported by secondary sources) not verified from the host's own page.

---

## C. Trust / UX / accessibility / distribution-friction requirements

### Takeaway
Users of a privacy camera expect fail-safe behaviour (cover before any frame leaves, including at startup and on model failure), strictly on-device processing with no network except an opt-in update check, and honest app-store labels; adoption friction is dominated by OS trust gates: Windows SmartScreen reputation now accrues per-file even with EV certs (free signing exists via SignPath Foundation for OSS; ~€49 Certum OSS cert; $10/mo Azure Artifact Signing), macOS needs a $99/yr Developer ID + notarization or users face "Open Anyway" hoops, and Linux/Flathub rejects apps that need host kernel modules for core function.

### Cited Findings
- SmartScreen: "EV certificates no longer bypass SmartScreen; unsigned files must build reputation anew with every update"; Smart App Control on Windows 11 "will block execution of unsigned files unless the file has a positive reputation"; Microsoft lists SignPath Foundation (free for qualifying OSS) and Azure Artifact Signing (~$10/month). — [Microsoft Learn: code signing options](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/code-signing-options); [SmartScreen reputation](https://learn.microsoft.com/windows/apps/package-and-deploy/smartscreen-reputation); DigiCert: OV and EV both must build reputation; Microsoft controls decisions. — [DigiCert KB](https://knowledge.digicert.com/alerts/ev-signed-application-showing-microsoft-defender-smartscreen-warnings); Electron docs agree EV shortcut is gone. — [Electron](https://electronjs.org/docs/tutorial/code-signing)
- Costs: traditional certs $300–500/yr (DigiCert ~$474/yr); Certum open-source cert €49 net, "supports building the Microsoft SmartScreen Filter reputation" (vendor claim); SignPath approval 1–2 weeks; anecdotally "a few dozen" users must click through before SmartScreen trusts a signed file. — [Indie dev guide](https://davidtkeane.github.io/posts/indie-developer-code-signing-guide); [Certum](https://shop.certum.eu/open-source-code-signing-on-simplysign.html); [Godot Q&A](https://godotengine.org/qa/70752/code-signing-certificate-others-windows-export-application)
- macOS: Apple Developer ID $99/yr removes Gatekeeper warnings and enables notarization; unsigned apps blocked until user uses the right-click/"Open Anyway" path (indie-dev source; Apple doc page did not render in this session). — [Indie dev guide](https://davidtkeane.github.io/posts/indie-developer-code-signing-guide)
- Homebrew casks: must pass Homebrew's Gatekeeper checks and "must not require System Integrity Protection or Gatekeeper to be disabled or bypassed"; notability judged via the Package Acceptance Policy; downloads must come from the developer. — [Homebrew Acceptable Casks](https://docs.brew.sh/Acceptable-Casks)
- Flathub: content must be legally redistributable with licence declared in MetaInfo; static permissions "kept to an absolute minimum", portals mandatory where available; apps depending on host components or complicated post-install setup for core functionality, or acting as general host system utilities, are not accepted; app-ID domain must be controlled over HTTPS (io.github.* allowed). — [Flathub requirements](https://docs.flathub.org/docs/for-app-authors/requirements)
- Performance expectations: Microsoft itself warns Studio Effects "might have a significant effect on performance and battery life" on some devices. — [Microsoft Support](https://support.microsoft.com/en-us/windows/ai/ai-features/windows-studio-effects). Meet offloads to cloud on ≤4-core devices. — [Google Meet Help](https://support.google.com/meet/answer/10058482). LFBW reports ≥25 FPS on an i7-4900MQ with MediaPipe. — [LFBW README](https://github.com/fangfufu/Linux-Fake-Background-Webcam)
- Honesty of privacy labels: 97% of "Data Not Collected" apps had contradicting privacy policies (study) — [arXiv 2206.02658](https://arxiv.org/html/2206.02658v3)
- Transparency precedent: Zoom watermarks realistic avatars and uses liveness detection. — [Zoom blog](https://www.zoom.com/en/blog/avatars/)
- Linux friction: v4l2loopback needs `exclusive_caps=1`; Secure Boot may block modules. — [LFBW README](https://github.com/fangfufu/Linux-Fake-Background-Webcam)

### Inferences
- Fail-safe spec (inferred from the trust problem, not from a found standard): (1) virtual camera must emit a fully covered/placeholder frame from the first frame, before the model is loaded; (2) if detection fails or confidence drops, fall back to full-frame blur/placeholder rather than passthrough; (3) a persistent on-screen "cover active" indicator and self-view; (4) no outbound network by default, update check opt-in and visible; (5) reproducible builds + published hashes so users can match binaries to source (expectation inferred from OSS privacy-tool norms; no survey source found).
- Distribution plan: Windows via signed MSIX/EXE + winget (no "garim" manifest exists yet); macOS via notarized DMG + Homebrew cask (needs notability); Linux via distro packages/AppImage rather than Flathub if a host kernel module is required (Flathub's host-dependency rule); Korean + English + at least Japanese/Chinese locales given platform audiences (inference).
- Accessibility: keyboard-only operation and screen-reader labels are standard expectations; no source specific to virtual-camera apps found (gap).

### Gaps
- Apple's own notarization/Gatekeeper page could not be parsed; macOS Sequoia behaviour (removal of Control-click Open bypass) is from secondary knowledge only. Winget submission rules, Microsoft Store policy, reproducible-build expectations and security-audit norms for privacy tools were not sourced (search budget).
