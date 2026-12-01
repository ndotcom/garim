// SPDX-License-Identifier: GPL-3.0-or-later
//! Tool for track B3's spike (not product code): feeds a `v4l2loopback`
//! device with a drawn test picture, and watches the module's client-usage
//! event. `platform/linux/spike/README.md` says how a run is made.
//!
//! ```text
//! spike_b3 feed <node> <width>x<height> <yuyv|i420> <fps> [--frames <n>] [--hold-after-one] [--no-parm]
//! spike_b3 watch-usage <node>
//! ```
//!
//! `feed` checks that the node's driver is `v4l2 loopback`, sets the output
//! format (and, unless `--no-parm`, the frame interval), then writes one
//! whole frame per `write` on an absolute schedule; a frame more than one
//! period late is written at once and the schedule restarts from it, so a
//! stall is never followed by a burst. No `STREAMON`: the module starts the
//! output stream on the first `write`. `--frames <n>` stops after `n`
//! frames; `--hold-after-one` writes one frame and keeps the descriptor
//! open until killed; otherwise it runs until killed.
//!
//! `watch-usage` opens the node, makes the same driver check, subscribes
//! with `SEND_INITIAL` to the module's client-usage event (0x10E00001) and
//! to 0x08000000 (the id a distribution patch is said to send), and prints
//! every event; when neither subscription succeeds it stops with
//! `error_step=subscribe`.
//!
//! Every output line is `key=value ...` ending with `epoch_ms=` (the
//! realtime clock). Exit status: 0 done; 1 output failed; 2 usage; 5 a
//! device call failed (`error_step=` names it); 7 not Linux.
//!
//! Everything lives in the `linux` module; on other systems only the stub
//! `main` builds, so this file's tests run on Linux only.
//!
//! Privacy: the only pixels are the tool's own drawing; it reads no camera.
//!
//! The V4L2 definitions are written by hand on `uoctl` as in
//! `garim-capture/src/linux/sys.rs`: every request number, struct size and
//! field offset used is asserted at compile time against the values a small
//! C program (`sizeof`, `offsetof` and each `VIDIOC_*` of
//! `linux/videodev2.h`; kept outside the repository) printed when compiled
//! against Debian trixie's `linux-libc-dev` 6.12.118-1 with
//! `gcc -O0 probe.c`, in `docker run --platform linux/arm64
//! debian:trixie-slim` and again in `--platform linux/amd64`. The output was
//! identical on aarch64 and x86_64:
//!
//! ```text
//! size v4l2_capability 104      card 16, bus_info 48, version 80,
//!                               capabilities 84, device_caps 88
//! size v4l2_pix_format 48       pixelformat 8, field 12, bytesperline 16,
//!                               sizeimage 20, colorspace 24
//! size v4l2_format 208          fmt 8
//! size v4l2_fract 8
//! size v4l2_outputparm 40       outputmode 4, timeperframe 8, extendedmode 16,
//!                               writebuffers 20, reserved 24
//! size v4l2_streamparm 204      parm 4
//! size v4l2_event_subscription 32  id 4, flags 8, reserved 12
//! size v4l2_event 136           u 8 (64 bytes), pending 72, sequence 76,
//!                               timestamp 80, id 96, reserved 100
//! VIDIOC_QUERYCAP 0x80685600  VIDIOC_S_FMT 0xc0d05605  VIDIOC_S_PARM 0xc0cc5616
//! VIDIOC_SUBSCRIBE_EVENT 0x4020565a  VIDIOC_DQEVENT 0x80885659
//! V4L2_BUF_TYPE_VIDEO_OUTPUT 0x2  V4L2_FIELD_NONE 0x1
//! V4L2_PIX_FMT_YUYV 0x56595559  V4L2_PIX_FMT_YUV420 0x32315559
//! V4L2_EVENT_SUB_FL_SEND_INITIAL 0x1  V4L2_EVENT_PRIVATE_START 0x8000000
//! ```
//!
//! The client-usage event's id and its one-`u32` payload are those of
//! `v4l2loopback.c` (lines 818-825 at tag v0.15.4): the private event range
//! start, plus 0x08E00000, plus one.

#[cfg(target_os = "linux")]
mod linux {
    use std::fs::{File, OpenOptions};
    use std::io::{self, Write};
    use std::mem::{offset_of, size_of};
    use std::os::fd::AsRawFd;
    use std::path::{Path, PathBuf};
    use std::process::ExitCode;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    use uoctl::{_IOR, _IOW, _IOWR, Ioctl};

    #[cfg(not(target_pointer_width = "64"))]
    compile_error!("the V4L2 layouts in `spike_b3` are those of 64-bit Linux only");

    const USAGE: &str = "usage: spike_b3 feed <node> <width>x<height> <yuyv|i420> <fps> [--frames <n>] [--hold-after-one] [--no-parm]
       spike_b3 watch-usage <node>";

    /// `driver` of `v4l2_capability` as the module fills it (`v4l2loopback.c`
    /// L908 at v0.15.4); OBS matches the same name.
    const LOOPBACK_DRIVER: &str = "v4l2 loopback";

    /// The highest rate the module accepts (`v4l2loopback.c` L257 and
    /// L646-649 at v0.15.4).
    const MAX_FPS: u32 = 1000;

    const BUF_TYPE_VIDEO_OUTPUT: u32 = 2;
    const FIELD_NONE: u32 = 1;
    const PIX_FMT_YUYV: u32 = u32::from_le_bytes(*b"YUYV");
    const PIX_FMT_YUV420: u32 = u32::from_le_bytes(*b"YU12");
    const EVENT_SUB_FL_SEND_INITIAL: u32 = 1;
    const EVENT_PRIVATE_START: u32 = 0x0800_0000;
    /// The module's client-usage event (module comment).
    const EVENT_CLIENT_USAGE: u32 = EVENT_PRIVATE_START + 0x08E0_0000 + 1;
    /// The id a distribution's compatibility patch is said to send; the runs
    /// confirm or refute it.
    const EVENT_COMPATIBILITY: u32 = 0x0800_0000;

