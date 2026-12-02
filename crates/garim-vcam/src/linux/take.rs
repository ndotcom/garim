// SPDX-License-Identifier: GPL-3.0-or-later
//! Taking Garim Camera's v4l2loopback device as its writer: finding it by
//! its label, opening it, proving the descriptor's role, setting the
//! controls and the timeout image, subscribing to the usage event
//! (ADR-0022), and priming every output buffer with the placeholder before
//! the output stream starts. Plain functions over the seam of `device`; no
//! `unsafe`.
//!
//! Invariants: the only picture written here is the placeholder. A held
//! take queues no frame; a take held at its buffers (they are busy) has
//! loaded the placeholder as the timeout image on a device whose role it
//! proved. A take refused while priming
//! may have filled and queued buffers with the placeholder, nothing else.
//! What a try that ends `Held` may have done to a device that is not
//! ours: nothing, when the first `S_FMT` is refused; when the device is at
//! another size and a reader holds it, `keep_format` written to 0 and the
//! output format taken and released (`held_at_another_size`), on every
//! pass until the reader lets go. A refusal after the role proof (a layout
//! other than asked, or a later step failing) may have written
//! `keep_format` 0. Every node opened and not returned is closed before a
//! function returns; every doubt about a descriptor's role ends in `Held`
//! or an error, never in a descriptor that writes. Each `errno` reading
//! below is taken from the module's source, v4l2loopback `v4l2loopback.c`
//! at v0.15.4, by function name, and was measured in the Linux test guest
//! on 0.15.3.

#![forbid(unsafe_code)]

use garim_core::{Recovery, Stage, StageError};

use std::num::NonZeroU32;

use super::device::{Errno, Node, NodeNumbers, Nodes, PixFormat};
use super::sys;
use crate::SessionState;

/// The card label of Garim Camera's device (ADR-0022).
pub(super) const LABEL: &str = "Garim Camera";
/// `driver` of `v4l2_capability` as the module fills it
/// (`vidioc_querycap`); OBS matches the same name.
const LOOPBACK_DRIVER: &str = "v4l2 loopback";
/// The one format the device has: YUYV 1280x720, rows unpadded
/// (ADR-0022). The granted format must equal it, stride and image size
/// included: the module clamps a size it does not take instead of refusing
/// it (`v4l2l_fill_format`).
pub(super) const ASKED: PixFormat = PixFormat {
    width: crate::yuyv::WIDTH as u32,
    height: crate::yuyv::HEIGHT as u32,
    fourcc: sys::PIX_FMT_YUYV,
    bytes_per_line: (crate::yuyv::WIDTH * 2) as u32,
    size_image: crate::yuyv::YUYV_LEN as u32,
};
/// Ten frame intervals, the figure the maintainer chose (ADR-0022).
pub(super) const TIMEOUT_MS: i32 = 333;
/// 1/30 s (ADR-0022, measurement 1).
pub(super) const FRAME_INTERVAL: (u32, u32) = (1, 30);

/// What a take ended in when it did not fail.
pub(super) enum TakeOutcome<D> {
    /// This descriptor is the writer of `/dev/video<number>`, set up,
    /// subscribed, primed and streaming, with `buffers` output buffers
    /// mapped.
    Owner {
        node: D,
        number: u32,
        buffers: NonZeroU32,
    },
    /// The device is not ours to write now; nothing of ours is open.
    /// `opened`: some open in this take succeeded, so the node was opened
    /// and closed again (a close the camera helper's node watch sees);
    /// false when the only open was refused (the module's opener limit).
    Held { hold: Hold, opened: bool },
}

/// What [`open_writer`] got.
enum Opened<D> {
    /// A descriptor proven the writer, the format asked for.
    Writer(D),
    /// Another writer holds the device; `opened` as in [`TakeOutcome::Held`].
    Held { opened: bool },
}

/// Why a take was held; compared to log a change once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Hold {
    /// Another writer holds the device, or its format.
    Writer,
    /// The output buffers are busy: `vidioc_reqbufs` answers `EBUSY` when
    /// another program has the frame memory mapped (L1739-1742 at v0.15.4)
    /// or another opener holds the output stream's buffers (L1725-1728 at
    /// v0.15.4); which one is not told apart.
    BusyBuffers,
}

/// A take that failed: why, what `start` returns, and the session it
/// leaves (`DriverAbsent` for a driver that is not there, `NotFeeding`
/// otherwise).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Refused {
    pub(super) cause: Cause,
    pub(super) error: StageError,
    pub(super) session: SessionState,
}

