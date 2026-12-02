// SPDX-License-Identifier: GPL-3.0-or-later
//! The scripted [`Calls`] for tests: plays the answers a test pushed and
//! records every call, the unmapping of a buffer included, in one ordered
//! log. Each call takes the first pushed answer of its own kind, so a test
//! writes each kind's answers in order without interleaving the kinds; a
//! call with no answer of its kind left panics with the call's name.
//! `close`, `close_wake` and the unmap need no answer and always succeed;
//! `wake` succeeds unless [`Scripted::fail_wake`] was set. `node_name`
//! answers from the names [`Scripted::name`] set, `None` for any other
//! node, and is not logged: it reads a sysfs file, not the device, so the
//! log stays the device's calls.
//!
//! A [`PollAnswer::UntilWoken`] blocks the polling thread until another
//! thread wakes the pipe or closes its write end, as the real read end
//! reports `POLLIN` or `POLLHUP` then; `drain` clears the wake, not the
//! hang-up. `node_index` answers from [`Scripted::index`] and, like
//! `node_name`, is not logged. `now` reads a clock that starts at zero and moves only by
//! [`Scripted::advance`]. A `wake` after `close_wake` panics: a write to
//! a descriptor already closed, which the real system may have given to
//! another file.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use garim_core::CaptureTime;

use super::calls::{CallResult, Calls, Errno, Fd, Mapping, Ready, WakeRead, WakeWrite};
use super::sys::{
    Buffer, Capability, FmtDesc, Format, Fract, FrmIvalEnum, FrmSizeEnum, RequestBuffers,
    StreamParm,
};

/// One call as it was made, with every argument the kernel would read, so
/// a test sees what the code asked and not only that it asked.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Call {
    Open(PathBuf),
    Close(Fd),
    QueryCapability(Fd),
    EnumFormat {
        fd: Fd,
        buffer_type: u32,
        index: u32,
    },
    EnumFrameSizes {
        fd: Fd,
        pixel_format: u32,
        index: u32,
    },
    EnumFrameIntervals {
        fd: Fd,
        pixel_format: u32,
        size: [u32; 2],
        index: u32,
    },
    SetFormat {
        fd: Fd,
        buffer_type: u32,
        pixel_format: u32,
        size: [u32; 2],
        field: u32,
    },
    GetParm {
        fd: Fd,
        buffer_type: u32,
    },
    SetParm {
        fd: Fd,
        buffer_type: u32,
        interval: Fract,
    },
    RequestBuffers {
        fd: Fd,
        buffer_type: u32,
        memory: u32,
        count: u32,
    },
    QueryBuffer {
        fd: Fd,
        buffer_type: u32,
        memory: u32,
        index: u32,
    },
    QueueBuffer {
        fd: Fd,
        buffer_type: u32,
        memory: u32,
        index: u32,
    },
    DequeueBuffer {
        fd: Fd,
        buffer_type: u32,
        memory: u32,
    },
    StreamOn {
        fd: Fd,
        buffer_type: u32,
    },
    StreamOff {
        fd: Fd,
        buffer_type: u32,
    },
    Mmap {
        fd: Fd,
        length: u32,
        offset: u32,
    },
    /// A mapping dropped, by the `offset` it was mapped at.
    Munmap {
        offset: u32,
    },
    Poll {
        device: Fd,
        wake: Fd,
        timeout: Duration,
    },
    WakePipe,
    Wake(Fd),
    CloseWake(Fd),
    Drain(Fd),
}

/// Whether the next `wake` blocks ([`Scripted::hold_wake`]).
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum WakeHold {
    #[default]
    Off,
    /// The next `wake` will block.
    Armed,
    /// A `wake` is blocked until `release`.
    Holding,
}

/// What `poll` answers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PollAnswer {
    Now(CallResult<Ready>),
    /// Block until the pipe is woken or its write end closed.
    UntilWoken,
}

/// One answer, by the kind of call it answers. An `Ok` value of an in-out
/// request replaces the caller's whole structure, as the kernel fills it.
#[derive(Clone, Debug)]
pub(crate) enum Answer {
    /// `Ok` hands out the next descriptor number.
    Open(CallResult<()>),
    QueryCapability(CallResult<Capability>),
    EnumFormat(CallResult<FmtDesc>),
    EnumFrameSizes(CallResult<FrmSizeEnum>),
    EnumFrameIntervals(CallResult<FrmIvalEnum>),
    SetFormat(CallResult<Format>),
    GetParm(CallResult<StreamParm>),
    SetParm(CallResult<StreamParm>),
    RequestBuffers(CallResult<RequestBuffers>),
    QueryBuffer(CallResult<Buffer>),
    QueueBuffer(CallResult<()>),
    DequeueBuffer(CallResult<Buffer>),
    StreamOn(CallResult<()>),
    StreamOff(CallResult<()>),
    /// `Ok` holds the mapped bytes.
    Mmap(CallResult<Vec<u8>>),
    Poll(PollAnswer),
    /// `Ok` hands out the next two descriptor numbers.
    WakePipe(CallResult<()>),
}

