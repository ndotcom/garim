# Face detection + face tracking + temporal persistence for a Rust webcam privacy filter (Garim)

Scope: catalog of public code and pretrained models for face detection, face landmark tracking, multi-object tracking (MOT), head/person fallbacks, and fail-safe design patterns, with licenses, model formats, size/speed, occlusion/profile robustness data, and Rust availability. Status as of 2026-11-29. Note: the web-search budget ran out part-way through; several items were verified only by fetching repo pages/model cards directly, and a few gaps are flagged below rather than guessed.

Conventions used below: "WF" = WIDER FACE validation AP (Easy/Medium/Hard). SPDX IDs are given where a LICENSE file or registry metadata confirmed them; "repo metadata" means the license field reported by repos.ecosyste.ms / crates.io for that repo/crate (checked 2026-11-29).

---

## KQ1. Which face detectors are best for occluded / partial / profile faces (data, not opinions)?

### Takeaway
On the standard proxy for occlusion/scale/pose robustness (WIDER FACE *Hard* AP), the CPU-friendly, permissively licensed field is led by RetinaFace-MobileNet0.25 (~0.81 Hard, MIT code), YuNet (0.75 Hard, MIT model / Apache-2.0 zoo, sub-millisecond on desktop CPU), SCRFD (0.69–0.83 Hard but weights are non-commercial), and YOLO-face variants (0.80–0.85 Hard but GPL/AGPL and heavier); BlazeFace/MediaPipe is the fastest and Apache-2.0 but its own model card says it is out of scope for faces >90° yaw, <70% inside the frame, or <20% of image size. Every WIDER-trained model inherits a dataset-license question (WIDER FACE is listed as CC BY-NC-ND 4.0 on Hugging Face) that is separate from the code license.

### Cited Findings