/// Which refusal it was; compared to log a new cause once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Cause {
    /// No node carries the label.
    NoNode,
    /// More than one node carries the label.
    TwoNodes,
    /// The node is not v4l2loopback's, or its card is not the label.
    NotLoopback,
    /// The device was made without `exclusive_caps`.
    NotExclusive,
    /// The module granted a format other than the asked one.
    FormatNotGranted,
    /// `S_FMT` refused the format twice with no writer streaming.
    FormatRefused,
    /// The timeout image could not be loaded.
    ImageLoad,
    /// The module refuses both usage event ids.
    NoEvent,
    /// A subscription failed with an `errno` other than `EINVAL`.
    Subscribe,
    /// The device went (`ENODEV`, `ENXIO`).
    Gone,
    /// Mapping, filling or queueing the output buffers, or starting the
    /// output stream, failed.
    Prime,
    /// Any other call failed.
    Call,
}

impl Cause {
    fn refused(self) -> Refused {
        let (recovery, session) = match self {
            Cause::NoNode | Cause::NotLoopback | Cause::NoEvent | Cause::Gone => {
                (Recovery::WaitForDevice, SessionState::DriverAbsent)
            }
            Cause::TwoNodes
            | Cause::NotExclusive
            | Cause::FormatNotGranted
            | Cause::FormatRefused
            | Cause::ImageLoad
            | Cause::Subscribe
            | Cause::Prime
            | Cause::Call => (Recovery::Restart, SessionState::NotFeeding),
        };
        Refused {
            cause: self,
            error: StageError {
                stage: Stage::Output,
                recovery,
            },
            session,
        }
    }
}

/// A call of the take failed with `errno`: the device going is `Gone`;
/// anything else, `EACCES` from an open included (a user outside group
/// `video`, or a node udev has not yet given to the group), is `Call`.
fn failed(call: &'static str, errno: Errno) -> Refused {
    tracing::debug!(call, errno = errno.0, "a call of the take failed");
    match errno {
        Errno(libc::ENODEV | libc::ENXIO) => Cause::Gone.refused(),
        _ => Cause::Call.refused(),
    }
}

/// Finds the one node with the label (reading the sysfs directory) and
/// takes it: opens a writer, arms it, subscribes and primes it. No node:
/// `WaitForDevice`; two or more: `Restart`, none opened. Writes only the
/// placeholder, into every output buffer, before it starts the stream; a
/// held take queues no frame. Every node it opened and does not return is
/// closed (its maps unmapped first) before it returns.
pub(super) fn take<N: Nodes>(
    nodes: &mut N,
    placeholder: &[u8],
) -> Result<TakeOutcome<N::Node>, Refused> {
    let mut found = NodeNumbers::default();
    nodes
        .labelled(LABEL, &mut found)
        .map_err(|errno| failed("labelled", errno))?;
    let number = match (found.single(), found.found()) {
        (Some(number), _) => number,
        (None, 0) => return Err(Cause::NoNode.refused()),
        (None, count) => {
            tracing::debug!(count, "more than one device carries Garim Camera's label");
            return Err(Cause::TwoNodes.refused());
        }
    };
    let mut node = match open_writer(nodes, number)? {
        Opened::Writer(node) => node,
        Opened::Held { opened } => {
            let hold = Hold::Writer;
            return Ok(TakeOutcome::Held { hold, opened });
        }
    };
    arm(nodes, &node, number, placeholder)?;
    listen(&node)?;
    let Some(buffers) = prime(&mut node, placeholder)? else {
        let hold = Hold::BusyBuffers;
        return Ok(TakeOutcome::Held { hold, opened: true });
    };
    Ok(TakeOutcome::Owner {
        node,
        number,
        buffers,
    })
}