    /// `struct v4l2_capability`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Capability {
        driver: [u8; 16],
        card: [u8; 32],
        bus_info: [u8; 32],
        version: u32,
        capabilities: u32,
        device_caps: u32,
        reserved: [u32; 3],
    }

    /// `struct v4l2_pix_format`.
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct PixFormat {
        width: u32,
        height: u32,
        pixelformat: u32,
        field: u32,
        bytesperline: u32,
        sizeimage: u32,
        colorspace: u32,
        priv_: u32,
        flags: u32,
        ycbcr_enc: u32,
        quantization: u32,
        xfer_func: u32,
    }

    /// `struct v4l2_format` with its union's `pix` member; the union holds a
    /// pointer, hence the 8-byte alignment.
    #[repr(C, align(8))]
    #[derive(Clone, Copy)]
    struct Format {
        type_: u32,
        padding: u32,
        pix: PixFormat,
        rest: [u8; 200 - size_of::<PixFormat>()],
    }

    /// `struct v4l2_fract`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Fract {
        numerator: u32,
        denominator: u32,
    }

    /// `struct v4l2_outputparm`.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct OutputParm {
        capability: u32,
        outputmode: u32,
        timeperframe: Fract,
        extendedmode: u32,
        writebuffers: u32,
        reserved: [u32; 4],
    }

    /// `struct v4l2_streamparm` with its union's `output` member.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct StreamParm {
        type_: u32,
        output: OutputParm,
        rest: [u8; 200 - size_of::<OutputParm>()],
    }

    /// `struct v4l2_event_subscription`; `type_` is the event id.
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct EventSubscription {
        type_: u32,
        id: u32,
        flags: u32,
        reserved: [u32; 5],
    }

    /// The 64-byte union of `struct v4l2_event`, read as the module's
    /// `struct v4l2_event_client_usage` (one `u32` at its start).
    #[repr(C, align(8))]
    #[derive(Clone, Copy)]
    struct EventData {
        count: u32,
        rest: [u32; 15],
    }

    /// `struct v4l2_event` on 64-bit Linux (`timespec` of two `long`s).
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Event {
        type_: u32,
        padding: u32,
        u: EventData,
        pending: u32,
        sequence: u32,
        timestamp: [i64; 2],
        id: u32,
        reserved: [u32; 8],
    }

    impl Capability {
        const ZERO: Self = Self {
            driver: [0; 16],
            card: [0; 32],
            bus_info: [0; 32],
            version: 0,
            capabilities: 0,
            device_caps: 0,
            reserved: [0; 3],
        };
    }

    impl Format {
        const ZERO: Self = Self {
            type_: 0,
            padding: 0,
            pix: PixFormat {
                width: 0,
                height: 0,
                pixelformat: 0,
                field: 0,
                bytesperline: 0,
                sizeimage: 0,
                colorspace: 0,
                priv_: 0,
                flags: 0,
                ycbcr_enc: 0,
                quantization: 0,
                xfer_func: 0,
            },
            rest: [0; 200 - size_of::<PixFormat>()],
        };
    }

    impl StreamParm {
        const ZERO: Self = Self {
            type_: 0,
            output: OutputParm {
                capability: 0,
                outputmode: 0,
                timeperframe: Fract {
                    numerator: 0,
                    denominator: 0,
                },
                extendedmode: 0,
                writebuffers: 0,
                reserved: [0; 4],
            },
            rest: [0; 200 - size_of::<OutputParm>()],
        };
    }

    impl EventSubscription {
        const ZERO: Self = Self {
            type_: 0,
            id: 0,
            flags: 0,
            reserved: [0; 5],
        };
    }

    impl Event {
        const ZERO: Self = Self {
            type_: 0,
            padding: 0,
            u: EventData {
                count: 0,
                rest: [0; 15],
            },
            pending: 0,
            sequence: 0,
            timestamp: [0; 2],
            id: 0,
            reserved: [0; 8],
        };
    }

    const VIDIOC_QUERYCAP: Ioctl<*mut Capability> = _IOR(b'V', 0);
    const VIDIOC_S_FMT: Ioctl<*mut Format> = _IOWR(b'V', 5);
    const VIDIOC_S_PARM: Ioctl<*mut StreamParm> = _IOWR(b'V', 22);
    const VIDIOC_DQEVENT: Ioctl<*mut Event> = _IOR(b'V', 89);
    const VIDIOC_SUBSCRIBE_EVENT: Ioctl<*const EventSubscription> = _IOW(b'V', 90);

    // The probe's values (module comment); a mismatch does not build.
    const _: () = {
        assert!(size_of::<Capability>() == 104);
        assert!(offset_of!(Capability, card) == 16);
        assert!(offset_of!(Capability, bus_info) == 48);
        assert!(offset_of!(Capability, version) == 80);
        assert!(offset_of!(Capability, capabilities) == 84);
        assert!(offset_of!(Capability, device_caps) == 88);

        assert!(size_of::<PixFormat>() == 48);
        assert!(offset_of!(PixFormat, pixelformat) == 8);
        assert!(offset_of!(PixFormat, field) == 12);
        assert!(offset_of!(PixFormat, bytesperline) == 16);
        assert!(offset_of!(PixFormat, sizeimage) == 20);
        assert!(offset_of!(PixFormat, colorspace) == 24);
        assert!(size_of::<Format>() == 208);
        assert!(offset_of!(Format, pix) == 8);

        assert!(size_of::<Fract>() == 8);
        assert!(size_of::<OutputParm>() == 40);
        assert!(offset_of!(OutputParm, outputmode) == 4);
        assert!(offset_of!(OutputParm, timeperframe) == 8);
        assert!(offset_of!(OutputParm, extendedmode) == 16);
        assert!(offset_of!(OutputParm, writebuffers) == 20);
        assert!(offset_of!(OutputParm, reserved) == 24);
        assert!(size_of::<StreamParm>() == 204);
        assert!(offset_of!(StreamParm, output) == 4);

        assert!(size_of::<EventSubscription>() == 32);
        assert!(offset_of!(EventSubscription, id) == 4);
        assert!(offset_of!(EventSubscription, flags) == 8);
        assert!(offset_of!(EventSubscription, reserved) == 12);

        assert!(size_of::<Event>() == 136);
        assert!(offset_of!(Event, u) == 8);
        assert!(size_of::<EventData>() == 64);
        assert!(offset_of!(Event, pending) == 72);
        assert!(offset_of!(Event, sequence) == 76);
        assert!(offset_of!(Event, timestamp) == 80);
        assert!(offset_of!(Event, id) == 96);
        assert!(offset_of!(Event, reserved) == 100);

        assert!(VIDIOC_QUERYCAP.request() == 0x8068_5600);
        assert!(VIDIOC_S_FMT.request() == 0xc0d0_5605);
        assert!(VIDIOC_S_PARM.request() == 0xc0cc_5616);
        assert!(VIDIOC_SUBSCRIBE_EVENT.request() == 0x4020_565a);
        assert!(VIDIOC_DQEVENT.request() == 0x8088_5659);

        assert!(PIX_FMT_YUYV == 0x5659_5559);
        assert!(PIX_FMT_YUV420 == 0x3231_5559);
    };

    /// An `errno` value a call failed with.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    struct Errno(i32);

    /// Runs `call` until it does not fail with `EINTR`.
    fn retrying<T>(mut call: impl FnMut() -> io::Result<T>) -> Result<T, Errno> {
        loop {
            match call() {
                Ok(value) => return Ok(value),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(Errno(error.raw_os_error().unwrap_or(libc::EIO))),
            }
        }
    }

    /// A libc call's `-1` as the error of `errno`.
    fn checked(result: libc::c_int) -> io::Result<libc::c_int> {
        if result == -1 {
            Err(io::Error::last_os_error())
        } else {
            Ok(result)
        }
    }

    /// The calls `feed` makes on the node, so tests can script the answers.
    trait Device {
        fn querycap(&mut self) -> Result<Capability, Errno>;
        fn s_fmt(&mut self, format: &mut Format) -> Result<(), Errno>;
        fn s_parm(&mut self, parm: &mut StreamParm) -> Result<(), Errno>;
        /// One `write`; the count the kernel took.
        fn write(&mut self, frame: &[u8]) -> Result<usize, Errno>;
        /// `VIDIOC_SUBSCRIBE_EVENT` for event `id` with `SEND_INITIAL`.
        fn subscribe(&mut self, id: u32) -> Result<(), Errno>;
        /// `poll` for `POLLPRI` without a time limit; returns `revents`.
        fn wait_for_event(&mut self) -> Result<i16, Errno>;
        fn dequeue_event(&mut self) -> Result<Event, Errno>;
    }

    /// The pacing clock: time since the start, and a sleep.
    trait Clock {
        fn now(&mut self) -> Duration;
        fn sleep(&mut self, duration: Duration);
    }

    struct RealClock(Instant);

    impl Clock for RealClock {
        fn now(&mut self) -> Duration {
            self.0.elapsed()
        }

        fn sleep(&mut self, duration: Duration) {
            std::thread::sleep(duration);
        }
    }

    /// An opened V4L2 node.
    struct Node(File);

    impl Device for Node {
        fn querycap(&mut self) -> Result<Capability, Errno> {
            let mut capability = Capability::ZERO;
            let arg = std::ptr::from_mut(&mut capability);
            // SAFETY: `self.0` is an open descriptor, `arg` points at a live
            // `v4l2_capability` whose layout is asserted above, and the
            // request encodes that size.
            retrying(|| unsafe { VIDIOC_QUERYCAP.ioctl(&self.0, arg) })?;
            Ok(capability)
        }

        fn s_fmt(&mut self, format: &mut Format) -> Result<(), Errno> {
            let arg = std::ptr::from_mut(format);
            // SAFETY: as `querycap`, for a live, exclusive `v4l2_format`.
            retrying(|| unsafe { VIDIOC_S_FMT.ioctl(&self.0, arg) }).map(|_| ())
        }

        fn s_parm(&mut self, parm: &mut StreamParm) -> Result<(), Errno> {
            let arg = std::ptr::from_mut(parm);
            // SAFETY: as `querycap`, for a live, exclusive `v4l2_streamparm`.
            retrying(|| unsafe { VIDIOC_S_PARM.ioctl(&self.0, arg) }).map(|_| ())
        }

        fn write(&mut self, frame: &[u8]) -> Result<usize, Errno> {
            retrying(|| self.0.write(frame))
        }

        fn subscribe(&mut self, id: u32) -> Result<(), Errno> {
            let mut subscription = EventSubscription::ZERO;
            subscription.type_ = id;
            subscription.flags = EVENT_SUB_FL_SEND_INITIAL;
            let arg = std::ptr::from_ref(&subscription);
            // SAFETY: as `querycap`, for a live `v4l2_event_subscription`.
            retrying(|| unsafe { VIDIOC_SUBSCRIBE_EVENT.ioctl(&self.0, arg) }).map(|_| ())
        }

        fn wait_for_event(&mut self) -> Result<i16, Errno> {
            let mut fds = [libc::pollfd {
                fd: self.0.as_raw_fd(),
                events: libc::POLLPRI,
                revents: 0,
            }];
            // SAFETY: `fds` is a live array of one `pollfd`, and its length
            // is passed with it.
            retrying(|| checked(unsafe { libc::poll(fds.as_mut_ptr(), 1, -1) }))?;
            Ok(fds[0].revents)
        }

        fn dequeue_event(&mut self) -> Result<Event, Errno> {
            let mut event = Event::ZERO;
            let arg = std::ptr::from_mut(&mut event);
            // SAFETY: as `querycap`, for a live, exclusive `v4l2_event`.
            retrying(|| unsafe { VIDIOC_DQEVENT.ioctl(&self.0, arg) })?;
            Ok(event)
        }
    }

    /// Opens `node` read-write, blocking.
    fn open(node: &Path) -> Result<File, Failure> {
        OpenOptions::new()
            .read(true)
            .write(true)
            .open(node)
            .map_err(|error| Failure::Device {
                step: "open",
                errno: error.raw_os_error().unwrap_or(libc::EIO),
            })
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum PixelFormat {
        Yuyv,
        I420,
    }

    impl PixelFormat {
        fn fourcc(self) -> u32 {
            match self {
                PixelFormat::Yuyv => PIX_FMT_YUYV,
                PixelFormat::I420 => PIX_FMT_YUV420,
            }
        }

        fn bytes_per_line(self, width: u32) -> u32 {
            match self {
                PixelFormat::Yuyv => width * 2,
                PixelFormat::I420 => width,
            }
        }

        /// Parsing keeps a YUYV frame (the larger) within `u32`, so neither
        /// format overflows here; I420 adds half the luma size, never
        /// multiplying it by three.
        fn image_size(self, width: u32, height: u32) -> u32 {
            let pixels = width * height;
            match self {
                PixelFormat::Yuyv => pixels * 2,
                PixelFormat::I420 => pixels + pixels / 2,
            }
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    enum Stop {
        Never,
        After(u64),
        HoldAfterOne,
    }

    #[derive(Clone, PartialEq, Eq, Debug)]
    struct Feed {
        node: PathBuf,
        width: u32,
        height: u32,
        format: PixelFormat,
        fps: u32,
        stop: Stop,
        set_parm: bool,
    }

    #[derive(Clone, PartialEq, Eq, Debug)]
    enum Command {
        Feed(Feed),
        WatchUsage(PathBuf),
    }

    fn parse_args(args: &[String]) -> Result<Command, String> {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        match words.as_slice() {
            ["watch-usage", node] => Ok(Command::WatchUsage(parse_node(node)?)),
            ["feed", node, size, format, fps, options @ ..] => {
                parse_feed(node, size, format, fps, options)
            }
            _ => Err("unknown or missing command".to_owned()),
        }
    }

    fn parse_node(word: &str) -> Result<PathBuf, String> {
        if word.starts_with("--") {
            return Err(format!("unexpected option {word:?}"));
        }
        Ok(PathBuf::from(word))
    }

    fn parse_feed(
        node: &str,
        size: &str,
        format: &str,
        fps: &str,
        options: &[&str],
    ) -> Result<Command, String> {
        let node = parse_node(node)?;
        let (width, height) = parse_size(size)?;
        let format = match format {
            "yuyv" => PixelFormat::Yuyv,
            "i420" => PixelFormat::I420,
            other => return Err(format!("the format must be yuyv or i420, not {other:?}")),
        };
        let fps = parse_positive(fps)
            .filter(|&fps| fps <= MAX_FPS)
            .ok_or_else(|| format!("the rate must be 1 to {MAX_FPS}, not {fps:?}"))?;
        let mut stop = Stop::Never;
        let mut set_parm = true;
        let mut rest = options;
        while let Some((option, tail)) = rest.split_first() {
            rest = tail;
            match *option {
                "--frames" if stop == Stop::Never => {
                    let (count, tail) = rest
                        .split_first()
                        .ok_or_else(|| "--frames needs a count".to_owned())?;
                    rest = tail;
                    let count =
                        parse_positive(count).ok_or_else(|| format!("bad count {count:?}"))?;
                    stop = Stop::After(u64::from(count));
                }
                "--hold-after-one" if stop == Stop::Never => stop = Stop::HoldAfterOne,
                "--no-parm" if set_parm => set_parm = false,
                other => return Err(format!("unexpected, repeated or conflicting {other:?}")),
            }
        }
        Ok(Command::Feed(Feed {
            node,
            width,
            height,
            format,
            fps,
            stop,
            set_parm,
        }))
    }

    /// Digits only (`u32::from_str` would take a leading `+`), above zero.
    fn parse_positive(word: &str) -> Option<u32> {
        if word.is_empty() || !word.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        word.parse().ok().filter(|&value| value > 0)
    }

    /// `<width>x<height>`: the width a multiple of 64 (so bars, block steps
    /// and chroma columns fall on whole pixels), the height even and at
    /// least 72, and a YUYV frame's byte count within `u32` (I420's, at
    /// three quarters of it, then fits too).
    fn parse_size(word: &str) -> Result<(u32, u32), String> {
        let invalid = || {
            format!(
                "the size must be <width>x<height>, width a multiple of 64, height even and at least 72, not {word:?}"
            )
        };
        let (width, height) = word.split_once('x').ok_or_else(invalid)?;
        let (width, height) = parse_positive(width)
            .zip(parse_positive(height))
            .ok_or_else(invalid)?;
        let fits = width
            .checked_mul(height)
            .and_then(|pixels| pixels.checked_mul(2))
            .is_some();
        if width % 64 != 0 || height % 2 != 0 || height < 72 || !fits {
            return Err(invalid());
        }
        Ok((width, height))
    }

    /// Why a run stopped.
    #[derive(Debug)]
    enum Failure {
        Output(io::Error),
        Usage(String),
        Device { step: &'static str, errno: i32 },
        NotLoopback,
        FormatNotGranted,
        ParmNotGranted,
        ShortWrite { written: usize },
        PollRevents(i16),
    }

    impl From<io::Error> for Failure {
        fn from(error: io::Error) -> Self {
            Failure::Output(error)
        }
    }

    impl Failure {
        fn device(step: &'static str) -> impl FnOnce(Errno) -> Failure {
            move |Errno(errno)| Failure::Device { step, errno }
        }
    }

    fn epoch_ms() -> u128 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis())
    }

    /// One output line, ending with `epoch_ms=`, flushed.
    fn emit(out: &mut impl Write, line: std::fmt::Arguments<'_>) -> io::Result<()> {
        writeln!(out, "{line} epoch_ms={}", epoch_ms())?;
        out.flush()
    }

    /// A NUL-terminated field of the kernel as text.
    fn c_text(bytes: &[u8]) -> String {
        let end = bytes
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }

    fn fourcc_text(code: u32) -> String {
        String::from_utf8_lossy(&code.to_le_bytes()).into_owned()
    }

    /// Checks the driver, sets the format and the rate; returns the frame's
    /// byte count.
    fn set_up(
        device: &mut impl Device,
        out: &mut impl Write,
        feed: &Feed,
    ) -> Result<usize, Failure> {
        check_loopback(device, out)?;
        let pix = set_format(device, out, feed)?;
        if feed.set_parm {
            set_rate(device, out, feed.fps)?;
        }
        usize::try_from(pix.sizeimage).map_err(|_| Failure::FormatNotGranted)
    }

    /// `QUERYCAP`, printed; anything but the loopback driver is refused
    /// before any other call.
    fn check_loopback(device: &mut impl Device, out: &mut impl Write) -> Result<(), Failure> {
        let capability = device.querycap().map_err(Failure::device("querycap"))?;
        let driver = c_text(&capability.driver);
        emit(
            out,
            format_args!(
                "driver={driver:?} card={:?} capabilities={:#010x} device_caps={:#010x}",
                c_text(&capability.card),
                capability.capabilities,
                capability.device_caps
            ),
        )?;
        if driver != LOOPBACK_DRIVER {
            return Err(Failure::NotLoopback);
        }
        Ok(())
    }

    /// `S_FMT` on the output side; the module fills stride, image size and
    /// colour space, so they are left zero.
    fn set_format(
        device: &mut impl Device,
        out: &mut impl Write,
        feed: &Feed,
    ) -> Result<PixFormat, Failure> {
        let mut format = Format::ZERO;
        format.type_ = BUF_TYPE_VIDEO_OUTPUT;
        format.pix.width = feed.width;
        format.pix.height = feed.height;
        format.pix.pixelformat = feed.format.fourcc();
        format.pix.field = FIELD_NONE;
        device
            .s_fmt(&mut format)
            .map_err(Failure::device("s_fmt"))?;
        let pix = format.pix;
        emit(
            out,
            format_args!(
                "format width={} height={} pixelformat={} field={} bytesperline={} sizeimage={} colorspace={}",
                pix.width,
                pix.height,
                fourcc_text(pix.pixelformat),
                pix.field,
                pix.bytesperline,
                pix.sizeimage,
                pix.colorspace
            ),
        )?;
        let as_asked = pix.width == feed.width
            && pix.height == feed.height
            && pix.pixelformat == feed.format.fourcc()
            && pix.bytesperline == feed.format.bytes_per_line(feed.width)
            && pix.sizeimage == feed.format.image_size(feed.width, feed.height);
        if as_asked {
            Ok(pix)
        } else {
            Err(Failure::FormatNotGranted)
        }
    }

    fn set_rate(device: &mut impl Device, out: &mut impl Write, fps: u32) -> Result<(), Failure> {
        let mut parm = StreamParm::ZERO;
        parm.type_ = BUF_TYPE_VIDEO_OUTPUT;
        parm.output.timeperframe = Fract {
            numerator: 1,
            denominator: fps,
        };
        device
            .s_parm(&mut parm)
            .map_err(Failure::device("s_parm"))?;
        let granted = parm.output.timeperframe;
        emit(
            out,
            format_args!(
                "parm timeperframe={}/{}",
                granted.numerator, granted.denominator
            ),
        )?;
        if (granted.numerator, granted.denominator) == (1, fps) {
            Ok(())
        } else {
            Err(Failure::ParmNotGranted)
        }
    }

    fn write_frame(device: &mut impl Device, frame: &[u8]) -> Result<(), Failure> {
        let written = device.write(frame).map_err(Failure::device("write"))?;
        if written == frame.len() {
            Ok(())
        } else {
            Err(Failure::ShortWrite { written })
        }
    }

    /// The pacing step: `(sleep_for, new_due, late)` for a frame due at
    /// `due` when it is `now` (both from one start). On time: sleep until
    /// `due`, next due one period later. Up to one period late: at once,
    /// keeping the absolute schedule. More than a period late: at once,
    /// counted late, and the schedule restarts from `now`, so a stall is
    /// not followed by a burst. Precedent: pyvirtualcam
    /// (`pyvirtualcam/camera.py` L343, L375-383 at 54f28813) also refuses
    /// to catch up, but sleeps from the last frame's time less a measured
    /// correction; this keeps an absolute schedule instead. It is the one
    /// precedent that paces in the writer itself: OBS and FFmpeg are paced
    /// by their own pipelines before their `write`, so there is no second
    /// one to cite.
    fn next(now: Duration, due: Duration, period: Duration) -> (Duration, Duration, bool) {
        if now <= due {
            (due - now, due + period, false)
        } else if now - due > period {
            (Duration::ZERO, now + period, true)
        } else {
            (Duration::ZERO, due + period, false)
        }
    }

    /// Sets the device up, then draws and writes frames on the schedule of
    /// [`next`]. Each frame is drawn before the wait, so the drawing's cost
    /// does not fall between the due time and the `write`.
    fn feed(
        device: &mut impl Device,
        clock: &mut impl Clock,
        out: &mut impl Write,
        feed: &Feed,
    ) -> Result<(), Failure> {
        let mut frame = vec![0u8; set_up(device, out, feed)?];
        let period = Duration::from_secs(1) / feed.fps;
        let mut due = Duration::ZERO;
        let mut next_report = Duration::from_secs(1);
        let (mut frames, mut late) = (0u64, 0u64);
        loop {
            draw(feed.format, feed.width, feed.height, frames, &mut frame);
            let (sleep_for, new_due, was_late) = next(clock.now(), due, period);
            clock.sleep(sleep_for);
            due = new_due;
            write_frame(device, &frame)?;
            frames += 1;
            late += u64::from(was_late);
            if feed.stop == Stop::HoldAfterOne {
                emit(out, format_args!("holding=1"))?;
                loop {
                    std::thread::park();
                }
            }
            let now = clock.now();
            if now >= next_report {
                emit(out, format_args!("frames={frames} late={late}"))?;
                next_report = now + Duration::from_secs(1);
            }
            if feed.stop == Stop::After(frames) {
                let elapsed_ms = now.as_millis();
                emit(
                    out,
                    format_args!("done=feed frames={frames} late={late} elapsed_ms={elapsed_ms}"),
                )?;
                return Ok(());
            }
        }
    }

    /// 75 % colour bars as BT.601 limited-range Y' Cb Cr: white, yellow,
    /// cyan, green, magenta, red, blue, black.
    /// `platform/linux/spike/colours.py` starts from the same bytes.
    const BARS: [[u8; 3]; 8] = [
        [180, 128, 128],
        [162, 44, 142],
        [131, 156, 44],
        [112, 72, 58],
        [84, 184, 198],
        [65, 100, 212],
        [35, 212, 114],
        [16, 128, 128],
    ];
    const GREY: [u8; 3] = [126, 128, 128];
    const BLOCK: [u8; 3] = [16, 128, 128];
    /// The block's positions, one `width/64` step apart; the last one ends
    /// at 63/64 of the width.
    const BLOCK_POSITIONS: u64 = 56;

    /// The Y' Cb Cr of the test picture at `(x, y)` in frame `frame`: bars
    /// in the top half; mid-grey below, with a black block `width/8` wide
    /// and `height/4` high, vertically centred in the band, whose left edge
    /// is at `(frame mod 56) * width/64`.
    fn colour_at(width: usize, height: usize, frame: u64, x: usize, y: usize) -> [u8; 3] {
        if y < height / 2 {
            return BARS[x / (width / 8)];
        }
        let block_height = height / 4;
        let top = height / 2 + (height / 2 - block_height) / 2;
        let left = (frame % BLOCK_POSITIONS) as usize * (width / 64);
        let inside =
            (top..top + block_height).contains(&y) && (left..left + width / 8).contains(&x);
        if inside { BLOCK } else { GREY }
    }

    /// Draws frame `frame` into `out`, which holds exactly one image of
    /// `format` at that size. YUYV: `Y0 Cb Y1 Cr`. I420: the Y plane, then
    /// Cb, then Cr at half size each way; a chroma sample takes the colour
    /// of the top-left pixel it covers.
    fn draw(format: PixelFormat, width: u32, height: u32, frame: u64, out: &mut [u8]) {
        let (w, h) = (width as usize, height as usize);
        match format {
            PixelFormat::Yuyv => {
                for (y, row) in out.chunks_exact_mut(w * 2).enumerate() {
                    for (pair, bytes) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                        let left = colour_at(w, h, frame, 2 * pair, y);
                        let right = colour_at(w, h, frame, 2 * pair + 1, y);
                        bytes.copy_from_slice(&[left[0], left[1], right[0], left[2]]);
                    }
                }
            }
            PixelFormat::I420 => {
                let (luma, chroma) = out.split_at_mut(w * h);
                let (cb, cr) = chroma.split_at_mut(w * h / 4);
                for (y, row) in luma.chunks_exact_mut(w).enumerate() {
                    for (x, byte) in row.iter_mut().enumerate() {
                        *byte = colour_at(w, h, frame, x, y)[0];
                    }
                }
                let rows = cb.chunks_exact_mut(w / 2).zip(cr.chunks_exact_mut(w / 2));
                for (cy, (cb_row, cr_row)) in rows.enumerate() {
                    for (cx, (b, r)) in cb_row.iter_mut().zip(cr_row.iter_mut()).enumerate() {
                        let colour = colour_at(w, h, frame, 2 * cx, 2 * cy);
                        *b = colour[1];
                        *r = colour[2];
                    }
                }
            }
        }
    }

    /// Checks the driver, subscribes to both ids (a failure is printed and
    /// the other goes on; both failing ends the run with the last `errno`,
    /// rather than a wait that could never end), then prints every event
    /// until killed. The module keeps one event per id, so a start and a
    /// stop between two reads merge; a gap in `sequence` shows it.
    fn watch_usage(device: &mut impl Device, out: &mut impl Write) -> Result<(), Failure> {
        check_loopback(device, out)?;
        let mut subscribed = false;
        let mut last_errno = 0;
        for id in [EVENT_CLIENT_USAGE, EVENT_COMPATIBILITY] {
            match device.subscribe(id) {
                Ok(()) => subscribed = true,
                Err(Errno(errno)) => {
                    emit(out, format_args!("subscribe id={id:#010x} errno={errno}"))?;
                    last_errno = errno;
                }
            }
        }
        if !subscribed {
            return Err(Failure::Device {
                step: "subscribe",
                errno: last_errno,
            });
        }
        loop {
            let revents = device.wait_for_event().map_err(Failure::device("poll"))?;
            if revents & libc::POLLPRI == 0 {
                return Err(Failure::PollRevents(revents));
            }
            let event = device.dequeue_event().map_err(Failure::device("dqevent"))?;
            emit(
                out,
                format_args!(
                    "event id={:#010x} count={} sequence={}",
                    event.type_, event.u.count, event.sequence
                ),
            )?;
        }
    }

    fn run(out: &mut impl Write, args: &[String]) -> Result<(), Failure> {
        match parse_args(args).map_err(Failure::Usage)? {
            Command::Feed(request) => {
                let mut node = Node(open(&request.node)?);
                let mut clock = RealClock(Instant::now());
                feed(&mut node, &mut clock, out, &request)
            }
            Command::WatchUsage(path) => watch_usage(&mut Node(open(&path)?), out),
        }
    }

    /// Reports a failure and returns its exit status.
    fn report(out: &mut impl Write, failure: Failure) -> u8 {
        let mut err = io::stderr().lock();
        // Nothing is left to report a failure to write these to.
        let _ = match failure {
            Failure::Output(error) => {
                let _ = writeln!(err, "spike_b3: cannot write output: {error}");
                return 1;
            }
            Failure::Usage(reason) => {
                let _ = writeln!(err, "spike_b3: {reason}\n{USAGE}");
                return 2;
            }
            Failure::Device { step, errno } => {
                emit(out, format_args!("error_step={step} errno={errno}"))
            }
            Failure::NotLoopback => emit(out, format_args!("error_step=not_loopback")),
            Failure::FormatNotGranted => emit(out, format_args!("error_step=format_not_granted")),
            Failure::ParmNotGranted => emit(out, format_args!("error_step=parm_not_granted")),
            Failure::ShortWrite { written } => emit(
                out,
                format_args!("error_step=short_write written={written}"),
            ),
            Failure::PollRevents(revents) => {
                emit(out, format_args!("error_step=poll revents={revents:#x}"))
            }
        };
        5
    }

    pub(super) fn main() -> ExitCode {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut out = io::stdout().lock();
        let status = match run(&mut out, &args) {
            Ok(()) => 0,
            Err(failure) => report(&mut out, failure),
        };
        ExitCode::from(status)
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Plays the module's answers and records the calls in order.
        struct Scripted {
            capability: Capability,
            /// What `S_FMT` hands back; `None`: the asked format with the
            /// stride and image size the module fills in.
            grant: Option<PixFormat>,
            /// What `S_PARM` hands back; `None`: the asked interval.
            parm_grant: Option<(u32, u32)>,
            /// What `write` reports; `None`: the whole frame.
            written: Option<usize>,
            /// The answers to the two subscriptions, in order.
            subscriptions: Vec<Result<(), Errno>>,
            /// The format and stream parameters as the code passed them in.
            format_in: Option<Format>,
            parm_in: Option<StreamParm>,
            /// Every frame written.
            frames: Vec<Vec<u8>>,
            calls: Vec<&'static str>,
        }

        impl Scripted {
            fn with_driver(driver: &[u8]) -> Self {
                let mut capability = Capability::ZERO;
                capability.driver[..driver.len()].copy_from_slice(driver);
                Self {
                    capability,
                    grant: None,
                    parm_grant: None,
                    written: None,
                    subscriptions: vec![Ok(()), Ok(())],
                    format_in: None,
                    parm_in: None,
                    frames: Vec::new(),
                    calls: Vec::new(),
                }
            }

            fn loopback() -> Self {
                Self::with_driver(b"v4l2 loopback")
            }
        }

        impl Device for Scripted {
            fn querycap(&mut self) -> Result<Capability, Errno> {
                self.calls.push("querycap");
                Ok(self.capability)
            }

            fn s_fmt(&mut self, format: &mut Format) -> Result<(), Errno> {
                self.calls.push("s_fmt");
                self.format_in = Some(*format);
                let pix = &mut format.pix;
                match self.grant {
                    Some(granted) => *pix = granted,
                    None if pix.pixelformat == PIX_FMT_YUYV => {
                        pix.bytesperline = pix.width * 2;
                        pix.sizeimage = pix.width * pix.height * 2;
                    }
                    None => {
                        pix.bytesperline = pix.width;
                        pix.sizeimage = pix.width * pix.height * 3 / 2;
                    }
                }
                Ok(())
            }

            fn s_parm(&mut self, parm: &mut StreamParm) -> Result<(), Errno> {
                self.calls.push("s_parm");
                self.parm_in = Some(*parm);
                if let Some((numerator, denominator)) = self.parm_grant {
                    parm.output.timeperframe = Fract {
                        numerator,
                        denominator,
                    };
                }
                Ok(())
            }

            fn write(&mut self, frame: &[u8]) -> Result<usize, Errno> {
                self.calls.push("write");
                self.frames.push(frame.to_vec());
                Ok(self.written.unwrap_or(frame.len()))
            }

            fn subscribe(&mut self, _id: u32) -> Result<(), Errno> {
                self.calls.push("subscribe");
                self.subscriptions.remove(0)
            }

            /// Ends the run: a wait is the last call a test can see.
            fn wait_for_event(&mut self) -> Result<i16, Errno> {
                self.calls.push("wait");
                Err(Errno(libc::EBADF))
            }

            fn dequeue_event(&mut self) -> Result<Event, Errno> {
                self.calls.push("dequeue");
                Ok(Event::ZERO)
            }
        }

        /// A clock that only moves when slept on, or by `step` at every
        /// reading; it never reads the real clock or sleeps.
        struct ScriptedClock {
            now: Duration,
            step: Duration,
            sleeps: Vec<Duration>,
        }

        impl ScriptedClock {
            fn stepping(step: Duration) -> Self {
                Self {
                    now: Duration::ZERO,
                    step,
                    sleeps: Vec::new(),
                }
            }
        }

        impl Clock for ScriptedClock {
            fn now(&mut self) -> Duration {
                let now = self.now;
                self.now += self.step;
                now
            }

            fn sleep(&mut self, duration: Duration) {
                self.sleeps.push(duration);
                self.now += duration;
            }
        }

        fn args(line: &str) -> Vec<String> {
            line.split_whitespace().map(String::from).collect()
        }

        fn request(format: PixelFormat, set_parm: bool) -> Feed {
            Feed {
                node: PathBuf::from("/dev/video10"),
                width: 128,
                height: 96,
                format,
                fps: 30,
                stop: Stop::Never,
                set_parm,
            }
        }

        fn granted_yuyv() -> PixFormat {
            let mut pix = Format::ZERO.pix;
            pix.width = 128;
            pix.height = 96;
            pix.pixelformat = PIX_FMT_YUYV;
            pix.field = FIELD_NONE;
            pix.bytesperline = 256;
            pix.sizeimage = 128 * 96 * 2;
            pix
        }

        fn ms(value: u64) -> Duration {
            Duration::from_millis(value)
        }

        #[test]
        fn the_upstream_event_id_is_0x10e00001() {
            assert_eq!(EVENT_CLIENT_USAGE, 0x10E0_0001);
            assert_eq!(EVENT_COMPATIBILITY, 0x0800_0000);
        }

        #[test]
        fn a_device_that_is_not_loopback_is_refused() {
            for driver in [&b"uvcvideo"[..], b"v4l2 loopbackx", b"v4l2 loopbac", b""] {
                let mut device = Scripted::with_driver(driver);
                let result = set_up(
                    &mut device,
                    &mut Vec::new(),
                    &request(PixelFormat::Yuyv, true),
                );
                assert!(
                    matches!(result, Err(Failure::NotLoopback)),
                    "{driver:?}: {result:?}"
                );
                assert_eq!(device.calls, ["querycap"], "no call after the refusal");
            }
        }

        #[test]
        fn the_loopback_device_is_set_up_with_the_asked_format() {
            let mut device = Scripted::loopback();
            let result = set_up(
                &mut device,
                &mut Vec::new(),
                &request(PixelFormat::I420, true),
            );
            assert!(matches!(result, Ok(18432)), "{result:?}");
            let format = device.format_in.unwrap();
            assert_eq!(format.type_, BUF_TYPE_VIDEO_OUTPUT);
            let pix = format.pix;
            assert_eq!(pix.field, FIELD_NONE);
            assert_eq!((pix.width, pix.height), (128, 96));
            assert_eq!(pix.pixelformat, PIX_FMT_YUV420);
            assert_eq!(
                (pix.bytesperline, pix.sizeimage),
                (0, 0),
                "left to the module"
            );
            let parm = device.parm_in.unwrap();
            assert_eq!(parm.type_, BUF_TYPE_VIDEO_OUTPUT);
            let interval = parm.output.timeperframe;
            assert_eq!((interval.numerator, interval.denominator), (1, 30));
        }

        #[test]
        fn a_granted_rate_other_than_asked_is_an_error() {
            for granted in [(1, 1000), (1, 25), (2, 60), (30, 1)] {
                let mut device = Scripted::loopback();
                device.parm_grant = Some(granted);
                let result = set_up(
                    &mut device,
                    &mut Vec::new(),
                    &request(PixelFormat::Yuyv, true),
                );
                assert!(
                    matches!(result, Err(Failure::ParmNotGranted)),
                    "{granted:?}: {result:?}"
                );
            }
        }

        #[test]
        fn watch_usage_refuses_a_device_that_is_not_loopback() {
            let mut device = Scripted::with_driver(b"uvcvideo");
            let result = watch_usage(&mut device, &mut Vec::new());
            assert!(matches!(result, Err(Failure::NotLoopback)), "{result:?}");
            assert_eq!(
                device.calls,
                ["querycap"],
                "no subscription after the refusal"
            );
        }

        #[test]
        fn watch_usage_fails_when_no_subscription_succeeds() {
            let mut device = Scripted::loopback();
            device.subscriptions = vec![Err(Errno(libc::EINVAL)), Err(Errno(libc::EINVAL))];
            let result = watch_usage(&mut device, &mut Vec::new());
            assert!(
                matches!(
                    result,
                    Err(Failure::Device {
                        step: "subscribe",
                        errno: libc::EINVAL
                    })
                ),
                "{result:?}"
            );
            assert_eq!(
                device.calls,
                ["querycap", "subscribe", "subscribe"],
                "no wait"
            );
        }

        #[test]
        fn watch_usage_goes_on_with_one_subscription() {
            let mut device = Scripted::loopback();
            device.subscriptions = vec![Err(Errno(libc::EINVAL)), Ok(())];
            let mut out = Vec::new();
            let result = watch_usage(&mut device, &mut out);
            // The scripted wait fails, which is the only way the loop ends.
            assert!(
                matches!(result, Err(Failure::Device { step: "poll", .. })),
                "{result:?}"
            );
            assert_eq!(device.calls, ["querycap", "subscribe", "subscribe", "wait"]);
            let out = String::from_utf8(out).unwrap();
            assert!(out.contains("subscribe id=0x10e00001 errno=22 "), "{out}");
        }

        /// The block's index in a written 128x96 YUYV frame: its first
        /// black pixel in row 70, in steps of two pixels.
        fn written_block_index(frame: &[u8]) -> usize {
            (0..128)
                .position(|x| yuyv_at(frame, 128, x, 70) == BLOCK)
                .unwrap()
                / 2
        }

        fn feed_three(clock: &mut ScriptedClock) -> (Scripted, String) {
            let mut device = Scripted::loopback();
            let mut out = Vec::new();
            let mut three = request(PixelFormat::Yuyv, true);
            three.stop = Stop::After(3);
            feed(&mut device, clock, &mut out, &three).unwrap();
            (device, String::from_utf8(out).unwrap())
        }

        #[test]
        fn feed_with_frames_3_writes_three_frames_0_1_2_then_done() {
            let mut clock = ScriptedClock::stepping(Duration::ZERO);
            let (device, out) = feed_three(&mut clock);
            assert_eq!(device.frames.len(), 3);
            let indices: Vec<usize> = device
                .frames
                .iter()
                .map(|f| written_block_index(f))
                .collect();
            assert_eq!(indices, [0, 1, 2]);
            assert!(out.contains("done=feed frames=3 late=0 "), "{out}");
            let period = Duration::from_secs(1) / 30;
            assert_eq!(clock.sleeps, [Duration::ZERO, period, period]);
        }

        #[test]
        fn feed_counts_frames_more_than_a_period_late() {
            // Every reading of the clock moves it 100 ms, three periods:
            // after the first frame each one is late.
            let mut clock = ScriptedClock::stepping(ms(100));
            let (device, out) = feed_three(&mut clock);
            assert_eq!(device.frames.len(), 3);
            assert!(out.contains("done=feed frames=3 late=2 "), "{out}");
        }

        #[test]
        fn a_granted_format_other_than_asked_is_an_error() {
            type Change = fn(&mut PixFormat);
            let changes: [(&str, Change); 5] = [
                ("width", |pix| pix.width = 192),
                ("height", |pix| pix.height = 72),
                ("fourcc", |pix| pix.pixelformat = PIX_FMT_YUV420),
                ("stride", |pix| pix.bytesperline = 320),
                ("image size", |pix| pix.sizeimage += 1),
            ];
            for (what, change) in changes {
                let mut granted = granted_yuyv();
                change(&mut granted);
                let mut device = Scripted::loopback();
                device.grant = Some(granted);
                let result = set_up(
                    &mut device,
                    &mut Vec::new(),
                    &request(PixelFormat::Yuyv, true),
                );
                assert!(
                    matches!(result, Err(Failure::FormatNotGranted)),
                    "{what}: {result:?}"
                );
            }
            let mut device = Scripted::loopback();
            device.grant = Some(granted_yuyv());
            let result = set_up(
                &mut device,
                &mut Vec::new(),
                &request(PixelFormat::Yuyv, true),
            );
            assert!(matches!(result, Ok(24576)), "as asked: {result:?}");
        }

        #[test]
        fn a_short_write_is_an_error() {
            let mut device = Scripted::loopback();
            device.written = Some(99);
            let result = write_frame(&mut device, &[0; 100]);
            assert!(
                matches!(result, Err(Failure::ShortWrite { written: 99 })),
                "{result:?}"
            );
            device.written = None;
            assert!(write_frame(&mut device, &[0; 100]).is_ok());
        }

        #[test]
        fn parm_is_skipped_with_no_parm() {
            let mut device = Scripted::loopback();
            set_up(
                &mut device,
                &mut Vec::new(),
                &request(PixelFormat::Yuyv, false),
            )
            .unwrap();
            assert_eq!(device.calls, ["querycap", "s_fmt"]);
            let mut device = Scripted::loopback();
            set_up(
                &mut device,
                &mut Vec::new(),
                &request(PixelFormat::Yuyv, true),
            )
            .unwrap();
            assert_eq!(device.calls, ["querycap", "s_fmt", "s_parm"]);
        }

        #[test]
        fn an_on_time_frame_keeps_the_absolute_schedule() {
            assert_eq!(next(ms(10), ms(33), ms(33)), (ms(23), ms(66), false));
            assert_eq!(next(ms(33), ms(33), ms(33)), (ms(0), ms(66), false));
            // Late by less than a period: at once, the schedule kept.
            assert_eq!(next(ms(50), ms(33), ms(33)), (ms(0), ms(66), false));
            assert_eq!(next(ms(66), ms(33), ms(33)), (ms(0), ms(66), false));
        }

        #[test]
        fn a_late_frame_is_written_at_once_and_the_schedule_rebases() {
            assert_eq!(next(ms(67), ms(33), ms(33)), (ms(0), ms(100), true));
            assert_eq!(next(ms(500), ms(33), ms(33)), (ms(0), ms(533), true));
        }

        #[test]
        fn next_after_a_long_stall_does_not_burst() {
            let period = ms(33);
            let now = period * 600;
            let (sleep_for, due, late) = next(now, Duration::ZERO, period);
            assert_eq!((sleep_for, late), (Duration::ZERO, true));
            assert_eq!(next(now, due, period).0, period);
        }

        /// Y' Cb Cr at `(x, y)` of a YUYV image.
        fn yuyv_at(image: &[u8], width: usize, x: usize, y: usize) -> [u8; 3] {
            let pair = y * width * 2 + x / 2 * 4;
            [image[pair + x % 2 * 2], image[pair + 1], image[pair + 3]]
        }

        /// Y' Cb Cr at `(x, y)` of an I420 image.
        fn i420_at(image: &[u8], width: usize, height: usize, x: usize, y: usize) -> [u8; 3] {
            let chroma = y / 2 * (width / 2) + x / 2;
            let cb = width * height;
            let cr = cb + width * height / 4;
            [image[y * width + x], image[cb + chroma], image[cr + chroma]]
        }

        /// The test picture at 128x96: one point per bar (rows 0 and 24),
        /// the grey band, and the block's edges at frames 0 and 7 (block rows
        /// 60..84; columns 0..16 at frame 0, 14..30 at frame 7).
        fn check_picture(pixel: impl Fn(&[u8], usize, usize) -> [u8; 3], format: PixelFormat) {
            let mut image = vec![0u8; format.image_size(128, 96) as usize];
            draw(format, 128, 96, 0, &mut image);
            for (bar, expected) in BARS.iter().enumerate() {
                assert_eq!(pixel(&image, bar * 16 + 8, 0), *expected, "bar {bar}");
                assert_eq!(pixel(&image, bar * 16, 24), *expected, "bar {bar}");
            }
            assert_eq!(pixel(&image, 100, 50), GREY);
            assert_eq!(pixel(&image, 100, 95), GREY);
            for (x, y, expected) in [
                (0, 60, BLOCK),
                (15, 83, BLOCK),
                (16, 70, GREY),
                (0, 59, GREY),
                (0, 84, GREY),
            ] {
                assert_eq!(pixel(&image, x, y), expected, "frame 0 at {x},{y}");
            }
            draw(format, 128, 96, 7, &mut image);
            for (x, expected) in [(13, GREY), (14, BLOCK), (29, BLOCK), (30, GREY), (0, GREY)] {
                assert_eq!(pixel(&image, x, 70), expected, "frame 7 at {x},70");
            }
        }

        #[test]
        fn yuyv_picture_at_128x96() {
            assert_eq!(PixelFormat::Yuyv.image_size(128, 96), 24576);
            check_picture(|image, x, y| yuyv_at(image, 128, x, y), PixelFormat::Yuyv);
        }

        #[test]
        fn i420_picture_at_128x96() {
            // Y 128x96 = 12288 bytes, then Cb and Cr 64x48 = 3072 each.
            assert_eq!(PixelFormat::I420.image_size(128, 96), 12288 + 2 * 3072);
            check_picture(
                |image, x, y| i420_at(image, 128, 96, x, y),
                PixelFormat::I420,
            );
        }

        #[test]
        fn the_block_at_frame_55_ends_inside_the_picture() {
            let mut image = vec![0u8; PixelFormat::Yuyv.image_size(128, 96) as usize];
            draw(PixelFormat::Yuyv, 128, 96, 55, &mut image);
            // Left edge 55 * 2 = 110, width 16: columns 110..126.
            assert_eq!(yuyv_at(&image, 128, 109, 70), GREY);
            assert_eq!(yuyv_at(&image, 128, 110, 70), BLOCK);
            assert_eq!(yuyv_at(&image, 128, 125, 70), BLOCK);
            assert_eq!(yuyv_at(&image, 128, 127, 70), GREY);
            draw(PixelFormat::Yuyv, 128, 96, 56, &mut image);
            assert_eq!(yuyv_at(&image, 128, 0, 70), BLOCK, "frame 56 is frame 0");
        }

        /// The colour script judges the page's `bars` against these bytes,
        /// so each bar's `(y, cb, cr)` line must be in its `BAR_BYTES`.
        #[test]
        fn the_bar_bytes_are_the_colour_scripts_constants() {
            let script = include_str!("../../../platform/linux/spike/colours.py");
            for [y, cb, cr] in BARS {
                let line = format!("    ({y}, {cb}, {cr}),\n");
                assert!(script.contains(&line), "colours.py lacks {line:?}");
            }
        }

        #[test]
        fn an_unsupported_size_is_a_usage_error() {
            for size in [
                "100x96",
                "96x96",
                "128x70",
                "128x73",
                "0x96",
                "128x0",
                "65536x65536",
                "65536x32768",
                "128",
                "128x",
                "+128x96",
                "128X96",
            ] {
                let line = args(&format!("feed /dev/video10 {size} yuyv 30"));
                assert!(parse_args(&line).is_err(), "accepted {size:?}");
            }
            assert!(parse_args(&args("feed /dev/video10 64x72 yuyv 30")).is_ok());
            // The largest accepted size: its YUYV frame just fits `u32`,
            // and the I420 size must not overflow on the way.
            assert!(parse_args(&args("feed /dev/video10 65472x32768 i420 30")).is_ok());
            assert_eq!(
                PixelFormat::I420.image_size(65472, 32768),
                65472 * 32768 / 2 * 3
            );
        }

        #[test]
        fn a_rate_above_the_modules_bound_is_a_usage_error() {
            assert!(parse_args(&args("feed /dev/video10 128x96 yuyv 1000")).is_ok());
            assert!(parse_args(&args("feed /dev/video10 128x96 yuyv 1001")).is_err());
        }

        #[test]
        fn parses_each_command() {
            let feed = |format, fps, stop, set_parm| {
                Ok(Command::Feed(Feed {
                    node: PathBuf::from("/dev/video10"),
                    width: 1280,
                    height: 720,
                    format,
                    fps,
                    stop,
                    set_parm,
                }))
            };
            let base = "feed /dev/video10 1280x720";
            assert_eq!(
                parse_args(&args(&format!("{base} yuyv 30"))),
                feed(PixelFormat::Yuyv, 30, Stop::Never, true)
            );
            assert_eq!(
                parse_args(&args(&format!("{base} i420 15 --frames 300 --no-parm"))),
                feed(PixelFormat::I420, 15, Stop::After(300), false)
            );
            assert_eq!(
                parse_args(&args(&format!("{base} yuyv 30 --no-parm --hold-after-one"))),
                feed(PixelFormat::Yuyv, 30, Stop::HoldAfterOne, false)
            );
            assert_eq!(
                parse_args(&args("watch-usage /dev/video10")),
                Ok(Command::WatchUsage(PathBuf::from("/dev/video10")))
            );
        }

        #[test]
        fn missing_extra_or_conflicting_arguments_are_usage_errors() {
            let base = "feed /dev/video10 1280x720";
            for line in [
                String::new(),
                "watch-usage".into(),
                "watch-usage /dev/video10 extra".into(),
                "watch-usage --frames".into(),
                "feed".into(),
                base.to_owned(),
                format!("{base} yuyv"),
                format!("{base} nv12 30"),
                format!("{base} yuyv 0"),
                format!("{base} yuyv fast"),
                format!("{base} yuyv 30 extra"),
                format!("{base} yuyv 30 --frames"),
                format!("{base} yuyv 30 --frames 0"),
                format!("{base} yuyv 30 --frames 3 --frames 4"),
                format!("{base} yuyv 30 --frames 3 --hold-after-one"),
                format!("{base} yuyv 30 --no-parm --no-parm"),
                "feed --no-parm 1280x720 yuyv 30".into(),
                "frobnicate".into(),
            ] {
                assert!(parse_args(&args(&line)).is_err(), "accepted {line:?}");
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    use std::io::Write;
    // Nothing is left to report a failure to write this to.
    let _ = writeln!(std::io::stderr(), "spike_b3 runs on Linux only");
    std::process::ExitCode::from(7)
}