**WIDER FACE dataset license (applies to nearly every detector below)**
- The Hugging Face dataset card for WIDER FACE lists the license as CC BY-NC-ND 4.0 (Attribution-NonCommercial-NoDerivatives); 32,203 images, 393,703 faces; 12,880 train / 3,226 val / 16,097 test — [HF CUHK-CSE/wider_face README](https://huggingface.co/datasets/CUHK-CSE/wider_face/blob/main/README.md). An older revision of the same loader listed "Unknown", so mirrors are inconsistent — [HF wider_face commit](https://huggingface.co/datasets/wider_face/commit/833d07e7bf3860f294242312fe95eed0561eeb17). The official page (shuoyang1213.me/WIDERFACE) returned HTTP 503 during this research, so its own license text could not be confirmed.
- A YOLO11n-face model card on HF explicitly warns the WIDER FACE training data is listed as non-commercial and "do not assume these weights are cleared for commercial use" — [AdamCodd/YOLOv11n-face-detection](https://huggingface.co/AdamCodd/YOLOv11n-face-detection).

**YuNet / libfacedetection (OpenCV)**
- OpenCV Zoo YuNet model card: license MIT for all files in the directory; WF fp32 0.8844 / 0.8656 / **0.7503**; blockwise-int8 0.8845 / 0.8652 / 0.7504; int8 0.8810 / 0.8629 / 0.7503; detects faces roughly 10x10 to 300x300 px due to the training scheme; ONNX with fixed input shape but OpenCV DNN infers on the actual input shape — [HF opencv/face_detection_yunet README](https://huggingface.co/opencv/face_detection_yunet/blob/main/README.md). The same README's intro still quotes older figures 0.834 / 0.824 / 0.708 (the two sets don't match; page doesn't explain).
- The opencv_zoo repo itself is Apache-2.0 (repo metadata, pushed 2026-10-20, 1,124 stars) — [opencv/opencv_zoo](https://github.com/opencv/opencv_zoo).
- OpenCV Zoo benchmark (YuNet `face_detection_yunet_2023mar.onnx`, input 160x120, mean ms, fp32 unless noted): Intel 12700K CPU 0.69; Raspberry Pi 4B 6.23; Jetson Nano B01 CPU 5.62 (CUDA fp32 10.99, fp16 25.05); Khadas VIM3 4.62; Khadas Edge2 (RK3588) 2.30; Jetson Orin Nano CPU 2.59; Horizon X3 10.56; StarFive VisionFive2 41.13; Toybrick RV1126 56.78; MAIX-III 83.95 — [opencv_zoo benchmark README](https://github.com/opencv/opencv_zoo/blob/master/benchmark/README.md). No Apple M1 row exists in that table.
- libfacedetection (C++ reference implementation of YuNet): 3-clause BSD License Agreement in LICENSE — [libfacedetection LICENSE](https://raw.githubusercontent.com/ShiqiYu/libfacedetection/master/LICENSE); README reports WF 0.887 / 0.871 / **0.768** (scales=[1.], conf 0.02, fp); speed on Intel i7-7820X AVX2: 640x480 single-thread 50.02 ms (19.99 FPS), multi-thread 6.55 ms; 320x240 13.09 ms single / 1.82 ms multi; Raspberry Pi 4B 320x240 105.73 ms single / 32.98 ms (4 threads); README states the model is available as ONNX in OpenCV Zoo and that OpenCV DNN does not support the latest dynamic-input YuNet, so input must match the ONNX shape — [ShiqiYu/libfacedetection](https://github.com/ShiqiYu/libfacedetection). Repo metadata: license "other", pushed 2026-06-28, 12.8k stars. Training code (libfacedetection.train) is BSD-3-Clause (repo metadata).
- YuNet paper (Machine Intelligence Research 2023) reports 81.1% mAP single-scale on WIDER FACE val hard (a different, larger config than the OpenCV Zoo 2023mar ONNX) — [Springer PDF](https://link.springer.com/content/pdf/10.1007/s11633-023-1423-y.pdf).

**SCRFD (InsightFace)**
- SCRFD README table (VGA resolution): SCRFD_500M 90.57 / 88.12 / **68.51** (500 MFLOPs, 3.6 ms); SCRFD_1G 92.38 / 90.57 / 74.80 (4.1 ms); SCRFD_2.5G 93.78 / 92.16 / 77.87 (4.2 ms); SCRFD_10G 95.16 / 93.87 / **83.05** (4.9 ms); SCRFD_34G 96.06 / 94.92 / 85.29 (11.7 ms); _KPS variants add 5 keypoints (500M_KPS 69.49 hard; 2.5G_KPS 77.13; 10G_KPS 82.80). Hardware for the ms column is not named; the only CPU detail given is an AMD Ryzen 9 3950X test with OMP_NUM_THREADS=1 — [insightface/detection/scrfd README](https://github.com/deepinsight/insightface/blob/master/detection/scrfd/README.md).
- InsightFace model zoo: "ALL models are available for non-commercial research purposes only"; buffalo_l/antelopev2 bundle SCRFD-10GF, buffalo_m SCRFD-2.5GF, buffalo_s/sc SCRFD-500MF; no commercial-licensing contact listed — [insightface model_zoo README](https://github.com/deepinsight/insightface/blob/master/model_zoo/README.md). The InsightFace *code* is MIT with no limitation on commercial use, per the PyPI description — [insightface on libraries.io](https://libraries.io/pypi/insightface). Repo metadata reports no SPDX license detected at the repo root (pushed 2026-10-19, 30.3k stars).
- Conflicting re-licensing: Luxonis Model Zoo lists `scrfd-face-detection:10g-640x640` as "Apache 2.0", attributes it to InsightFace, reports WF 95.16 / 93.87 / 83.05, 4.226M params, 13.4 GFLOPs, and leaves the "Commercial use" field blank — [Luxonis SCRFD](https://models.luxonis.com/luxonis/scrfd-face-detection/aim_9hdK9y9TGihwYqzVk8mJni). The upstream terms remain non-commercial, so this conversion's license claim should not be relied on.

**RetinaFace**
- biubug6/Pytorch_Retinaface: MIT (repo metadata, last push 2023-06-28); mobilenet0.25 single-scale WF 88.67 / 87.09 / **80.99** (same params as MXNet), original-scale 90.70 / 88.16 / 73.82; original RetinaFace paper reports MobileNet-0.25 at 78.2% Hard with a 1 MB model — [biubug6/Pytorch_Retinaface](https://github.com/biubug6/Pytorch_Retinaface); [RetinaFace paper](https://arxiv.org/pdf/1905.00641); [Gitee mirror table](https://gitee.com/jia0510/retinaface).
- UniFace (MIT Python library, 2.3k stars, pushed 2026-11-21) publishes ONNX RetinaFace retrains: MNET_025 0.4M params 1.7 MB 88.48 / 87.02 / 80.61; MNET_050 1.0M 2.6 MB 89.42 / 87.97 / 82.40; MNET_V1 3.5M 3.8 MB 90.59 / 89.14 / 84.13; MNET_V2 3.2M 3.5 MB 91.70 / 91.03 / **86.60**; RESNET18 11.7M 27 MB 86.63 hard; plus SCRFD_500M_KPS 2.5 MB, SCRFD_10G_KPS 17 MB, CenterFace 7.0 MB (single-scale 92.2 / 91.1 / 78.2), YOLOv5-Face n/s/m (11/28/82 MB; 80.53/83.15/85.28 hard), YOLOv8-Face lite-s 7.4 MB 78.6 hard and v8n 12 MB 79.6 hard; BlazeFace 0.5 MB 128x128 "not benchmarked on WIDER FACE... less accurate on small or distant faces" — [UniFace models page](https://yakhyo.github.io/uniface/models/). The page does not state weight licenses (separate license page not fetched); UniFace also notes WIDER FACE is "published for non-commercial research use" — [UniFace weights on HF](https://huggingface.co/yakhyo/uniface-weights).

**YOLO-face family (GPL/AGPL)**
- deepcam-cn/yolov5-face: GPL-3.0 (repo metadata, pushed 2024-07-22, 2.4k stars); WF yolov5n-0.5 90.76 / 88.12 / 73.82 (0.571 GFLOPs, 0.447M params); yolov5n 93.61 / 91.52 / **80.53** (2.1 GFLOPs, 1.7M); yolov5s 94.33 / 92.61 / 83.15; yolov5m 95.30 / 93.76 / 85.28; yolov5l 86.13 hard; PyTorch speed RTX 2080 Ti: n-0.5 7.7 ms, s 5.6 ms (TensorRT fp16 2.1–4.5 ms); ncnn Android demo exists, ONNXRuntime C++ demo linked — [deepcam-cn/yolov5-face README](https://raw.githubusercontent.com/deepcam-cn/yolov5-face/master/README.md).
- zjykzj/YOLO11Face: repo Apache-2.0 but "entirely based on ultralytics/ultralytics v8.3.75" (which is AGPL-3.0); WF detection: yolov5nu 7.1 GFLOPs 93.86 / 91.70 / 80.37; yolo11s 21.3 GFLOPs 95.55 / 93.91 / 84.85; pose (face+5kp): yolo11n-pose 6.6 GFLOPs 94.62 / 92.56 / **81.02**; yolo11s-pose 22.3 GFLOPs, 9.7M params, 85.24 hard — [zjykzj/YOLO11Face](https://github.com/zjykzj/YOLO11Face).
- akanametov/yolo-face: GPL-3.0 (repo metadata, pushed 2026-09-27); weights for YOLO26/12/11/10/8/6 face variants but no WF table on the page — [akanametov/yolo-face](https://github.com/akanametov/yolo-face). derronqi/yolov8-face: GPL-3.0 (repo metadata, pushed 2024-10-29).
- HF YOLO11n-face cards report val AP Easy 0.942 / Medium 0.921 / Hard 0.810 and note derivation from Ultralytics YOLO11 (AGPL-3.0) — [AdamCodd/YOLOv11n-face-detection](https://huggingface.co/AdamCodd/YOLOv11n-face-detection), [Kpd81 mirror](https://huggingface.co/Kpd81/YOLOv11n-face-detection).
- ultralytics/ultralytics is AGPL-3.0 (repo metadata, pushed 2026-11-26, 63.7k stars); Ultralytics also sells an Enterprise License for use without GPL/AGPL obligations — [akanametov/yolo-face README quoting Ultralytics](https://github.com/akanametov/yolo-face).

**BlazeFace / MediaPipe Face Detector (Apache-2.0)**
- Short-range model card: 224 KB, SSD-like with custom encoder, 128x128 input, ~275 FPS on Pixel 2 single-core CPU with XNNPACK; Apache-2.0; out of scope: "faces looking away from the camera, significantly inclined from the vertical orientation, or individuals' back of the head" and "people too far away (further than 2 meters)"; attribute limits: roll/pitch ≤45°, **yaw ≤90°, bounding box sides ≥20% of image sides, ≥70% of the face box inside the image**; limitation: "In presence of degrading environment light, noise, motion or face overlapping conditions one can expect degradation of quality and increase of jittering"; eval: recall 99.1% global avg, precision 95.1% on Google's own consented smartphone dataset (not WIDER FACE) — [BlazeFace Short Range Model Card PDF](https://storage.googleapis.com/mediapipe-assets/MediaPipe%20BlazeFace%20Model%20Card%20(Short%20Range).pdf).
- Full-range model card: 1.1 MB, CenterNet-like, 160x192 input, ~50 FPS Pixel 3 single-core CPU, ~145 FPS Pixel 4 CPU (XNNPACK), Apache-2.0, up to 5 m, same yaw ≤90° rule, recall 98.9%, precision 99.8% on Google's dataset — [BlazeFace Full Range Model Card PDF](https://storage.googleapis.com/mediapipe-assets/MediaPipe%20BlazeFace%20Model%20Card%20(Full%20Range).pdf).
- MediaPipe Face Detector task docs: short-range optimized for selfie/webcam within 2 m; full-range for back camera within 5 m; full-range-sparse ~60% smaller; Pixel 6 short-range pipeline latency 2.94 ms CPU / 7.41 ms GPU — [MediaPipe Face Detector guide](https://developers.google.com/edge/mediapipe/solutions/vision/face_detector/index). google-ai-edge/mediapipe repo: Apache-2.0, pushed 2026-11-23, 37.8k stars (repo metadata).

**UltraFace (Ultra-Light-Fast-Generic-Face-Detector-1MB)**
- MIT; version-slim 1.04 MB, version-RFB 1.11 MB (int8 ~300 KB); WF at 320x240: slim 0.77 / 0.671 / 0.395, RFB 0.787 / 0.698 / **0.438**; at 640x480: slim 0.853 / 0.819 / 0.539, RFB 0.855 / 0.822 / **0.579** (RetinaFace-MNet0.25 MXNet at 640: 0.879 / 0.807 / 0.481; libfacedetection v2 Caffe 0.773 / 0.718 / 0.485); Raspberry Pi 4B MNN int8 320x240: slim 29 ms 1 core / 9.5 ms 4 cores, RFB 35 / 11 ms; iPhone 6s+ MNN slim 6.33 ms, RFB 7.8 ms; formats ONNX, NCNN, MNN, Caffe, OpenCV DNN, (TF/TFLite/Paddle folders); faces <10x10 px filtered from training — [Linzaer/Ultra-Light-Fast-Generic-Face-Detector-1MB](https://github.com/Linzaer/Ultra-Light-Fast-Generic-Face-Detector-1MB). Repo metadata: last push 2023-12-29 (effectively unmaintained), 7.5k stars.

**CenterFace**
- MIT (repo metadata, last push 2021-11-12, unmaintained); 7.3 MB; WF multi-scale+flip val 0.935 / 0.924 / **0.875** (test 0.932 / 0.921 / 0.873); single-inference val 92.2 / 91.1 / **78.2**; RTX 2080 Ti: 640x480 5.5 ms, 1080p 8.7 ms (small: 4.4 / 7.3 ms) — [Star-Clouds/CenterFace](https://github.com/Star-Clouds/CenterFace). ONNX model with dynamic input dims is redistributed by UniFace and used by `deface`.

**DBFace**
- No license file detected (repo metadata: None; last push 2021-07-06; unmaintained); WF single-scale: Small-H-NoExt 1.30 MB 0.895 / 0.870 / 0.713; Small-H 1.73 MB 0.899 / 0.876 / 0.728; MobileNetV3 7.03 MB 0.905 / 0.896 / **0.794**; ONNX/TensorRT via a separate project and ncnn README; no speed numbers given — [dlunion/DBFace](https://github.com/dlunion/DBFace).

**Pico and dlib**
- pico: MIT (copyright 2013 Nenad Markus); pixel-intensity-comparison decision-tree cascades (modified Viola-Jones), rotation-invariant binary tests; no benchmark numbers; author says to avoid it for appearance-variable classes; repo metadata last push 2020-09-13 — [nenadmarkus/pico](https://github.com/nenadmarkus/pico).
- dlib: BSL-1.0 (repo metadata, pushed 2026-11-17). Its HOG detector "only works on frontal views of the face" and struggles at extreme angles; the CNN (MMOD) detector is described as handling varying angles and occlusion — [PyImageSearch dlib HOG vs CNN](https://pyimagesearch.com/2021/04/19/face-detection-with-dlib-hog-and-cnn/). On a "distinctive human appearance" dataset dlib scored 65% vs MTCNN 77% — [arXiv 2111.00660](https://arxiv.org/pdf/2111.00660). One comparative study ranked MMOD lowest among tested detectors — [Comparative Study PDF](https://researchgate.net/profile/Eranda-Jayatunga/publication/357613201_Comparative_Study_of_Face_Detection_Methods_for_Robust_Face_Recognition_Systems/links/61e0641070db8b034c90148a/Comparative-Study-of-Face-Detection-Methods-for-Robust-Face-Recognition-Systems.pdf).

**EgoBlur (Meta)**
- Apache-2.0 model license; TorchScript `.jit` files (Gen1/Gen2 for Aria glasses); CPU-only on macOS is "very slow", recommends CUDA Linux; no published accuracy numbers on the README — [facebookresearch/EgoBlur README](https://raw.githubusercontent.com/facebookresearch/EgoBlur/main/README.md). Not CPU-laptop friendly as shipped.

### Inferences
- WIDER FACE *Hard* contains the tiny, blurred, heavily occluded and atypical-pose faces, so Hard AP is the only widely published number that proxies "partially occluded / sideways" robustness; none of the sources publish a dedicated occlusion-only or profile-only split for these specific models. The ranking for CPU-feasible, permissive-code detectors by Hard AP is: RetinaFace-MNetV2 (UniFace ONNX, 86.6) > RetinaFace-MNet0.25 (~81) > DBFace-MBV3 (79.4; no license) > CenterFace single-scale (78.2) > libfacedetection/YuNet (75–77) > SCRFD_500M (68.5; non-commercial) > UltraFace-RFB-640 (57.9) >> UltraFace-320 (43.8).
- YuNet is roughly 5–10x faster than any other option on a desktop CPU (0.69 ms at 160x120 vs. several ms for RetinaFace/SCRFD at VGA), which leaves budget for running a second detector or a landmark tracker on every frame.
- BlazeFace's own attribute limits (≥70% of face inside the frame, ≥20% image size, yaw ≤90°) line up almost exactly with Garim's failure cases (partially out of frame, turned sideways), so BlazeFace alone is the weakest choice for the hard requirement, even though it is the fastest and cleanest-licensed.
- For an MIT-licensed, globally distributed freeware app, the practical "clean" detector tier is: YuNet (MIT model + Apache-2.0 zoo + BSD-3 reference) and RetinaFace retrains (MIT code), with the shared caveat that WIDER FACE training data is CC BY-NC-ND per Hugging Face — a lawyer question about whether weights are "derivative works", not something any repo resolves. SCRFD weights, all Ultralytics-derived YOLO-face weights, and CrowdHuman-trained models are out unless relicensed or retrained on permissive data.

### Gaps
- No source gave occlusion-specific (e.g., MAFA masked-face) or profile-specific AP for YuNet, SCRFD, RetinaFace, or YOLO-face; the search budget was exhausted before MAFA/DARK FACE low-light benchmarks could be retrieved.
- Official WIDER FACE page license text could not be fetched (HTTP 503); the CC BY-NC-ND 4.0 figure comes from the Hugging Face card only.
- No published CPU FPS for RetinaFace-MNet0.25/UniFace ONNX models on x86 laptops; CenterFace and SCRFD numbers are GPU-only or hardware-unspecified.
- DBFace and PFLD-pytorch have no license file; CenterFace license is from repo metadata (MIT) but the README does not restate it.

---

## KQ2. Which landmark / mesh models keep tracking during partial occlusion?

### Takeaway
MediaPipe Face Landmarker (478 pts, Apache-2.0, 3.76 MB bundle) and OpenSeeFace (BSD-2-Clause, 68-pt, CPU 44–213 FPS) are the two production-grade CPU landmark trackers with explicit "track from previous frame, re-detect only when lost" logic; MediaPipe's card declares faces <50% visible or >80° rotated out of scope, while OpenSeeFace's author claims robustness to partial occlusion, glasses and bad lighting and ships a 5-frame grace period (`discard_after`). 3DDFA_V2 (MIT, 0.85–3.3M params, 1.4–4.4 ms/face CPU) also tracks "by alignment" without re-detection but fails beyond 90° head pose.

### Cited Findings

**MediaPipe Face Mesh / Face Landmarker**
- Face Mesh V2 model card (Sept 15 2022, Apache-2.0): MobileNetV2-like; input = face crop with 25% margin resized to 256x256; outputs 478 3D landmarks plus a "face flag indicating the likelihood of the face being present in the input image. Used in tracking mode to detect that the face was lost and the face detector should be applied to obtain a new face position. Face probability threshold is set at 0.5 by default"; "The model is intended to be used primarily in the tracking mode"; not suitable for faces "looking away from the camera (more than 80°)", "inclined from the vertical orientation (more than 8°)", "only partially visible (less than 50% of the face)"; tolerant to 10% shift/scale and 8° roll; two evaluation modes: TRACKING (crop from previous frame's prediction) and REACQUISITION (external BlazeFace detector run over whole frame on first frame or when tracking is lost) — [Face Mesh V2 Model Card PDF](https://storage.googleapis.com/mediapipe-assets/Model%20Card%20MediaPipe%20Face%20Mesh%20V2.pdf).
- HF model card for the task bundle: `face_landmarker.task` 3.76 MB fp16 = detector 229.7 KB + landmarks 2.55 MB + blendshapes 955.3 KB + geometry 19.4 KB; Apache-2.0; landmark IOD error 2.62% tracking vs 3.24% reacquisition (human inter-annotator 2.56%); out of scope ">80° rotated" and "<50% visible" — [litert-community/MediaPipe-FaceLandmarker](https://huggingface.co/litert-community/MediaPipe-FaceLandmarker).
- Legacy Face Mesh docs: "the crops can also be generated based on the face landmarks identified in the previous frame, and only when the landmark model could no longer identify face presence is the face detector invoked to relocalize the face"; `static_image_mode=false` tracks landmarks between detections; `min_tracking_confidence` (default 0.5) — if the landmark-model presence score falls below it "face detection will be invoked automatically on the next input image"; `refine_landmarks` enables the Attention Mesh adding iris landmarks (468 → 478) — [MediaPipe Face Mesh solution docs mirror](https://chuoling.github.io/mediapipe/solutions/face_mesh.html).
- Current Tasks API: `min_face_detection_confidence`, `min_face_presence_confidence`, `min_tracking_confidence` (all default 0.5); detector = BlazeFace short-range 128x128, landmarker 256x256, blendshape 1x146x2, fp16; temporal smoothing applied when numFaces = 1 — [MediaPipe Face Landmarker guide](https://developers.google.com/edge/mediapipe/solutions/vision/face_landmarker).

**OpenSeeFace**
- BSD-2-Clause for code and models (repo metadata, pushed 2026-09-18, 2.1k stars); landmark model MobileNetV3-based, ~iBUG-68 points, ONNX for ONNX Runtime; detection via a custom heatmap-regression detector or RetinaFace converted to ONNX at 640x640; speed single face, single CPU core: model -1 213 FPS, 0 68 FPS, 1 59 FPS, 2 50 FPS, 3 (default) 44 FPS; README: tracking "seems to be quite robust even with partial occlusion of the face, glasses or bad lighting conditions", performs well in low light / high noise / low resolution, and compared to MediaPipe is "more stable in challenging conditions" (eye tracking less accurate) — [emilianavt/OpenSeeFace](https://github.com/emilianavt/OpenSeeFace).
- tracker.py persistence logic: previous-frame boxes are always re-tried (`new_faces` starts from `self.faces`); detector runs only when `detected == 0` or `detected < max_faces` and `wait_count >= scan_every` (default 3); crops padded 10% horizontally / 12.5% vertically; previous-frame boxes get a +0.1 confidence bonus favoring continuity; `detection_threshold=0.6`, landmark `threshold=0.6` (0.87 for model_type<0); `discard_after=5` — on frames with no valid face, `discard` increments and old boxes are kept (optionally grown by `bbox_growth`) until `discard > discard_after`, then `self.faces` is cleared; `try_hard` adds a full-frame candidate box and runs both detectors — [OpenSeeFace tracker.py](https://raw.githubusercontent.com/emilianavt/OpenSeeFace/master/tracker.py).

**3DDFA_V2**
- MIT; MobileNet backbone 120x120, 3.27M params, 183.5M MACs; MobileNet x0.5 0.85M params, 49.5M MACs; ONNX Runtime on i5-8259U: 4.4 / 2.25 / 1.35 ms (1/2/4 threads) and 1.37 / 0.7 / 0.5 ms for x0.5; FaceBoxes detector ~15 ms for 720p; video tracking "is simply by alignment" (no re-detection every frame); alignment can fail "if head pose exceeds 90° or motion is too fast"; tracking-state threshold described as "unstable" — [cleardusk/3DDFA_V2 readme](https://raw.githubusercontent.com/cleardusk/3DDFA_V2/master/readme.md). Repo metadata: last push 2024-02-02.

**SynergyNet, DSFNet, face-alignment, PFLD, InsightFace 2d106det**
- SynergyNet: MIT (repo metadata, pushed 2026-02-24). On the AFLW2000-3D occlusion benchmark (lower is better), DSFNet paper reports SynergyNet 2.05 / 2.49 / 3.52 vs 3DDFA-V2 2.84 / 3.03 / 4.13 across three subsets; its authors say SynergyNet has "certain robustness to large view angles" while DECA/SADRNet handle some occlusion types and DSFNet claims to be the only one robust to both — [DSFNet CVPR 2023](https://openaccess.thecvf.com/content/CVPR2023/papers/Li_DSFNet_Dual_Space_Fusion_Network_for_Occlusion-Robust_3D_Dense_Face_CVPR_2023_paper.pdf).
- 1adrianb/face-alignment (FAN, 2D/3D 68 pts): BSD-3-Clause, pushed 2026-04-06, 7.5k stars (repo metadata). Heavy (ResNet-based hourglass) — no CPU FPS found.
- polarisZhao/PFLD-pytorch: no license file (repo metadata None), last push 2022-06-21.
- InsightFace 2d106det: covered by the InsightFace model-zoo "non-commercial research purposes only" statement — [insightface model_zoo README](https://github.com/deepinsight/insightface/blob/master/model_zoo/README.md).

### Inferences
- MediaPipe's Face Landmarker embodies the exact "landmark tracking continues when detection fails" pattern Garim needs (detector only on reacquisition), but its own card caps robustness at ≥50% visible / ≤80° rotation; so a hand fully covering half the face or a full profile will drop the face-presence flag and trigger reacquisition, which BlazeFace (≥70% in-frame, ≤90° yaw) may then fail. A grace-period layer on top (see KQ7) is still required.
- OpenSeeFace is the only landmark tracker found whose author explicitly claims robustness to partial occlusion/glasses/low light and whose code already implements a frame-count grace period and bbox growth on loss. Its ONNX models + BSD-2 license make it directly portable to Rust via `ort`, though the Python pre/post-processing (heatmap decode, PnP) would need porting.
- 3DDFA_V2 x0.5 at ~1 ms/face is the cheapest dense-landmark option for CPU and MIT-licensed, but its "unstable" tracking threshold and 90° failure mean it is a secondary, not primary, persistence mechanism.

### Gaps
- No quantitative occlusion benchmark for MediaPipe Face Landmarker or OpenSeeFace beyond the authors' qualitative statements; the DSFNet occlusion numbers cover only 3DDFA_V2 and SynergyNet.
- OpenSeeFace model file sizes were not stated on the README.
- SynergyNet/face-alignment CPU latency not found.

---

## KQ3. Which multi-object trackers (ByteTrack, OC-SORT, BoT-SORT, SORT, Norfair) have Rust ports or pure-Rust crates?

### Takeaway
There are now several pure-Rust MOT crates: `trackforge` (MIT, v0.5.1 Nov 2026: SORT, ByteTrack, OC-SORT, Deep OC-SORT, BoT-SORT, DeepSORT, TrackTrack), `edgefirst-tracker` (Apache-2.0, v0.41.0 Nov 2026, ByteTrack with time-based track lifespan), `mot-rs` (IoU/centroid/ByteTrack with `max_no_match`/`max_disappeared` frame or seconds limits), `yscv-track` (MIT/Apache-2.0, DeepSORT+ByteTrack) and the older `similari` (Apache-2.0, SORT/VisualSORT, last crates.io release 2023). Norfair has no Rust port; the reference Python trackers are MIT (ByteTrack, OC-SORT, BoT-SORT), BSD-3 (Norfair) and GPL-3.0 (abewley/sort).

### Cited Findings
- **ByteTrack (reference)**: MIT; MOT17 test MOTA 80.3, IDF1 77.3, HOTA 63.1, 29.6 FPS (30 FPS on V100); deploy examples for ONNX/ONNXRuntime, TensorRT (Python & C++), ncnn C++, DeepStream — [ifzhang/ByteTrack](https://github.com/ifzhang/ByteTrack). Algorithm details from `byte_tracker.py`: `buffer_size = int(frame_rate/30 * track_buffer)`, `max_time_lost = buffer_size`; detections split into high (> `track_thresh`), low (0.1 < s < `track_thresh`), discarded (<0.1); stage 1 matches tracked+lost tracks (Kalman-predicted) to high-score boxes with `match_thresh`; stage 2 matches remaining tracked tracks to low-score boxes at IoU 0.5; unmatched tracks → Lost; lost tracks keep being Kalman-predicted with velocity zeroed (extrapolated roughly in place) and are `re_activate`d with the same ID when matched; Lost → Removed when `frame_id - end_frame > max_time_lost`; new tracks need score ≥ `track_thresh + 0.1` — [ByteTrack byte_tracker.py](https://raw.githubusercontent.com/ifzhang/ByteTrack/main/yolox/tracker/byte_tracker.py).
- **OC-SORT**: MIT (repo metadata, pushed 2026-04-21). **BoT-SORT**: MIT (pushed 2024-08-08). **abewley/sort**: GPL-3.0 (pushed 2023-11-28). **Norfair**: BSD-3-Clause, pushed 2025-04-30; "Any detector expressing its detections as a series of (x, y) coordinates can be used", including keypoints; estimates future positions from past positions (Kalman) — [tryolabs/norfair](https://github.com/tryolabs/norfair).
- **trackforge** (Rust): MIT; ByteTrack, DeepSORT, OC-SORT, Deep OC-SORT, BoT-SORT, TrackTrack, SORT; "CPU glue between GPU-based object detectors and your tracking pipeline"; no image codecs in default build; `track_buffer`/`match_thresh` (ByteTrack, BoT-SORT), `max_age`/`n_init` (DeepSORT), `max_age`/`min_hits` (OC-SORT, TrackTrack); PyO3 Python bindings; "Under active development"; crates.io v0.5.1 published 2026-11-01, 15.3k downloads, MSRV 1.92; the `examples/ultralytics` crate depends on AGPL `ultralytics-inference` (separate crate) — [onuralpszr/trackforge](https://github.com/onuralpszr/trackforge); [crates.io trackforge](https://crates.io/crates/trackforge).
- **edgefirst-tracker** (Rust): Apache-2.0; ByteTrack with two-pass association + Kalman; params `track_high_conf` 0.7, `track_iou` 0.25, `track_update` 0.25, `track_extra_lifespan` 500,000,000 ns (time-based survival without detections); deps nalgebra, ndarray, lapjv; no OpenCV; v0.41.0 2026-11-16 — [docs.rs edgefirst-tracker](https://docs.rs/crate/edgefirst-tracker/latest).
- **mot-rs** (Rust, LdDl): IoUTracker (IoU + center distance), ByteTracker (greedy or Hungarian via `pathfinding`), SimpleTracker (centroid); Kalman 4D (x,y,vx,vy) and 8D bbox (cx,cy,w,h + velocities) via `kalman-rust`; lifetime: `max_no_match` / `max_disappeared` frames (0 = drop on first miss) or `set_max_lost_seconds` time-based override; SORT not implemented yet; v0.6.6 2026-11-10; no license detected in repo metadata (crates.io shows 30k downloads) — [docs.rs mot-rs](https://docs.rs/crate/mot-rs/latest).
- **yscv-track** (Rust): MIT OR Apache-2.0 (crates.io); DeepSORT (appearance + motion) and ByteTrack; Kalman constant-velocity + Hungarian; Re-ID gallery 100 features/track FIFO; v0.2.0 2026-10-01; depends on `yscv-detect`/`yscv-tensor` — [docs.rs yscv-track](https://docs.rs/crate/yscv-track/latest).
- **similari** (Rust + Python): Apache-2.0; SORT (IoU or Mahalanobis, axis-aligned or oriented boxes), Batch SORT, VisualSORT (DeepSORT-like), Kalman filters for bbox / 2D point / point-vector (keypoint tracker); Python package `similari-trackers-rs`; crates.io last release 0.26.2 on 2023-05-13 (97.5k downloads); repo pushed 2025-03-26 — [insight-platform/Similari](https://github.com/insight-platform/Similari); [crates.io similari](https://crates.io/crates/similari).
- `usls` lists ByteTrack in its model table but with every column ❌ (not yet supported) — [usls README](https://raw.githubusercontent.com/jamjamjon/usls/main/README.md).

### Inferences
- For a single-user webcam filter, a full MOT (ByteTrack) is over-specified; what matters is the Kalman predict-while-lost + `track_buffer`/`max_time_lost` mechanism, which `mot-rs` (frames or seconds), `edgefirst-tracker` (nanoseconds) and `trackforge` (`track_buffer`) all expose. `trackforge` is the broadest and MIT; `edgefirst-tracker` is the most actively versioned Apache-2.0 option; `similari` is effectively dormant on crates.io.
- Because these crates are detector-agnostic (boxes + scores in, tracks out), any face detector (YuNet/RetinaFace) can feed them; ByteTrack's low-score second pass is directly useful for occluded faces whose detector score drops below the normal threshold but not below 0.1.

### Gaps
- No MOT benchmark numbers (MOTA/HOTA) are published for any of the Rust crates; correctness relative to the Python references is unverified here.
- `mot-rs` license is not detected by repo metadata; must be checked in Cargo.toml before use.

---

## KQ4. What Rust projects already do real-time face detection from a webcam (ort / tract / candle / mediapipe / OpenCV)?

### Takeaway
The Rust ecosystem has the building blocks but no maintained end-to-end webcam face-privacy app: `ort` 2.0.0-rc.15 (ONNX Runtime 1.31), `tract` 0.23.11, `opencv` 0.102.0 (exposes `FaceDetectorYN`/YuNet), `nokhwa` 0.10.11 for capture, plus face crates `face_id` (SCRFD+ArcFace via ort, Apache-2.0 code, Oct 2026), `rusty_scrfd` (MIT, Aug 2026), `rust-faces` (MIT, BlazeFace/MTCNN, last release 2023), `od_opencv` (MIT, YuNet via OpenCV DNN), `usls` (MIT, 100+ models via ort but no face detector listed), `mediapipe-rs` (Apache-2.0, WasmEdge WASI-NN only), `rs-face-detection-tflite` (MIT, 2024) and `infercam_onnx` (UltraFace on tract, webcam via rscam, 2024). Candle has no face detection example.

### Cited Findings
**Inference engines and capture (crates.io, checked 2026-11-29)**
- `ort` 2.0.0-rc.15 (2026-10-19), MIT OR Apache-2.0, "A safe Rust wrapper for ONNX Runtime 1.31", 28.2M downloads — [crates.io ort](https://crates.io/crates/ort). ort examples: yolov8, modnet (portrait matting), web-hands (browser webcam hand detection), phi-3-vision, gpt2, etc.; no face example — [pykeio/ort examples](https://github.com/pykeio/ort/tree/main/examples).
- `tract` 0.23.11 (2026-11-27), MIT OR Apache-2.0, "Tiny, no-nonsense, self contained, TensorFlow and ONNX inference" — [crates.io tract](https://crates.io/crates/tract).
- `candle-core` 0.11.1 (2026-10-31), 12.8M downloads — [crates.io candle-core](https://crates.io/crates/candle-core). The candle-examples listing (beit … vit, incl. segment-anything, segformer, dinov2, depth_anything_v2) shows **no face detection, YOLO, RT-DETR, or pose example** — [candle-examples](https://github.com/huggingface/candle/tree/main/candle-examples/examples).
- `opencv` 0.102.0 (2026-11-08), 5.4M downloads; `opencv::objdetect::FaceDetectorYN` is exposed with `create`, `detect`, `set_input_size`, `set_score_threshold`, `set_nms_threshold`, `set_top_k` — [docs.rs FaceDetectorYN](https://docs.rs/opencv/latest/opencv/objdetect/struct.FaceDetectorYN.html).
- `nokhwa` 0.10.11 (2026-05-15), Apache-2.0, cross-platform webcam capture, 815k downloads — [crates.io nokhwa](https://crates.io/crates/nokhwa).
- `tflite` 0.9.8 (2024-06-24), MIT/Apache-2.0, TensorFlow Lite bindings — [crates.io tflite](https://crates.io/crates/tflite). `ncnn-rs` 0.1.1 (2021-12-19), Apache-2.0, rust-ncnn repo last push 2023-12-19 (stale) — [crates.io ncnn-rs](https://crates.io/crates/ncnn-rs).

**Face-specific Rust crates/projects**
- `face_id` 0.6.0 (2026-10-25): code Apache-2.0; SCRFD detection (500m, 1g, 2.5g_bnkps, 10g_bnkps, 34g, 34g_gnkps; 3.6–11.8 ms, hardware unspecified; best WF 96.17 / 95.19 / 84.88) + ArcFace `w600k_r50.onnx` from InsightFace Buffalo_L; auto-download from Hugging Face; CUDA/TensorRT/CoreML/DirectML/OpenVINO cargo features; model licenses not stated (upstream InsightFace = non-commercial); no webcam/real-time support mentioned — [RuurdBijlsma/face_id-rs](https://github.com/RuurdBijlsma/face_id-rs); crates.io license field "non-standard" — [crates.io face_id](https://crates.io/crates/face_id).
- `rusty_scrfd` 2.0.1 (2026-08-08), MIT, SCRFD via ONNX Runtime with OpenCV integration, bbox + keypoints — [crates.io rusty_scrfd](https://crates.io/crates/rusty_scrfd); repo prabhat0206/scrfd MIT, pushed 2026-10-06.
- `rust-faces` 1.0.0 (2023-08-11), MIT; BlazeFace 320/640 (from zineos/blazeface) and MTCNN (timesler/facenet-pytorch) on ort ~1.14; CPU benchmarks BlazeFace320 2.78 ms, BlazeFace640 3.34 ms, MTCNN 13.1 ms; Python bindings `py_rust_faces`; repo pushed 2024-07-09, 32 stars (effectively unmaintained) — [rustybuilder/rust-faces](https://github.com/rustybuilder/rust-faces).
- `od_opencv` 0.10.1 (2026-05-19), MIT, YOLO v3/4/7/8 + YuNet face detection via OpenCV DNN, default ORT backend — [docs.rs od_opencv](https://docs.rs/crate/od_opencv/latest).
- `usls` 0.2.0-alpha.3 (2026-02-05; repo pushed 2026-07-30), MIT, ort-based (ONNX Runtime ≥1.22), CPU/CUDA/TensorRT/CoreML/OpenVINO/DirectML; supports YOLOv5–YOLO26 (det/seg/pose), RT-DETR v1/v2/v4, RF-DETR, D-FINE, DEIM/DEIMv2, PP-PicoDet, RTMPose/DWPose/RTMO, Sapiens, MediaPipe Selfie segmentation, MODNet, BiRefNet/RMBG/BEN2, SAM family, MobileGaze; **no face detector (RetinaFace/YuNet/SCRFD/BlazeFace) listed** — [usls README](https://raw.githubusercontent.com/jamjamjon/usls/main/README.md). (A search snippet mentioned a "face-landmark example" in a fork; not confirmed upstream.)
- `insightface` 0.0.3 (2025-08-16), InsightFace detection/face-swap models, 3.7k downloads, repo xclud/rust_insightface no license detected — [crates.io insightface](https://crates.io/crates/insightface).
- `mediapipe-rs` (WasmEdge): Apache-2.0; face detection, face landmark, image segmentation (pose listed in Status); runs via WasmEdge WASI-NN TFLite on `wasm32-wasip1`, not native; repo pushed 2026-09-18, 253 stars; not published on crates.io under that name (lookup returned not found) — [WasmEdge/mediapipe-rs](https://github.com/WasmEdge/mediapipe-rs).
- `rs-face-detection-tflite` (okieraised): MIT; Rust port of MediaPipe face detection / face landmark / iris models, requires OpenCV + opencv-rust, last push 2024-10-16, 16 stars — [okieraised/rs-face-detection-tflite](https://github.com/okieraised/rs-face-detection-tflite).
- `infercam_onnx` (sgasse): UltraFace on tract-onnx, webcam via `rscam` (/dev/video0, Linux only), client/server over TCP with axum/tokio, turbojpeg decode ~15 ms; LICENSE-APACHE in repo; last push 2024-09-14, 18 stars — [sgasse/infercam_onnx](https://github.com/sgasse/infercam_onnx). Author noted choosing tract because the onnxruntime crate "seems to be a lot less active than tract" (pre-ort era).
- `gmforge/mask`: Rust + TensorFlow Lite with MediaPipe `face_landmark.tflite`; author reports it "seems to not be able to detect winks, large open mouths and eyes, or puckered lips" — [gmforge/mask](https://github.com/gmforge/mask).

### Inferences
- The most direct Rust path for Garim is: `nokhwa` capture → YuNet ONNX via `ort` (or via `opencv::objdetect::FaceDetectorYN`) → a Kalman/ByteTrack crate (`trackforge`/`mot-rs`/`edgefirst-tracker`). All of those are MIT/Apache and actively released in 2026. Every existing Rust *face* crate either wraps non-commercial InsightFace weights (`face_id`, `rusty_scrfd`, `insightface`) or is stale (`rust-faces`, `rs-face-detection-tflite`, `infercam_onnx`).
- Running MediaPipe Face Landmarker natively from Rust means either (a) `tflite` crate (last release 2024) with the `.tflite` files extracted from `face_landmarker.task`, (b) porting pre/post-processing yourself on top of `ort` with a TFLite→ONNX conversion, or (c) the Wasm-only `mediapipe-rs`; none is turnkey.

### Gaps
- GitHub code search was unavailable in this session (API access blocked), so there may be additional small Rust webcam face demos not surfaced here.
- No Rust project was found that combines webcam + face detection + tracking + virtual camera output.

---

## KQ5. Existing projects (any language) doing the privacy-cover use case, and how they handle losing the face

### Takeaway
Existing face-anonymizers are almost all per-frame, detection-only Python/CLI tools (deface, OpenVINO anonymizer, LearnOpenCV YuNet blur) with no loss handling; the only ones with temporal logic are OBS plugins — `obs-detect` (GPL-2.0, SORT tracking + blur/pixelate/solid masks, **archived Dec 2024**) and `obs-face-tracker` (GPL-2.0, dlib tracking, for framing not privacy) — and CMU's RTFace (Apache-2.0, dlib + tracking, dormant). No project was found that implements "fail closed" (cover the whole frame when the face is lost).

### Cited Findings
- **deface** (ORB-HD): MIT; CenterFace trained on WIDER FACE; ONNX Runtime optional backend (CUDA/DirectML/OpenVINO); `--thresh` default 0.2, `--mask-scale` default 1.3; each frame processed "independently", no tracking; repo pushed 2024-10-13, 1.6k stars — [ORB-HD/deface](https://github.com/ORB-HD/deface).
- **obs-detect** (royshil): GPL-2.0 (Hungarian algorithm from munkres-cpp GPLv2); EdgeYOLO (80 classes, s/m/l) + YuNet face detection (added v0.0.3) + custom ONNX; masks: blur, pixelate, solid color, transparent, binary mask output for other plugins; tracking modes single/biggest/oldest/all with zoom + smooth transition using SORT; README says the project is stalled and the repository is archived as of 2024-12-18 (repo metadata archived=True) — [royshil/obs-detect](https://github.com/royshil/obs-detect); [OBS forum listing](https://obsproject.com/forum/resources/detect-object-detection-tracking-built-in-obs.1911/).
- **obs-face-tracker** (norihiro): GPL-2.0, pushed 2026-11-22, 488 stars; crops/zooms to the tracked face using dlib detection + object tracking; does not blur — [norihiro/obs-face-tracker](https://github.com/norihiro/obs-face-tracker); [OBS forum](https://obsproject.com/forum/resources/face-tracker.1294).
- **RTFace** (CMU): Apache-2.0; "selectively blurs a person's face based on his identity in real-time", uses object tracking to keep up speed, dlib detection + OpenFace recognition; repo last push 2022-11-22 — [cmusatyalab/rtface](https://github.com/cmusatyalab/rtface); [CMU page](https://www.cmu.edu/scs/edgecomputing/software/rtface.html).
- **OpenVINO Real-Time Face Anonymizer** (animikhaich): MIT; blurs faces in real time on a single CPU; pushed 2025-10-31, 9 stars — [animikhaich/OpenVINO-Real-Time-Face-Anonymizer](https://github.com/animikhaich/OpenVINO-Real-Time-Face-Anonymizer).
- **Real-Time Face Blur** (aniaggarwal): whitelist faces to keep unblurred; "faster than real time on a laptop CPU" — [face-blur-rt](https://aniaggarwal.github.io/face-blur-rt).
- **LearnOpenCV YuNet blur/pixelate tutorial** (webcam, per-frame) — [learnopencv.com](https://learnopencv.com/face-blur-pixelation-opencv-yunet/). **UniFace** has an "anonymize stream" recipe and privacy module — [UniFace anonymize-stream](https://yakhyo.github.io/uniface/recipes/anonymize-stream).
- **EgoBlur** (Meta): Apache-2.0 model; egocentric (Aria) video; TorchScript; CPU "very slow" — [EgoBlur README](https://raw.githubusercontent.com/facebookresearch/EgoBlur/main/README.md).
- **OBS Composite Blur** can use another OBS source/scene as a blur mask (pairable with a separate face-mask source) — [finitesingularity/obs-composite-blur](https://github.com/finitesingularity/obs-composite-blur).

### Inferences
- The only maintained anonymizer that fed live video to a video-call app was obs-detect (through OBS Virtual Camera) and it is now archived; the niche "always-covered webcam filter with fail-safe" appears to be unoccupied in open source, especially in Rust.
- No surveyed project treats "face lost" as a privacy failure; all of them simply stop drawing the mask. The design patterns in KQ7 therefore have to be assembled from the MOT and landmark-tracker codebases rather than copied from an existing anonymizer.

### Gaps
- Could not search for Korean-language or closed-source webcam privacy apps (search budget exhausted).
- Did not verify whether any virtual-camera Rust crate exists; out of this note's scope.

---

## KQ6. Head / person detection fallbacks and their licenses

### Takeaway
Permissively licensed, CPU-friendly fallbacks exist for *person* detection (MediaPipe BlazePose detector/Pose Landmarker and Selfie Segmentation, Apache-2.0; YOLOX, RT-DETR, D-FINE Apache-2.0; OpenCV Zoo MP-PersonDet 7.65 ms / PP-HumanSeg 5.59 ms on a 12700K), but *head* detectors are mostly trained on CrowdHuman, whose terms restrict to "non-commercial research and educational purposes", or on SCUT-HEAD via AGPL Ultralytics code.

### Cited Findings
- **CrowdHuman terms**: "You will use the data only for non-commercial research and educational purposes" (Megvii) — [crowdhuman.org download page](https://www.crowdhuman.org/download.html); annotations per person: head box, visible-body box, full-body box; 15k train / 4.37k val / 5k test, ~470K instances, ~23 persons/image "with various kinds of occlusion" — [crowdhuman.org](https://www.crowdhuman.org/).
- CrowdHuman-trained head detectors: "PHD Person + Head Detection" YOLOv11s ONNX (`yolov11_phd_s.onnx`, classes 0=person 1=head, license openrail++, no mAP given) — [HF Sharath33/Person](https://huggingface.co/Sharath33/Person/blob/main/README.md); yakhyo/yolov5-crowdhuman-onnx (YOLOv5m 84 MB, 21.2M params, no license detected) — [yolov5-crowdhuman-onnx](https://yakhyo.github.io/yolov5-crowdhuman-onnx); Owen718/Head-Detection-Yolov8 (no license detected, weights on Google Drive) — [Owen718/Head-Detection-Yolov8](https://github.com/Owen718/Head-Detection-Yolov8); `yolov8n_crowdhuman.onnx` ~12 MB with no card — [HF hackhackhack66666](https://huggingface.co/hackhackhack66666/Yolov8n_crowdhuman_ONNX).
- SCUT-HEAD head detector: YOLOv8 (nano/medium) ONNX, MIT model card, trained on SCUT-HEAD Part A+B, no metrics — [HF trysem/YOLOv8_head_detector](https://huggingface.co/trysem/YOLOv8_head_detector/blob/main/README.md). (Ultralytics YOLOv8 code is AGPL-3.0, so the training/inference code license is separate from the MIT weight card.)
- **MediaPipe BlazePose (GHUM 3D) model card**: Apache-2.0; Lite 3 MB (~44 FPS CPU XNNPACK Pixel 3), Full 6 MB (~18 FPS CPU), Heavy 26 MB (~4 FPS CPU); outputs 33 keypoints with visibility/presence ("probability that a keypoint is located within the frame and not occluded"); limitations: tracks one person; out of scope when "Head is not visible" or beyond ~4 m — [BlazePose Model Card PDF](https://storage.googleapis.com/mediapipe-assets/Model%20Card%20BlazePose%20GHUM%203D.pdf).
- **MediaPipe Selfie Segmentation model card**: Apache-2.0, ~249 KB — [selfie-model-card.pdf](https://developers.google.cn/static/ml-kit/images/vision/selfie-segmentation/selfie-model-card.pdf?authuser=1). Qualcomm AI Hub lists the source model as Apache-2.0 — [aihub.qualcomm.com mediapipe_selfie](https://aihub.qualcomm.com/models/mediapipe_selfie). `usls` supports MediaPipe Selfie segmentation and MODNet in Rust — [usls README](https://raw.githubusercontent.com/jamjamjon/usls/main/README.md).
- **OpenCV Zoo (Apache-2.0) person/human models**, CPU mean ms on Intel 12700K / Raspberry Pi 4B: MP-PersonDet (224x224) 7.65 / 105.60; PP-HumanSeg (192x192) 5.59 / 71.35; MP-Pose (256x256) 6.33 / 116.15; MP-PalmDet 5.35 / 97.05 — [opencv_zoo benchmark README](https://github.com/opencv/opencv_zoo/blob/master/benchmark/README.md).
- **General detectors with COCO "person" class**: YOLOX Apache-2.0 (pushed 2025-06-08, 10.7k stars); RT-DETR Apache-2.0 (pushed 2026-10-09); D-FINE Apache-2.0 (pushed 2026-10-05); YOLOv9 GPL-3.0; Ultralytics YOLO8/11/26/27 AGPL-3.0; PaddleDetection (PP-PicoDet) — all per repo metadata; usls runs YOLOX-free alternatives (RT-DETR, D-FINE, DEIM, PP-PicoDet) on ort — [usls README](https://raw.githubusercontent.com/jamjamjon/usls/main/README.md). Luxonis also hosts an SCRFD *person* detection model — [Luxonis scrfd-person-detection](https://models.luxonis.com/luxonis/scrfd-person-detection/c3830468-3178-4de6-bc09-0543bbe28b1c) (license/provenance not checked).
- `edgefirst-tracker`, `trackforge`, `mot-rs` all accept generic boxes, so the same tracker can hold a person/head track when the face track is lost (see KQ3 sources).

### Inferences
- For a fail-safe layer, MediaPipe Pose's detector stage (or OpenCV Zoo MP-PersonDet, 7.65 ms CPU) plus its nose/eye/ear keypoints with visibility scores gives a head location estimate even when the face detector fails, under Apache-2.0; Selfie Segmentation (249 KB) gives a person mask for "cover the whole person" fallback. These avoid CrowdHuman's non-commercial terms.
- A dedicated head detector would be the ideal "turned-away / hand-over-face" fallback, but every one found is either CrowdHuman-restricted or built on AGPL Ultralytics; training a head detector on a permissive dataset (or deriving a head box from pose keypoints) is the clean route.

### Gaps
- No mAP numbers for any of the lightweight head detectors; SCUT-HEAD's own license was not checked.
- Pose Landmarker Tasks-API page does not state license; the Apache-2.0 figure comes from the BlazePose model card.

---

## KQ7. Fail-safe design patterns (tracking-by-detection, Kalman/ByteTrack, landmark continuation, hysteresis/grace, fail-closed, person fallback)

### Takeaway
The surveyed codebases contain concrete, reusable implementations of every pattern except "fail closed": ByteTrack's lost-track buffer with Kalman prediction and low-score re-association; MediaPipe's landmark-presence flag that gates re-detection; OpenSeeFace's `discard_after` grace period with `bbox_growth`; time-based (`track_extra_lifespan`, `set_max_lost_seconds`) vs frame-based (`track_buffer`, `max_no_match`) persistence in Rust crates. "Fail closed" (cover the full frame or last-known region when confidence is lost) was not found in any project and must be an application-level policy.

### Cited Findings
- **Tracking-by-detection with lost-track buffer (ByteTrack)**: lost tracks remain in the association pool, are Kalman-predicted each frame (velocity zeroed, i.e., held roughly in place), re-activated with same ID on a later match, and removed only when `frame_id - end_frame > max_time_lost`, where `max_time_lost = int(frame_rate/30 * track_buffer)` — [ByteTrack byte_tracker.py](https://raw.githubusercontent.com/ifzhang/ByteTrack/main/yolox/tracker/byte_tracker.py).
- **Low-score recovery (ByteTrack)**: detections with 0.1 < score < `track_thresh` are not discarded but matched to still-unmatched tracks at IoU 0.5 in a second pass — "Low-score boxes are used to recover true objects and filter out background detections" — [ByteTrack README](https://raw.githubusercontent.com/ifzhang/ByteTrack/main/README.md); same file as above for code.
- **Landmark tracking continues until presence drops (MediaPipe)**: face detector invoked "only when the landmark model could no longer identify face presence"; `min_tracking_confidence` (0.5) controls when re-detection fires; Face Mesh V2 outputs an explicit face-presence flag "Used in tracking mode to detect that the face was lost" — [Face Mesh docs](https://chuoling.github.io/mediapipe/solutions/face_mesh.html); [Face Mesh V2 card](https://storage.googleapis.com/mediapipe-assets/Model%20Card%20MediaPipe%20Face%20Mesh%20V2.pdf). Tracking-mode landmark error (2.62% IOD) is lower than reacquisition-mode (3.24%), quantifying the benefit of not re-detecting — [litert-community card](https://huggingface.co/litert-community/MediaPipe-FaceLandmarker).
- **Grace period + box growth on loss (OpenSeeFace)**: `discard_after=5` frames of no valid face before clearing tracked boxes; `bbox_growth` enlarges retained boxes during the grace window; previous-frame boxes get +0.1 confidence bonus (hysteresis favoring continuity); detector re-run only when no/insufficient faces and every `scan_every=3` frames; `try_hard` adds the full frame as a candidate — [OpenSeeFace tracker.py](https://raw.githubusercontent.com/emilianavt/OpenSeeFace/master/tracker.py).
- **Time-based vs frame-based persistence (Rust)**: `edgefirst-tracker` `track_extra_lifespan` default 500,000,000 ns — [docs.rs edgefirst-tracker](https://docs.rs/crate/edgefirst-tracker/latest); `mot-rs` `max_no_match`/`max_disappeared` frames or `set_max_lost_seconds` (seconds take precedence) — [docs.rs mot-rs](https://docs.rs/crate/mot-rs/latest); `trackforge` `track_buffer`, `max_age`, `min_hits`, `n_init` — [trackforge README](https://github.com/onuralpszr/trackforge).
- **Detector-score thresholds are tunable toward recall**: deface default `--thresh 0.2` ("lower it to reduce false negatives") — [ORB-HD/deface](https://github.com/ORB-HD/deface); YuNet `set_score_threshold` exposed in Rust `opencv` — [docs.rs FaceDetectorYN](https://docs.rs/opencv/latest/opencv/objdetect/struct.FaceDetectorYN.html); ByteTrack keeps candidates down to score 0.1 — [byte_tracker.py](https://raw.githubusercontent.com/ifzhang/ByteTrack/main/yolox/tracker/byte_tracker.py).
- **Mask over-coverage**: deface scales masks by 1.3x by default "so they cover the full face" — [ORB-HD/deface](https://github.com/ORB-HD/deface).
- **Person/segmentation fallback building blocks**: BlazePose per-keypoint visibility/presence scores; Selfie Segmentation 249 KB Apache-2.0 (see KQ6 sources).
- **Model-card-stated failure envelopes to design around**: BlazeFace short-range: ≥70% of face box inside image, box ≥20% of image side, yaw ≤90°, roll/pitch ≤45° — [BlazeFace short-range card](https://storage.googleapis.com/mediapipe-assets/MediaPipe%20BlazeFace%20Model%20Card%20(Short%20Range).pdf); Face Mesh V2: ≥50% visible, ≤80° — [Face Mesh V2 card](https://storage.googleapis.com/mediapipe-assets/Model%20Card%20MediaPipe%20Face%20Mesh%20V2.pdf); 3DDFA_V2 alignment fails beyond 90° — [3DDFA_V2 readme](https://raw.githubusercontent.com/cleardusk/3DDFA_V2/master/readme.md).

### Inferences
- A layered Garim pipeline consistent with the sources: (1) YuNet or RetinaFace-MNet at a low score threshold every frame (cheap; 0.7–few ms); (2) a Kalman/ByteTrack-style track with `track_buffer` sized in seconds (not frames, to survive FPS drops) that keeps the cover at the predicted position when detections miss; (3) optional landmark tracker (MediaPipe Face Landmarker or OpenSeeFace) whose presence flag extends the track during partial occlusion; (4) person/pose fallback that re-anchors the cover to the head region derived from pose keypoints when face detection and landmarks both fail; (5) application-level fail-closed: when all tracks exceed their grace period, expand the cover (OpenSeeFace-style `bbox_growth`) and finally cover the whole frame — no surveyed project does step 5, so it is Garim's own contribution.
- Hysteresis should be asymmetric for privacy: fast to *start* covering (accept low-score detections, ByteTrack-style) and slow to *stop* covering (long `max_time_lost`, grace frames) — the opposite of ByteTrack's default of requiring `track_thresh + 0.1` to *create* a track, which should be lowered or bypassed for a single-user filter.

### Gaps
- No published study or project quantifying how long (frames/seconds) a face-privacy mask should persist after detection loss; `discard_after=5` (OpenSeeFace) and ByteTrack's `track_buffer` are the only concrete defaults found, and both are for general tracking not privacy.
- No "fail closed" implementation found to cite.

---

## KQ8. Consolidated license matrix (code vs. model/weights vs. training data)

### Takeaway
Clean for an MIT freeware (code and weights permissive): MediaPipe BlazeFace / Face Landmarker / BlazePose / Selfie Segmentation (Apache-2.0, Google's own data), OpenCV Zoo YuNet (MIT model, Apache-2.0 zoo, BSD-3 reference; WIDER-trained), UltraFace (MIT; WIDER-trained), CenterFace (MIT; WIDER-trained), RetinaFace retrains (MIT code; WIDER-trained), OpenSeeFace (BSD-2), 3DDFA_V2 / SynergyNet (MIT), face-alignment (BSD-3), Rust crates ort/tract/candle/opencv/nokhwa/trackforge/edgefirst-tracker/similari (MIT/Apache). Blocked or risky: InsightFace SCRFD/2d106det weights (non-commercial), all Ultralytics-derived YOLO-face weights/code (AGPL-3.0/GPL-3.0), CrowdHuman-trained head detectors (non-commercial terms), obs-detect/obs-face-tracker (GPL-2.0), DBFace/PFLD (no license), and the unresolved question of WIDER FACE's CC BY-NC-ND 4.0 for any WIDER-trained weights.

### Cited Findings
| Project | Code license | Weights/model terms | Training data | Source |
|---|---|---|---|---|
| OpenCV Zoo YuNet | Apache-2.0 (zoo) | MIT (model dir) | WIDER FACE | [HF card](https://huggingface.co/opencv/face_detection_yunet/blob/main/README.md), repo metadata |
| libfacedetection | BSD-3-Clause agreement | n/a (C++ embedded) | WIDER FACE | [LICENSE](https://raw.githubusercontent.com/ShiqiYu/libfacedetection/master/LICENSE) |
| InsightFace / SCRFD | MIT (code) | "non-commercial research purposes only" | WIDER FACE | [model_zoo README](https://github.com/deepinsight/insightface/blob/master/model_zoo/README.md), [libraries.io](https://libraries.io/pypi/insightface) |
| biubug6 RetinaFace | MIT | not separately stated | WIDER FACE | repo metadata |
| UniFace | MIT | not stated on models page | WIDER FACE ("non-commercial research use" noted) | [models](https://yakhyo.github.io/uniface/models/), [HF weights](https://huggingface.co/yakhyo/uniface-weights) |
| UltraFace | MIT | same | WIDER FACE (faces <10px filtered) | [repo](https://github.com/Linzaer/Ultra-Light-Fast-Generic-Face-Detector-1MB) |
| CenterFace | MIT (repo metadata) | not stated | WIDER FACE | repo metadata |
| DBFace | none detected | none | WIDER FACE | repo metadata |
| yolov5-face / yolov8-face / yolo-face | GPL-3.0 | derived from Ultralytics | WIDER FACE | repo metadata |
| YOLO11Face (zjykzj) | Apache-2.0 repo on ultralytics v8.3.75 (AGPL-3.0) | — | WIDER FACE | [repo](https://github.com/zjykzj/YOLO11Face) |
| ultralytics | AGPL-3.0 (+ paid Enterprise) | — | — | repo metadata |
| MediaPipe (BlazeFace, Face Mesh V2, BlazePose, Selfie Seg) | Apache-2.0 | Apache-2.0 per model cards | Google consented smartphone data | model card PDFs cited above |
| OpenSeeFace | BSD-2-Clause (code + models) | BSD-2-Clause | not stated | [repo](https://github.com/emilianavt/OpenSeeFace) |
| 3DDFA_V2 / SynergyNet | MIT | — | 300W-LP (not checked) | repo metadata |
| face-alignment | BSD-3-Clause | — | — | repo metadata |
| dlib | BSL-1.0 | — | — | repo metadata |
| pico | MIT | cascade not separately licensed | — | [repo](https://github.com/nenadmarkus/pico) |
| EgoBlur | Apache-2.0 (model) | Apache-2.0 | Aria data | [README](https://raw.githubusercontent.com/facebookresearch/EgoBlur/main/README.md) |
| ByteTrack / OC-SORT / BoT-SORT | MIT | — | — | [ByteTrack](https://github.com/ifzhang/ByteTrack), repo metadata |
| Norfair | BSD-3-Clause | — | — | [repo](https://github.com/tryolabs/norfair) |
| abewley/sort | GPL-3.0 | — | — | repo metadata |
| trackforge | MIT | — | — | crates.io |
| edgefirst-tracker | Apache-2.0 | — | — | crates.io |
| similari | Apache-2.0 | — | — | crates.io |
| yscv-track | MIT OR Apache-2.0 | — | — | crates.io |
| mot-rs | not detected | — | — | repo metadata |
| ort / tract / candle-core / tflite | MIT OR Apache-2.0 | — | — | crates.io |
| opencv (Rust) | — (bindings; OpenCV itself Apache-2.0) | — | — | crates.io |
| nokhwa | Apache-2.0 | — | — | crates.io |
| face_id (Rust) | Apache-2.0 | InsightFace weights (non-commercial upstream) | — | [repo](https://github.com/RuurdBijlsma/face_id-rs) |
| rusty_scrfd / insightface (Rust) | MIT / none | InsightFace weights | — | crates.io, repo metadata |
| rust-faces | MIT | BlazeFace (zineos), MTCNN (facenet-pytorch) — not stated | — | [repo](https://github.com/rustybuilder/rust-faces) |
| mediapipe-rs | Apache-2.0 | MediaPipe models | — | [repo](https://github.com/WasmEdge/mediapipe-rs) |
| obs-detect / obs-face-tracker | GPL-2.0 | — | — | repo metadata |
| deface | MIT | CenterFace ONNX | WIDER FACE | [repo](https://github.com/ORB-HD/deface) |
| CrowdHuman-trained heads | varies (openrail++, none) | — | CrowdHuman: non-commercial research/educational only | [crowdhuman.org/download](https://www.crowdhuman.org/download.html) |
| WIDER FACE dataset | — | — | CC BY-NC-ND 4.0 (per HF card) | [HF card](https://huggingface.co/datasets/CUHK-CSE/wider_face/blob/main/README.md) |

### Inferences
- Only the MediaPipe family is free of *both* code and training-data license questions; everything with a WIDER FACE Hard-AP number carries the CC BY-NC-ND dataset caveat, which is an unresolved legal question (model-weights-as-derivative-works) rather than a repository fact. For a globally distributed MIT freeware including Korea, this should be reviewed by counsel; retraining YuNet/RetinaFace on a permissively licensed face dataset would remove the caveat but no such weights were found in this research.
- Luxonis's "Apache 2.0" SCRFD listing contradicts upstream InsightFace terms; treat as unreliable.

### Gaps
- Licenses of 300W-LP (3DDFA_V2/SynergyNet training data), SCUT-HEAD, and the zineos/BlazeFace ONNX conversion used by rust-faces were not checked.
- Maintenance status (last push) for projects where ecosyste.ms returned no record (ByteTrack) is unverified beyond the GitHub page.