/// Opens `video<number>`, checks it, asks for the format and proves the
/// descriptor is the writer, at most twice; `Held` when another writer
/// holds the device, saying whether an open succeeded on the way. The
/// format is asked for, and the descriptor's role proven, before any
/// control is written: a held device, and a descriptor
/// in the image role, are left with nothing written to them. A descriptor
/// that took the image role from a flag someone left set is closed and the
/// node opened again: its `S_FMT` already used the flag up
/// (`vidioc_s_fmt_vid` clears `timeout_image_io` when the image's
/// descriptor sets its format), so the second open is an ordinary one
/// unless someone set the flag again in between.
fn open_writer<N: Nodes>(nodes: &mut N, number: u32) -> Result<Opened<N::Node>, Refused> {
    let mut opened = false;
    for _ in 0..2 {
        let node = match nodes.open(number) {
            Ok(node) => node,
            // The module's opener limit (`v4l2_loopback_open`).
            Err(Errno(libc::EBUSY)) => return Ok(Opened::Held { opened }),
            Err(errno) => return Err(failed("open", errno)),
        };
        opened = true;
        check_device(&node)?;
        let Some(granted) = set_format(&node)? else {
            return Ok(Opened::Held { opened });
        };
        if !is_writer(&node)? {
            tracing::trace!(number, "a descriptor took the image role; opened again");
            continue;
        }
        clear_keep_format(&node)?;
        if !as_asked(granted)? && held_at_another_size(&node)? {
            return Ok(Opened::Held { opened });
        }
        return Ok(Opened::Writer(node));
    }
    Ok(Opened::Held { opened })
}

/// `keep_format` to 0, once the format is asked for and the descriptor is
/// known to be a writer. With it set the module keeps a device's buffers
/// across every close (`v4l2_loopback_close`), so a reader could stream an
/// earlier writer's frames with no writer, and `S_FMT` returns the kept
/// format instead of the asked one (`vidioc_try_fmt_vid`). While this
/// descriptor owns the device clearing it frees nothing (the control
/// handler frees only with no owner).
fn clear_keep_format(node: &impl Node) -> Result<(), Refused> {
    node.set_control(sys::CID_KEEP_FORMAT, 0)
        .map_err(|errno| failed("s_ctrl keep_format", errno))
}

/// Whether a granted format is the asked one: `true`; another size or
/// fourcc: `false` (the device's format is held, by `keep_format` or by
/// another opener, `vidioc_try_fmt_vid`); the asked size and fourcc with
/// another stride or image size: `FormatNotGranted`, a layout the module
/// computed differently, which no retry on this descriptor changes.
fn as_asked(granted: PixFormat) -> Result<bool, Refused> {
    if granted == ASKED {
        return Ok(true);
    }
    let same_picture = granted.width == ASKED.width
        && granted.height == ASKED.height
        && granted.fourcc == ASKED.fourcc;
    if !same_picture {
        return Ok(false);
    }
    tracing::debug!(
        bytes_per_line = granted.bytes_per_line,
        size_image = granted.size_image,
        "the module granted another layout than Garim Camera's"
    );
    Err(Cause::FormatNotGranted.refused())
}

/// The device's format is another size or fourcc: `S_FMT` once more now
/// that `keep_format` is cleared. `false` when the asked format is granted
/// (the lock was `keep_format`'s); `true` when the device is held: the
/// second grant is still another size, which is what the module answers
/// while another opener (a reader that stayed after its writer left) holds
/// the format, measured in the Linux test guest on 0.15.3, or `EBUSY`, a
/// mapping that outlived its descriptor. A try that ends here has written
/// `keep_format` to 0 and taken and released the output format on a device
/// that is not ours, on every pass until the reader lets go.
fn held_at_another_size(node: &impl Node) -> Result<bool, Refused> {
    match node.set_output_format(&ASKED) {
        Ok(granted) => Ok(!as_asked(granted)?),
        Err(Errno(libc::EBUSY)) => Ok(true),
        Err(errno) => Err(failed("s_fmt", errno)),
    }
}

/// `QUERYCAP`: the driver must be exactly v4l2loopback's and the card the
/// label (else `WaitForDevice`). An output capability is not required:
/// with a writer streaming, an exclusive device reports capture only. A
/// device reporting capture and output together was made without
/// `exclusive_caps` (`vidioc_querycap`, `announce_all_caps`): there the
/// role proof does not hold, and browsers drop such a device (ADR-0022,
/// measurement 9), so it is an error, never `Held`.
fn check_device(node: &impl Node) -> Result<(), Refused> {
    let caps = node
        .capabilities()
        .map_err(|errno| failed("querycap", errno))?;
    if !super::device::field_is(&caps.driver, LOOPBACK_DRIVER)
        || !super::device::field_is(&caps.card, LABEL)
    {
        return Err(Cause::NotLoopback.refused());
    }
    if caps.capture && caps.output {
        tracing::debug!("Garim Camera's device was made without exclusive_caps");
        return Err(Cause::NotExclusive.refused());
    }
    Ok(())
}