impl Answer {
    fn kind(&self) -> std::mem::Discriminant<Answer> {
        std::mem::discriminant(self)
    }
}

#[derive(Default)]
struct State {
    answers: VecDeque<Answer>,
    log: Vec<Call>,
    /// The published names `node_name` answers.
    names: Vec<(PathBuf, String)>,
    next_fd: i32,
    woken: bool,
    wake_closed: bool,
    fail_wake: bool,
    /// Calls of this kind block, after being recorded, until `release`.
    held: Option<std::mem::Discriminant<Answer>>,
    /// The indexes `node_index` answers.
    indexes: Vec<(PathBuf, u32)>,
    /// What `now` answers.
    clock: Duration,
    wake_hold: WakeHold,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn record(&self, call: Call) {
        self.lock().log.push(call);
        self.changed.notify_all();
    }
}

/// The scripted calls; clones share one script and one log.
#[derive(Clone, Default)]
pub(crate) struct Scripted {
    shared: Arc<Shared>,
}

impl Scripted {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn push(&self, answer: Answer) {
        self.shared.lock().answers.push_back(answer);
    }

    /// Every call made so far, in order.
    pub(crate) fn log(&self) -> Vec<Call> {
        self.shared.lock().log.clone()
    }

    /// Room for `calls` more log entries, so recording them allocates
    /// nothing (the allocation test).
    pub(crate) fn reserve_log(&self, calls: usize) {
        self.shared.lock().log.reserve(calls);
    }

    /// Makes `node_name(node)` answer `name`.
    pub(crate) fn name(&self, node: &Path, name: &str) {
        let names = &mut self.shared.lock().names;
        names.push((node.to_path_buf(), name.to_owned()));
    }

    /// Makes every `wake` fail with `EBADF`.
    pub(crate) fn fail_wake(&self) {
        self.shared.lock().fail_wake = true;
    }

    /// Makes every call of `kind`'s kind block, once recorded, until
    /// [`Scripted::release`] or the next `hold` of another kind, which
    /// takes its place in one step: a device that does not answer.
    pub(crate) fn hold(&self, kind: &Answer) {
        self.shared.lock().held = Some(kind.kind());
        self.shared.changed.notify_all();
    }

    /// Makes the next `wake` block, once recorded, until
    /// [`Scripted::release`]; later ones do not.
    pub(crate) fn hold_wake(&self) {
        self.shared.lock().wake_hold = WakeHold::Armed;
    }

    /// Ends every hold.
    pub(crate) fn release(&self) {
        let mut state = self.shared.lock();
        state.held = None;
        state.wake_hold = WakeHold::Off;
        drop(state);
        self.shared.changed.notify_all();
    }

    /// Makes `node_index(node)` answer `index`, in place of an earlier one.
    pub(crate) fn index(&self, node: &Path, index: u32) {
        let indexes = &mut self.shared.lock().indexes;
        indexes.retain(|(at, _)| at != node);
        indexes.push((node.to_path_buf(), index));
    }

    /// Moves the clock `now` reads forward by `by`.
    pub(crate) fn advance(&self, by: Duration) {
        self.shared.lock().clock += by;
    }

    /// Waits at most `timeout` for the log to satisfy `done`; whether it
    /// did.
    pub(crate) fn wait_for(&self, timeout: Duration, done: impl Fn(&[Call]) -> bool) -> bool {
        let state = self.shared.lock();
        let (state, _) = (self.shared.changed)
            .wait_timeout_while(state, timeout, |state| !done(&state.log))
            .unwrap_or_else(PoisonError::into_inner);
        done(&state.log)
    }

    /// Records `call` and takes the first answer of `kind`'s kind, after
    /// waiting while that kind is held.
    fn answer(&self, call: Call, kind: &Answer) -> Answer {
        let mut state = self.shared.lock();
        state.log.push(call.clone());
        self.shared.changed.notify_all();
        let held = |state: &mut State| state.held == Some(kind.kind());
        let mut state =
            (self.shared.changed.wait_while(state, held)).unwrap_or_else(PoisonError::into_inner);
        let position = state.answers.iter().position(|a| a.kind() == kind.kind());
        match position.and_then(|at| state.answers.remove(at)) {
            Some(answer) => answer,
            None => {
                drop(state);
                panic!("scripted: no answer left for {call:?}")
            }
        }
    }