/// `S_FMT` on the output side; the granted format when this descriptor
/// now holds the format, `None` when another writer does. `EBUSY`: a
/// holder that has set the format and not written (`vidioc_s_fmt_vid`, the
/// format token taken). `EINVAL`: either a writer is streaming
/// (`check_buffer_capability` refuses the output side to everyone else,
/// and `G_FMT` on the same descriptor fails too) or the module refused the
/// format; `G_FMT` succeeding means that writer left in between, or the
/// refusal was the module's, so `S_FMT` is tried once more and only a
/// second `EINVAL` is an error.
fn set_format(node: &impl Node) -> Result<Option<PixFormat>, Refused> {
    match node.set_output_format(&ASKED) {
        Ok(granted) => Ok(Some(granted)),
        Err(Errno(libc::EBUSY)) => Ok(None),
        Err(Errno(libc::EINVAL)) => match node.output_format() {
            Err(Errno(libc::EINVAL)) => Ok(None),
            Err(errno) => Err(failed("g_fmt", errno)),
            Ok(_) => match node.set_output_format(&ASKED) {
                Ok(granted) => Ok(Some(granted)),
                Err(Errno(libc::EBUSY)) => Ok(None),
                Err(Errno(libc::EINVAL)) => Err(Cause::FormatRefused.refused()),
                Err(errno) => Err(failed("s_fmt", errno)),
            },
        },
        Err(errno) => Err(failed("s_fmt", errno)),
    }
}

/// Proves the descriptor is the writer: `ENUM_FMT` on the capture side
/// fails with `EINVAL` for a writer that has not streamed, and succeeds
/// for the image's descriptor (`check_buffer_capability` short-circuits
/// for it). `true` for a writer.
fn is_writer(node: &impl Node) -> Result<bool, Refused> {
    match node.first_capture_format() {
        Err(Errno(libc::EINVAL)) => Ok(true),
        Ok(()) => Ok(false),
        Err(errno) => Err(failed("enum_fmt", errno)),
    }
}

/// `sustain_framerate` 0 (with it on and no timeout the module repeats the
/// last real frame without end), `timeout` 333 ms, then the image. Both
/// controls are set before the first frame, or nothing is written.
fn arm<N: Nodes>(
    nodes: &mut N,
    writer: &N::Node,
    number: u32,
    placeholder: &[u8],
) -> Result<(), Refused> {
    writer
        .set_control(sys::CID_SUSTAIN_FRAMERATE, 0)
        .map_err(|errno| failed("s_ctrl sustain_framerate", errno))?;
    writer
        .set_control(sys::CID_TIMEOUT, TIMEOUT_MS)
        .map_err(|errno| failed("s_ctrl timeout", errno))?;
    load_placeholder(nodes, writer, number, placeholder).map_err(|errno| {
        use_flag_up(nodes, number);
        match failed("load image", errno).cause {
            Cause::Gone => Cause::Gone.refused(),
            _ => Cause::ImageLoad.refused(),
        }
    })
}

/// The image: the flag `timeout_image_io` makes the next opener the
/// image's descriptor (`v4l2_loopback_open`); `S_FMT` succeeding on it is
/// the proof that it is (an ordinary second opener gets `EBUSY` while this
/// writer holds the format). The image node is closed before returning.
fn load_placeholder<N: Nodes>(
    nodes: &mut N,
    writer: &N::Node,
    number: u32,
    placeholder: &[u8],
) -> Result<(), Errno> {
    writer.set_control(sys::CID_TIMEOUT_IMAGE_IO, 1)?;
    let image = nodes.open(number)?;
    image.set_output_format(&ASKED)?;
    image.load_image(placeholder)
}

/// After a failed load: one open that sets the format and closes, so the
/// flag is not left for a reader's open to take the image role. It cannot
/// clear the flag while another process holds the image role (its `S_FMT`
/// gets `EBUSY`); the next take's role proof then absorbs it.
fn use_flag_up<N: Nodes>(nodes: &mut N, number: u32) {
    let used = nodes
        .open(number)
        .and_then(|node| node.set_output_format(&ASKED));
    tracing::debug!(
        used = used.is_ok(),
        "the image flag was used up after a failed load"
    );
}