    fn next_fd(&self) -> Fd {
        let mut state = self.shared.lock();
        state.next_fd += 1;
        Fd(100 + state.next_fd)
    }
}

/// Copies an in-out request's scripted value into the caller's structure.
fn fill<T: Copy>(result: CallResult<T>, arg: &mut T) -> CallResult<()> {
    result.map(|value| *arg = value)
}

macro_rules! take {
    ($self:ident, $call:expr, $variant:ident) => {
        match $self.answer($call, &Answer::$variant(Err(Errno(0)))) {
            Answer::$variant(result) => result,
            _ => unreachable!("answers are taken by kind"),
        }
    };
}

/// A scripted buffer: its bytes, and the log its drop is recorded in.
pub(crate) struct ScriptedMapping {
    bytes: Vec<u8>,
    offset: u32,
    shared: Arc<Shared>,
}

impl Mapping for ScriptedMapping {
    fn bytes(&self, len: u32) -> Option<&[u8]> {
        let len = usize::try_from(len).ok()?;
        if len == 0 {
            return None;
        }
        self.bytes.get(..len)
    }
}

impl Drop for ScriptedMapping {
    fn drop(&mut self) {
        let offset = self.offset;
        self.shared.record(Call::Munmap { offset });
    }
}

impl Calls for Scripted {
    type Mapping = ScriptedMapping;

    fn open(&self, path: &Path) -> CallResult<Fd> {
        take!(self, Call::Open(path.to_path_buf()), Open)?;
        Ok(self.next_fd())
    }

    fn close(&self, fd: Fd) -> CallResult<()> {
        self.shared.record(Call::Close(fd));
        Ok(())
    }

    fn query_capability(&self, fd: Fd) -> CallResult<Capability> {
        take!(self, Call::QueryCapability(fd), QueryCapability)
    }

    fn enum_format(&self, fd: Fd, desc: &mut FmtDesc) -> CallResult<()> {
        let call = Call::EnumFormat {
            fd,
            buffer_type: desc.type_,
            index: desc.index,
        };
        fill(take!(self, call, EnumFormat), desc)
    }

    fn enum_frame_sizes(&self, fd: Fd, size: &mut FrmSizeEnum) -> CallResult<()> {
        let call = Call::EnumFrameSizes {
            fd,
            pixel_format: size.pixel_format,
            index: size.index,
        };
        fill(take!(self, call, EnumFrameSizes), size)
    }

    fn enum_frame_intervals(&self, fd: Fd, interval: &mut FrmIvalEnum) -> CallResult<()> {
        let call = Call::EnumFrameIntervals {
            fd,
            pixel_format: interval.pixel_format,
            size: [interval.width, interval.height],
            index: interval.index,
        };
        fill(take!(self, call, EnumFrameIntervals), interval)
    }

    fn set_format(&self, fd: Fd, format: &mut Format) -> CallResult<()> {
        let call = Call::SetFormat {
            fd,
            buffer_type: format.type_,
            pixel_format: format.pix.pixelformat,
            size: [format.pix.width, format.pix.height],
            field: format.pix.field,
        };
        fill(take!(self, call, SetFormat), format)
    }

    fn get_parm(&self, fd: Fd, parm: &mut StreamParm) -> CallResult<()> {
        let buffer_type = parm.type_;
        fill(
            take!(self, Call::GetParm { fd, buffer_type }, GetParm),
            parm,
        )
    }

    fn set_parm(&self, fd: Fd, parm: &mut StreamParm) -> CallResult<()> {
        let call = Call::SetParm {
            fd,
            buffer_type: parm.type_,
            interval: parm.capture.timeperframe,
        };
        fill(take!(self, call, SetParm), parm)
    }

    fn request_buffers(&self, fd: Fd, request: &mut RequestBuffers) -> CallResult<()> {
        let call = Call::RequestBuffers {
            fd,
            buffer_type: request.type_,
            memory: request.memory,
            count: request.count,
        };
        fill(take!(self, call, RequestBuffers), request)
    }

    fn query_buffer(&self, fd: Fd, buffer: &mut Buffer) -> CallResult<()> {
        let call = Call::QueryBuffer {
            fd,
            buffer_type: buffer.type_,
            memory: buffer.memory,
            index: buffer.index,
        };
        fill(take!(self, call, QueryBuffer), buffer)
    }

    fn queue_buffer(&self, fd: Fd, buffer: &mut Buffer) -> CallResult<()> {
        let call = Call::QueueBuffer {
            fd,
            buffer_type: buffer.type_,
            memory: buffer.memory,
            index: buffer.index,
        };
        take!(self, call, QueueBuffer)
    }

    fn dequeue_buffer(&self, fd: Fd, buffer: &mut Buffer) -> CallResult<()> {
        let call = Call::DequeueBuffer {
            fd,
            buffer_type: buffer.type_,
            memory: buffer.memory,
        };
        fill(take!(self, call, DequeueBuffer), buffer)
    }

    fn stream_on(&self, fd: Fd, buffer_type: u32) -> CallResult<()> {
        take!(self, Call::StreamOn { fd, buffer_type }, StreamOn)
    }

    fn stream_off(&self, fd: Fd, buffer_type: u32) -> CallResult<()> {
        take!(self, Call::StreamOff { fd, buffer_type }, StreamOff)
    }

    fn mmap(&self, fd: Fd, length: u32, offset: u32) -> CallResult<ScriptedMapping> {
        let call = Call::Mmap { fd, length, offset };
        let bytes = take!(self, call, Mmap)?;
        Ok(ScriptedMapping {
            bytes,
            offset,
            shared: Arc::clone(&self.shared),
        })
    }

    fn poll(&self, device: Fd, wake: &WakeRead, timeout: Duration) -> CallResult<Ready> {
        let call = Call::Poll {
            device,
            wake: wake.fd(),
            timeout,
        };
        let answer = self.answer(call, &Answer::Poll(PollAnswer::UntilWoken));
        match answer {
            // A negative device is ignored, as `poll(2)` ignores it.
            Answer::Poll(PollAnswer::Now(result)) if device.0 < 0 => result.map(|ready| Ready {
                woken: ready.woken,
                ..Ready::default()
            }),
            Answer::Poll(PollAnswer::Now(result)) => result,
            Answer::Poll(PollAnswer::UntilWoken) => {
                let state = self.shared.lock();
                let woken = |state: &mut State| !state.woken && !state.wake_closed;
                let state = (self.shared.changed.wait_while(state, woken))
                    .unwrap_or_else(PoisonError::into_inner);
                drop(state);
                Ok(Ready {
                    woken: true,
                    ..Ready::default()
                })
            }
            _ => unreachable!("answers are taken by kind"),
        }
    }

    fn wake_pipe(&self) -> CallResult<(WakeRead, WakeWrite)> {
        take!(self, Call::WakePipe, WakePipe)?;
        Ok((WakeRead(self.next_fd()), WakeWrite(self.next_fd())))
    }

    fn wake(&self, end: &WakeWrite) -> CallResult<()> {
        let mut state = self.shared.lock();
        state.log.push(Call::Wake(end.0));
        assert!(!state.wake_closed, "scripted: wake after close_wake");
        if state.wake_hold == WakeHold::Armed {
            state.wake_hold = WakeHold::Holding;
            self.shared.changed.notify_all();
            let holding = |state: &mut State| state.wake_hold == WakeHold::Holding;
            state = (self.shared.changed.wait_while(state, holding))
                .unwrap_or_else(PoisonError::into_inner);
            assert!(!state.wake_closed, "scripted: closed during a held wake");
        }
        if state.fail_wake {
            return Err(Errno(libc::EBADF));
        }
        state.woken = true;
        self.shared.changed.notify_all();
        Ok(())
    }

    fn close_wake(&self, end: WakeWrite) -> CallResult<()> {
        let mut state = self.shared.lock();
        state.log.push(Call::CloseWake(end.0));
        state.wake_closed = true;
        self.shared.changed.notify_all();
        Ok(())
    }

    fn drain(&self, wake: &WakeRead) {
        let mut state = self.shared.lock();
        state.log.push(Call::Drain(wake.fd()));
        state.woken = false;
        self.shared.changed.notify_all();
    }

    fn now(&self) -> CaptureTime {
        CaptureTime::from_duration(self.shared.lock().clock)
    }

    fn node_index(&self, node: &Path) -> Option<u32> {
        let state = self.shared.lock();
        let mut indexes = state.indexes.iter();
        indexes.find(|(at, _)| at == node).map(|&(_, index)| index)
    }

    fn node_name(&self, node: &Path) -> Option<String> {
        let state = self.shared.lock();
        let mut names = state.names.iter();
        names
            .find(|(at, _)| at == node)
            .map(|(_, name)| name.clone())
    }
}