/// `S_PARM` 1/30, then each usage event id subscribed separately with
/// `SEND_INITIAL`. `EINVAL` is a refusal (upstream refuses Ubuntu's id,
/// `vidioc_subscribe_event`); any other `errno` is an error. Both refused:
/// a module without the event, below ADR-0022's minimum.
fn listen(node: &impl Node) -> Result<(), Refused> {
    let (numerator, denominator) = FRAME_INTERVAL;
    node.set_interval(numerator, denominator)
        .map_err(|errno| failed("s_parm", errno))?;
    let mut subscribed = false;
    for event in [sys::USAGE_UPSTREAM, sys::USAGE_UBUNTU] {
        match node.subscribe(event) {
            Ok(()) => subscribed = true,
            Err(Errno(libc::EINVAL)) => {}
            Err(errno) => {
                return Err(match failed("subscribe", errno).cause {
                    Cause::Gone => Cause::Gone.refused(),
                    _ => Cause::Subscribe.refused(),
                });
            }
        }
    }
    if subscribed {
        Ok(())
    } else {
        Err(Cause::NoEvent.refused())
    }
}

/// Maps the output buffers, writes the placeholder into every one, queues
/// all but the last, starts the output stream and queues the last; the
/// count of buffers, or `None` when the buffers are busy (`EBUSY`: mapped
/// by another program, or another opener holds the stream). Any other
/// failure refuses the take (`Prime`, or `Gone` for a device that went);
/// the caller then drops the node, maps first.
///
/// No reader can stream before the start: while `keep_format` is 0 the
/// module refuses a reader's `STREAMON` with `EIO` until a writer holds the
/// output stream (`vidioc_streamon`), and this writer takes it only in its
/// own `STREAMON`, once every buffer holds the placeholder. Every buffer is
/// filled before any is queued. The last queue comes after the start
/// because a queue stops the module's timers and they restart only while a
/// writer holds the stream (`buffer_written`, `check_timers`): queued last,
/// it starts the timeout timer, so the placeholder follows by itself, and
/// it wakes a reader already waiting. A take that fails between its first
/// queue and its last leaves those timers stopped until the next take's
/// last queue; a reader streaming across it stays on the placeholder just
/// queued. This follows `v4l2-ctl --stream-out-mmap`, which fills and
/// queues its buffers before it starts the stream
/// (`utils/v4l2-ctl/v4l2-ctl-streaming.cpp` at 95ad25f6, v4l-utils).
///
/// What is left (ADR-0022, "The writer queues mapped buffers"):
/// - A device another program left with `keep_format` set lets a reader
///   stream what that program left (its last frames, or memory the module
///   allocated without clearing it if it left no buffers) until the take
///   clears the control, which it does only once it has proven its role.
/// - A program that itself requests, maps or dequeues the device's buffers
///   without a stream can begin to do so only in the milliseconds between
///   the take's `S_FMT` and this fill (`vidioc_dqbuf` checks no stream);
///   one that maps in that window keeps what it mapped for as long as it
///   holds the map, which can be memory the module allocated without
///   clearing it (v4l2loopback issue 678), on a machine that captures a
///   raw camera frame. Garim's takes wait (busy buffers) until it lets go.
/// - When another opener already owns buffers the module grants their
///   count (`vidioc_reqbufs`), which can be below the device's own; the
///   buffers beyond the grant are never written by Garim, as with `write`.
/// - A reader that lags the whole ring, or copies while the module or this
///   writer writes a buffer, can get a frame torn between two of Garim's
///   pictures or a picture and the placeholder; every byte comes from one
///   of Garim's covered pictures or the placeholder.
fn prime(node: &mut impl Node, placeholder: &[u8]) -> Result<Option<NonZeroU32>, Refused> {
    let buffers = match node.map_buffers() {
        Ok(buffers) => buffers,
        Err(Errno(libc::EBUSY)) => return Ok(None),
        Err(errno) => return Err(priming_failed("reqbufs", errno)),
    };
    let last = buffers.get() - 1;
    for index in 0..buffers.get() {
        node.fill(index, placeholder)
            .map_err(|errno| priming_failed("fill", errno))?;
    }
    for index in 0..last {
        node.queue(index)
            .map_err(|errno| priming_failed("qbuf", errno))?;
    }
    node.start_stream()
        .map_err(|errno| priming_failed("streamon", errno))?;
    node.queue(last)
        .map_err(|errno| priming_failed("qbuf", errno))?;
    Ok(Some(buffers))
}

/// A priming call failed: `Gone` for a device that went, `Prime` otherwise.
fn priming_failed(call: &'static str, errno: Errno) -> Refused {
    match failed(call, errno).cause {
        Cause::Gone => Cause::Gone.refused(),
        _ => Cause::Prime.refused(),
    }
}
