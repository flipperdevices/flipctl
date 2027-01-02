//! Apps hosted in a compositor of their own.
//!
//! An app gets one headless output of its own in the host compositor, sized to
//! whatever it draws at, and nothing else: no DRM device, no framebuffer, no VT and
//! no input device of its own. It
//! draws as an ordinary Wayland client, we read its output with wlr-screencopy and
//! we drive it with a virtual keyboard. flipctl keeps the panel throughout, so
//! there is no handover to get wrong and no way for an app to reach HDMI.
//!
//! Why not the kernel's VT, which this replaces: fbcon paints only the globally
//! active console, whatever framebuffer a console is mapped to, and on a machine
//! with a desktop the active VT belongs to that desktop's session. Taking it makes
//! logind pause the session's devices, which blanks the desktop. Measured, on a
//! `@Desktop` build, with the television going black.

use std::ffi::CString;
use std::io;
use std::os::fd::{AsFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use wayland_client::backend::WaylandError;
use wayland_client::protocol::{wl_buffer, wl_output, wl_registry, wl_seat, wl_shm, wl_shm_pool};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, QueueHandle};
#[cfg(feature = "gpu")]
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1::{self, ZwpLinuxBufferParamsV1},
    zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::{self, ZwlrScreencopyFrameV1},
    zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};

use crate::app::Rotate;
use flipper_sys::wake::{wait, Bell};

/// How often a hosted app's own output refreshes, in Hz.
///
/// Just above the panel's own rate, deliberately. The panel commits in 15.9 ms, which
/// is 62.9 fps, so an app drawing at 60 was the limiter by a hair: measured with Doom,
/// 59.6 fps at 60 Hz against 62.0 at 63, where the panel becomes the limiter instead
/// and never waits for a frame. The cost is that the app draws about 5% more often and
/// a few of those frames are never shown, since each commit takes the newest one.
///
/// It is the app's pace rather than the panel's, so it also sets the floor under a
/// frame's age: at 63 Hz a frame can be 15.9 ms old when it reaches the panel, and
/// raising it further trades the app's work and ours for that latency rather than for
/// throughput.
///
/// `FLIPCTL_APP_HZ` overrides it, which is how those numbers were taken.
pub fn app_refresh() -> u32 {
    std::env::var("FLIPCTL_APP_HZ")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|hz| (1..=240).contains(hz))
        .unwrap_or(63)
}

/// How long an app's picture stays the same before the app counts as settled.
///
/// Long enough that a pause between two frames is not mistaken for it.
const SETTLED: Duration = Duration::from_millis(500);

/// How many captures in a row show the same picture before the GPU path waits for a
/// change instead of polling. More than an app drawing at a third of the output's rate
/// leaves between two of its frames, and few enough that a clock costs a handful of
/// captures a second.
#[cfg(feature = "gpu")]
const STILL: u64 = 3;

/// The keymap handed to the virtual keyboard, and so to the app.
///
/// Written out rather than compiled from xkeyboard-config, both to keep
/// libxkbcommon and its data files off the dependency list and because the device
/// has ten keys, not a hundred. Keycodes are evdev codes plus 8, which is what XKB
/// counts in; the protocol carries the evdev code and the compositor adds the
/// offset. One level, no modifiers: there is no shift key to hold.
pub(crate) const KEYMAP: &str = r#"xkb_keymap {
xkb_keycodes "flipctl" {
    minimum = 8;
    maximum = 255;
    <ESC>  =   9;
    <BKSP> =  22;
    <TAB>  =  23;
    <RTRN> =  36;
    <FK01> =  67;
    <FK02> =  68;
    <FK03> =  69;
    <FK04> =  70;
    <FK05> =  71;
    <AC01> =  38;
    <AB01> =  56;
    <AB02> =  54;
    <AB03> =  52;
    <AB04> =  53;
    <AB05> =  55;
    <UP>   = 111;
    <LEFT> = 113;
    <RGHT> = 114;
    <DOWN> = 116;
};
xkb_types "flipctl" {
    type "ONE_LEVEL" {
        modifiers = none;
        level_name[Level1] = "Any";
    };
};
xkb_compat "flipctl" {
    interpret Any + AnyOf(all) { action = NoAction(); };
};
xkb_symbols "flipctl" {
    key <ESC>  { [ Escape ] };
    key <BKSP> { [ BackSpace ] };
    key <TAB>  { [ Tab ] };
    key <RTRN> { [ Return ] };
    key <UP>   { [ Up ] };
    key <DOWN> { [ Down ] };
    key <LEFT> { [ Left ] };
    key <RGHT> { [ Right ] };
    key <FK01> { [ F1 ] };
    key <FK02> { [ F2 ] };
    key <FK03> { [ F3 ] };
    key <FK04> { [ F4 ] };
    key <FK05> { [ F5 ] };
    key <AC01> { [ a ] };
    key <AB01> { [ b ] };
    key <AB02> { [ c ] };
    key <AB03> { [ z ] };
    key <AB04> { [ x ] };
    key <AB05> { [ v ] };
};
};
"#;

/// An app running in the shared compositor, on an output of its own.
///
/// Frames are read on a thread of their own, not on the caller's. The two costs of
/// showing a hosted app are a readback from its compositor and a transfer to the
/// panel, measured at 14.6 ms and 20.7 ms, and they used to happen one after the
/// other for a total of 35 ms a frame. They contend for nothing: one waits on the
/// GPU, the other on a 20 MHz SPI bus. Read on a thread, the next frame arrives while
/// the last one is still going out, and the ceiling becomes the slower of the two
/// rather than their sum.
pub struct Session {
    /// The app itself. There is no compositor here to own: `sway::Host` has it, and
    /// this is a client of it.
    app: Child,
    keyboard: ZwpVirtualKeyboardV1,
    started: Instant,
    conn: Connection,
    frames: Arc<Frames>,
    reader: Option<std::thread::JoinHandle<()>>,
    /// The generation this session last handed out, so a caller can be told "nothing
    /// new" without comparing 36KB.
    seen: u64,
    /// What the reader was last told, so telling it again is free.
    streaming: bool,
}

/// The handover between the thread that reads frames and the loop that shows them.
///
/// Latest-wins rather than a queue: a frame nobody managed to show is worth nothing,
/// and holding it would only delay the one after it.
struct Frames {
    latest: Mutex<Option<(u64, Arc<Vec<u8>>)>>,
    want: Mutex<Want>,
    /// Rung when `want` or `stop` has changed, so the reader can wait for that and for
    /// the compositor at the same time.
    asked: Bell,
    /// Rung when a new frame has been published, so a caller can wait for one
    /// rather than asking on a timer, and for a key at the same time.
    ready: Bell,
    stop: AtomicBool,
    started: Instant,
    /// When the picture last changed, in milliseconds after `started`.
    ///
    /// A commit costs the panel a full SPI transfer for pixels nobody can tell apart, so
    /// a frame that has not changed is not published, and this says since when.
    changed: AtomicU64,
    /// How many captures in a row have been the same picture.
    still: AtomicU64,
}

impl Frames {
    fn stir(&self) {
        self.changed.store(self.started.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    fn settled(&self) -> bool {
        let changed = Duration::from_millis(self.changed.load(Ordering::Relaxed));
        self.started.elapsed().saturating_sub(changed) >= SETTLED
    }

    /// Whether the app is on the panel, and so its next change is worth waiting for.
    fn streaming(&self) -> bool {
        !self.stop.load(Ordering::Acquire) && self.want.lock().is_ok_and(|want| want.streaming)
    }
}

/// What the reader has been asked for. Continuous while an app is on the panel, one
/// frame at a time for a card, and nothing at all otherwise: a capture nobody is
/// waiting for is the cost we deliberately stopped paying.
#[derive(Default)]
struct Want {
    streaming: bool,
    once: bool,
}

/// One connection, and what it takes to read frames over it.
///
/// Shared by two callers with the same need and different reasons: a hosted app on
/// its own output, and the compositor flipctl is itself a client of, whose output is
/// whatever is in front. Both want "give me the current frame as grey8", and neither
/// wants to know how screencopy negotiates a buffer.
struct Grab {
    /// Which output this grab reads, by name. Under one compositor every app has an
    /// output of its own, so "the first one" is somebody else's app.
    want: Option<String>,
    conn: Connection,
    queue: EventQueue<State>,
    state: State,
    shm_global: wl_shm::WlShm,
    shm: Option<Shm>,
    /// What the app draws at, which is what the capture is.
    w: u32,
    h: u32,
    /// What the panel takes.
    dw: u32,
    dh: u32,
    /// Which edge of the panel is the app's own top.
    ///
    /// The capture arrives in the app's own frame, so a portrait app's frame is the
    /// panel's rectangle transposed, and only this says which way to turn it back.
    turn: Rotate,
    /// The two buffers screencopy copies into, and the request outstanding on each.
    #[cfg(feature = "gpu")]
    buffers: [Option<Copied>; 2],
    #[cfg(feature = "gpu")]
    pending: [Option<Pending>; 2],
}

/// A copy the compositor has been asked for, and whether it waits for a change.
#[cfg(feature = "gpu")]
struct Pending {
    frame: ZwlrScreencopyFrameV1,
    on_change: bool,
}

/// A `wl_buffer` over the dmabuf we allocated, and the size it was made for.
#[cfg(feature = "gpu")]
struct Copied {
    buffer: wl_buffer::WlBuffer,
    size: (u32, u32),
}

/// Shared memory the compositor copies a frame into.
///
/// Built to screencopy's own description rather than to what we would have
/// guessed: it names the format and stride it will write, and refuses a buffer
/// that disagrees. On this device it asks for XBGR8888, not the XRGB the panel
/// takes, which is why the conversion reads the channel order from here.
struct Shm {
    buffer: wl_buffer::WlBuffer,
    map: *mut u8,
    len: usize,
    format: wl_shm::Format,
    stride: u32,
}

// Safety: the mapping is created, used and unmapped by the `Shm` that owns it, and a
// `Grab` (which owns the `Shm`) is moved onto the reader thread and touched from
// nowhere else. Nothing here is shared between threads; it is handed over.
unsafe impl Send for Shm {}

impl Drop for Shm {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.map.cast(), self.len) };
    }
}

#[derive(Default)]
struct Capture {
    format: Option<wl_shm::Format>,
    stride: u32,
    width: u32,
    height: u32,
    ready: bool,
    failed: bool,
    described: bool,
}

struct State {
    /// Every output the compositor has, and its name once it says so. One app per
    /// output means capture has to ask for a particular one, and the only way to tell
    /// them apart is the name event, which arrives after the bind.
    outputs: Vec<(wl_output::WlOutput, Option<String>)>,
    output: Option<wl_output::WlOutput>,
    seat: Option<wl_seat::WlSeat>,
    shm: Option<wl_shm::WlShm>,
    screencopy: Option<ZwlrScreencopyManagerV1>,
    keyboards: Option<ZwpVirtualKeyboardManagerV1>,
    /// One per buffer, because a request is outstanding on each: a single set of flags
    /// would have the two frames answering for each other.
    capture: [Capture; 2],
    /// The factory for wrapping our dmabuf as a `wl_buffer`.
    #[cfg(feature = "gpu")]
    dmabuf: Option<ZwpLinuxDmabufV1>,
    /// What screencopy says a dmabuf copy needs: format and size.
    #[cfg(feature = "gpu")]
    offered: Option<(u32, u32, u32)>,
}

impl Grab {
    /// Read whatever the compositor has to say, waiting at most until `deadline`.
    ///
    /// Returns false when the wait ran out. `blocking_dispatch` cannot do this: it
    /// has no deadline, so a compositor with nothing to say blocks forever and the
    /// caller's timeout never gets a chance to fire.
    fn pump(&mut self, deadline: Instant) -> io::Result<bool> {
        self.conn.flush().map_err(io::Error::other)?;
        if let Some(guard) = self.conn.prepare_read() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(false);
            }
            let mut fd = libc::pollfd {
                fd: {
                    use std::os::fd::AsRawFd;
                    self.conn.as_fd().as_raw_fd()
                },
                events: libc::POLLIN,
                revents: 0,
            };
            let ms = left.as_millis().min(i32::MAX as u128) as i32;
            let n = unsafe { libc::poll(&mut fd, 1, ms) };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            if n == 0 {
                return Ok(false);
            }
            guard.read().map_err(io::Error::other)?;
        }
        self.queue.dispatch_pending(&mut self.state).map_err(io::Error::other)?;
        Ok(true)
    }

    /// Sleep until the compositor has something to say or `asked` is rung, however long
    /// that takes, and dispatch what it said.
    ///
    /// Used in the background too, when nothing is being captured. The compositor goes
    /// on talking to this connection all the same: every output is re-moded as apps
    /// come and go, and a copy left in flight completes. Left unread for minutes, those
    /// fill the socket, and the compositor drops a client it cannot write to. The app
    /// then loses its keys and its picture at once: it comes back to the front showing
    /// whatever it last drew, and nothing reaches it.
    fn listen(&mut self, asked: &Bell) -> io::Result<()> {
        use std::os::fd::AsRawFd;
        self.conn.flush().map_err(io::Error::other)?;
        if let Some(guard) = self.conn.prepare_read() {
            wait(&[self.conn.as_fd().as_raw_fd(), asked.fd()], None);
            match guard.read() {
                Ok(_) => {}
                // The bell rather than the compositor.
                Err(WaylandError::Io(e)) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(io::Error::other(e)),
            }
        }
        // Cleared before the caller looks at what was asked, so a ring that comes after
        // the look ends the next wait.
        asked.clear();
        self.queue.dispatch_pending(&mut self.state).map_err(io::Error::other)?;
        Ok(())
    }

    /// Wait for the copy in `slot`, giving up at `deadline`.
    fn wait_copied(&mut self, slot: usize, deadline: Instant) -> io::Result<bool> {
        while !self.state.capture[slot].ready {
            if !self.pump(deadline)? || self.state.capture[slot].failed {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Wait for the copy in `slot`, which the compositor holds back until the output
    /// changes, for as long as the app is on the panel.
    ///
    /// No deadline: an app that is not drawing wakes nobody here, neither this thread
    /// nor the compositor.
    fn wait_changed(&mut self, slot: usize, frames: &Frames) -> io::Result<bool> {
        while !self.state.capture[slot].ready {
            if self.state.capture[slot].failed || !frames.streaming() {
                return Ok(false);
            }
            self.listen(&frames.asked)?;
        }
        Ok(true)
    }

    /// Ask the compositor to copy the next frame into the buffer in `slot`.
    ///
    /// Returns without waiting: the point of two buffers is that the copy runs while
    /// the other frame is being converted and put on the panel. With `on_change` the
    /// compositor makes the copy only once something on the output has changed.
    #[cfg(feature = "gpu")]
    fn request_copy(
        &mut self,
        converter: &mut crate::gpu::Converter,
        slot: usize,
        timeout: Duration,
        on_change: bool,
    ) -> io::Result<bool> {
        let manager = self.state.screencopy.clone().unwrap();
        let output = self.chosen()?;
        let Some(dmabuf) = self.state.dmabuf.clone() else {
            return Err(io::Error::other("compositor has no linux-dmabuf"));
        };
        let qh = self.queue.handle();

        self.state.capture[slot] = Capture::default();
        self.state.offered = None;
        let frame = manager.capture_output(0, &output, &qh, slot);

        // The compositor says what a dmabuf copy needs before anything is allocated.
        let deadline = Instant::now() + timeout;
        while !self.state.capture[slot].described {
            if !self.pump(deadline)? || self.state.capture[slot].failed {
                frame.destroy();
                return Ok(false);
            }
        }
        let Some((fourcc, w, h)) = self.state.offered else {
            frame.destroy();
            return Err(io::Error::other("screencopy offered no dmabuf"));
        };

        // One buffer per slot for as long as the size holds: allocating is an export
        // and a round trip, and the size changes only when the app's output does.
        if self.buffers[slot].as_ref().is_none_or(|b| b.size != (w, h)) {
            // In the format screencopy named, because a buffer the compositor will not
            // take is a fatal protocol error rather than a refusal.
            let target = converter.allocate(slot, fourcc, w, h)?;
            let params = dmabuf.create_params(&qh, ());
            for (index, plane) in target.planes.iter().enumerate() {
                params.add(
                    plane.fd.as_fd(),
                    index as u32,
                    plane.offset,
                    plane.stride,
                    (target.modifier >> 32) as u32,
                    (target.modifier & 0xffff_ffff) as u32,
                );
            }
            let buffer = params.create_immed(
                w as i32,
                h as i32,
                target.fourcc,
                zwp_linux_buffer_params_v1::Flags::empty(),
                &qh,
                (),
            );
            params.destroy();
            self.buffers[slot] = Some(Copied { buffer, size: (w, h) });
        }
        let buffer = self.buffers[slot].as_ref().unwrap().buffer.clone();

        // Plain `copy` while the picture moves: `copy_with_damage` measured 30ms a frame
        // where a plain copy needs one repaint. Once it stands still, a plain copy is a
        // repaint for an identical frame, and waiting for damage costs nothing.
        if on_change {
            frame.copy_with_damage(&buffer);
        } else {
            frame.copy(&buffer);
        }
        self.pending[slot] = Some(Pending { frame, on_change });
        Ok(true)
    }

    /// Wait for the copy in `slot`, then convert it into `out`.
    ///
    /// `zwlr_screencopy` rather than the deprecated `zwlr_export_dmabuf`: the export
    /// protocol hands over the compositor's front buffer, which it goes on drawing
    /// into, so a converted frame can be from another moment. A copy into a buffer we
    /// own is finished when `ready` arrives. It costs a wait for the compositor's next
    /// repaint, which is what the second buffer is for.
    #[cfg(feature = "gpu")]
    fn collect_copy(
        &mut self,
        converter: &mut crate::gpu::Converter,
        slot: usize,
        timeout: Duration,
        frames: &Frames,
        out: &mut [u8],
    ) -> io::Result<bool> {
        let Some(Pending { frame, on_change }) = self.pending[slot].take() else {
            return Ok(false);
        };
        let copied = if on_change {
            self.wait_changed(slot, frames)
        } else {
            self.wait_copied(slot, Instant::now() + timeout)
        };
        frame.destroy();
        if !copied? {
            return Ok(false);
        }
        converter.convert_into(slot, false, out)?;
        Ok(true)
    }

    /// Capture the output as it stands, giving up at `timeout`, or with `on_change` as
    /// soon as it differs from the last such capture, for as long as the app is on the
    /// panel.
    fn capture(
        &mut self,
        timeout: Duration,
        on_change: Option<&Frames>,
        out: &mut [u8],
    ) -> io::Result<bool> {
        let manager = self.state.screencopy.clone().unwrap();
        let output = self.chosen()?;
        let qh = self.queue.handle();

        self.state.capture[0] = Capture::default();
        let frame = manager.capture_output(0, &output, &qh, 0usize);

        let deadline = Instant::now() + timeout;
        while !self.state.capture[0].described {
            if !self.pump(deadline)? || self.state.capture[0].failed {
                frame.destroy();
                return Ok(false);
            }
        }
        if !self.state.capture[0].described {
            frame.destroy();
            return Ok(false);
        }

        let format = match self.state.capture[0].format {
            Some(f) => f,
            None => {
                frame.destroy();
                return Err(io::Error::other("screencopy named no format"));
            }
        };
        let stride = self.state.capture[0].stride;
        let height = self.state.capture[0].height;
        let stale = self.shm.as_ref().is_none_or(|s| s.format != format || s.stride != stride);
        if stale {
            self.shm = Some(Shm::new(&self.shm_global, &qh, format, stride, height)?);
        }
        let buffer = self.shm.as_ref().unwrap().buffer.clone();

        let copied = match on_change {
            Some(frames) => {
                frame.copy_with_damage(&buffer);
                self.wait_changed(0, frames)
            }
            None => {
                frame.copy(&buffer);
                self.wait_copied(0, deadline)
            }
        };
        frame.destroy();
        if !copied? {
            return Ok(false);
        }

        self.panel_frame(out);
        Ok(true)
    }

    /// The output this grab was asked for, or the only one there is.
    ///
    /// Named outputs arrive asynchronously: the bind happens on the registry and the
    /// name follows as an event, so a grab created immediately after an output was
    /// added has to wait for it rather than assume it is there.
    fn chosen(&mut self) -> io::Result<wl_output::WlOutput> {
        let Some(want) = self.want.clone() else {
            return self
                .state
                .output
                .clone()
                .ok_or_else(|| io::Error::other("compositor has no output"));
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some((output, _)) =
                self.state.outputs.iter().find(|(_, name)| name.as_deref() == Some(want.as_str()))
            {
                return Ok(output.clone());
            }
            if Instant::now() > deadline {
                return Err(io::Error::other(format!("no output named {want}")));
            }
            self.pump(deadline)?;
        }
    }

    /// The capture, scaled to the panel and greyed, in one pass.
    ///
    /// Everything the panel needs and nothing it does not. The frame arrives 32-bit
    /// and at the app's own size; it used to be greyed at that size, scaled in a
    /// second pass, expanded back to 32-bit for the dumb buffer and reduced again by
    /// the driver. The luma is the kernel's own, so a frame we grey and a frame
    /// `drm_fb_xrgb8888_to_gray8` greys agree.
    fn panel_frame(&mut self, out: &mut [u8]) {
        let Some(shm) = self.shm.as_ref() else { return };
        let bgr = matches!(shm.format, wl_shm::Format::Xrgb8888 | wl_shm::Format::Argb8888);
        let src = unsafe { std::slice::from_raw_parts(shm.map, shm.len) };
        // A portrait app's frame is the panel's rectangle the other way up: the same
        // pixels, turned. Fitting it would letterbox a 144-wide page onto a 256-wide
        // panel and scale the text down with it, so a frame that is exactly the panel
        // transposed is rotated instead and nothing is resampled.
        if self.turn != Rotate::None && self.w == self.dh && self.h == self.dw {
            flipper_gfx::scale::turn_from_xrgb(
                src,
                shm.stride,
                bgr,
                self.w,
                self.h,
                flipper_gfx::pixel::from_bytes_mut(out),
                self.turn == Rotate::Left,
            );
            return;
        }
        // Letterbox bars are the caller's black, not the last frame's edges.
        out.fill(0);
        // A turned app that names a size of its own is not the panel transposed, so it
        // comes through the fit - and the fit has to turn it, or the picture stands
        // upright inside a frame whose keys and status strip are already turned.
        let turn = fit_turn(self.turn);
        flipper_gfx::scale::fit_from_xrgb(
            src,
            shm.stride,
            bgr,
            self.w,
            self.h,
            flipper_gfx::pixel::from_bytes_mut(out),
            self.dw,
            self.dh,
            turn,
        );
    }
}

impl Session {
    /// Start `command` as a client of the host, capturing the output it was given.
    ///
    /// The app is an ordinary Wayland client: it connects to sway's socket, is placed on
    /// the workspace pinned to its own output, and draws at whatever rate that output
    /// runs. flipctl reads that output and nothing else, which is what keeps one app's
    /// frames out of another's card.
    ///
    /// `SWAYSOCK` is withheld deliberately. An app that could talk to the compositor's
    /// IPC could move itself between outputs, focus another app's workspace or read the
    /// tree, and none of that is an app's business.
    ///
    /// `w` by `h` is what the app draws at, and `turn` is which edge of the panel that
    /// frame's top is. A portrait app draws 144 by 256 with `turn` set, so its output is
    /// shaped to its own page and the capture is turned on the way to the panel; a
    /// landscape one passes `Rotate::None` and the two sizes agree.
    #[allow(clippy::too_many_arguments)]
    pub fn attach(
        host_dir: &Path,
        display: &str,
        output: &str,
        command: &str,
        dir_of_app: &Path,
        w: u32,
        h: u32,
        env: &[String],
        audio: bool,
        turn: Rotate,
    ) -> io::Result<Self> {
        let socket = host_dir.join(display);
        let stream = UnixStream::connect(&socket)?;
        let conn = Connection::from_socket(stream).map_err(io::Error::other)?;
        let (globals, mut queue) = wayland_client::globals::registry_queue_init::<State>(&conn)
            .map_err(io::Error::other)?;
        let qh = queue.handle();

        let mut state = State {
            outputs: Vec::new(),
            output: None,
            seat: None,
            shm: None,
            screencopy: None,
            keyboards: None,
            capture: [Capture::default(), Capture::default()],
            #[cfg(feature = "gpu")]
            dmabuf: None,
            #[cfg(feature = "gpu")]
            offered: None,
        };
        for g in globals.contents().clone_list() {
            match g.interface.as_str() {
                "wl_output" => {
                    let bound: wl_output::WlOutput =
                        globals.registry().bind(g.name, 4.min(g.version), &qh, ());
                    state.outputs.push((bound.clone(), None));
                    if state.output.is_none() {
                        state.output = Some(bound);
                    }
                }
                "wl_seat" => {
                    state.seat = Some(globals.registry().bind(g.name, 1.min(g.version), &qh, ()))
                }
                "wl_shm" => {
                    state.shm = Some(globals.registry().bind(g.name, 1.min(g.version), &qh, ()))
                }
                "zwlr_screencopy_manager_v1" => {
                    state.screencopy =
                        Some(globals.registry().bind(g.name, 3.min(g.version), &qh, ()))
                }
                #[cfg(feature = "gpu")]
                "zwp_linux_dmabuf_v1" if g.version >= 3 => {
                    state.dmabuf = Some(globals.registry().bind(g.name, 3.min(g.version), &qh, ()))
                }
                "zwp_virtual_keyboard_manager_v1" => {
                    state.keyboards =
                        Some(globals.registry().bind(g.name, 1.min(g.version), &qh, ()))
                }
                _ => {}
            }
        }

        let missing = |what: &str| io::Error::other(format!("compositor has no {what}"));
        let seat = state.seat.clone().ok_or_else(|| missing("wl_seat"))?;
        let manager = state.keyboards.clone().ok_or_else(|| missing("virtual keyboard"))?;
        let shm_global = state.shm.clone().ok_or_else(|| missing("wl_shm"))?;
        state.screencopy.clone().ok_or_else(|| missing("screencopy"))?;

        // One virtual keyboard per app, all on the compositor's single seat. Which app
        // receives a press is decided by focus rather than by which keyboard sent it,
        // so this is bookkeeping rather than routing.
        let keyboard = manager.create_virtual_keyboard(&seat, &qh, ());
        let keymap = memfd("flipctl-keymap", KEYMAP.as_bytes())?;
        keyboard.keymap(1, keymap.as_fd(), KEYMAP.len() as u32);

        conn.roundtrip().map_err(io::Error::other)?;
        queue.roundtrip(&mut state).map_err(io::Error::other)?;

        // `exec` where the command allows it, so the shell is replaced by the program
        // rather than waiting on it. Two things depend on that: the pid we hold is the
        // one that owns the window, which is what lets the compositor be told where to
        // put it, and a signal reaches the program rather than its shell.
        let line = if command.contains([';', '&', '|']) {
            command.to_string()
        } else {
            format!("exec {command}")
        };
        let mut cmd = Command::new("/bin/sh");
        cmd.arg("-c")
            .arg(&line)
            .current_dir(dir_of_app)
            .env("XDG_RUNTIME_DIR", host_dir)
            .env("WAYLAND_DISPLAY", display)
            .env("QT_QPA_PLATFORM", "wayland")
            .env("QT_WAYLAND_DISABLE_WINDOWDECORATION", "1")
            .env("SDL_VIDEODRIVER", "wayland")
            .env("SDL_VIDEO_WAYLAND_ALLOW_LIBDECOR", "0")
            .env("GDK_BACKEND", "wayland")
            .env("CLUTTER_BACKEND", "wayland")
            // Hosted, as opposed to started from a desktop: a bundle's AppRun runs
            // its program when this is set and hands the file to flipctl when not.
            .env("FLIPCTL_HOSTED", "1")
            // The runtime dir above is the app's own, so flipctl's socket is named here
            .env("FLIPCTL_SOCKET", flipper_sys::rundir::socket_path())
            .env_remove("SWAYSOCK")
            .env_remove("WAYLAND_SOCKET")
            .stdin(Stdio::null());
        if audio {
            sound(host_dir, &mut cmd);
        }
        for pair in env {
            if let Some((name, value)) = pair.split_once('=') {
                cmd.env(name, value);
            }
        }
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        unsafe {
            use std::os::unix::process::CommandExt;
            cmd.pre_exec(|| {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let app = cmd.spawn()?;

        let grab = Grab {
            want: Some(output.to_string()),
            conn: conn.clone(),
            queue,
            state,
            shm_global,
            shm: None,
            w,
            h,
            dw: u32::from(flipper_gfx::PANEL_W),
            dh: u32::from(flipper_gfx::PANEL_H),
            turn,
            #[cfg(feature = "gpu")]
            buffers: [None, None],
            #[cfg(feature = "gpu")]
            pending: [None, None],
        };

        let frames = Arc::new(Frames {
            latest: Mutex::new(None),
            want: Mutex::new(Want::default()),
            asked: Bell::new()?,
            ready: Bell::new()?,
            stop: AtomicBool::new(false),
            started: Instant::now(),
            changed: AtomicU64::new(0),
            still: AtomicU64::new(0),
        });
        let reader = std::thread::Builder::new().name("flipctl-capture".into()).spawn({
            let frames = frames.clone();
            move || read_frames(grab, frames)
        })?;

        Ok(Self {
            app,
            keyboard,
            started: Instant::now(),
            conn,
            frames,
            reader: Some(reader),
            seen: 0,
            streaming: false,
        })
    }

    /// True while the app is still running.
    pub fn alive(&mut self) -> bool {
        matches!(self.app.try_wait(), Ok(None))
    }

    /// Say that something is about to change, whatever the last few frames looked
    /// like.
    ///
    /// A key going to the app is the clearest case: the redraw it causes is the frame
    /// the user is waiting for, so the app has to be quick again before it draws rather
    /// than a tenth of a second afterwards.
    pub fn stir(&self) {
        self.frames.stir();
    }

    /// Whether the picture has been the same for a while.
    ///
    /// False while the app is animating. True says the app's output can be slowed down:
    /// one that goes on repainting the same pixels at 63Hz costs a repaint and a copy
    /// sixty times a second for nothing.
    pub fn settled(&self) -> bool {
        self.frames.settled()
    }

    /// The process this session started, which is also the one that owns the window:
    /// the command is `exec`ed, so no shell sits between them. It is how the
    /// compositor is told which window belongs to which app.
    pub fn pid(&self) -> u32 {
        self.app.id()
    }

    /// Press or release one key, by evdev code.
    pub fn key(&mut self, code: u32, down: bool) {
        let ms = self.started.elapsed().as_millis() as u32;
        self.keyboard.key(ms, code, u32::from(down));
        let _ = self.conn.flush();
    }

    /// Read frames continuously, or stop. Set for the app on the panel and cleared
    /// when it leaves, so a backgrounded app costs nothing.
    pub fn stream(&mut self, on: bool) {
        if self.streaming == on {
            return;
        }
        self.streaming = on;
        if let Ok(mut want) = self.frames.want.lock() {
            want.streaming = on;
        }
        self.frames.asked.ring();
    }

    /// Ask for one frame, whether the app has drawn or not. For a card.
    pub fn snap(&self) {
        if let Ok(mut want) = self.frames.want.lock() {
            want.once = true;
        }
        self.frames.asked.ring();
    }

    /// Wait until there is a frame this session has not handed out, up to `timeout`,
    /// or until one of `also` can be read: the keys, so a press reaches the app
    /// without waiting out a still one.
    ///
    /// Does not take it: the caller waits here and reads it on its next turn, so the
    /// frame is committed by the one piece of code that knows how. The alternative is
    /// asking on a timer, which is what the loop used to do: a fixed sleep meant a
    /// frame could sit for that long before reaching the panel, and an app drawing
    /// nothing woke the loop anyway.
    pub fn wait_ready(&self, timeout: Duration, also: &[RawFd]) -> bool {
        if self.unseen() {
            return true;
        }
        let mut fds = vec![self.frames.ready.fd()];
        fds.extend_from_slice(also);
        wait(&fds, Some(timeout));
        // Cleared after the wait, not before: a frame published in between is
        // still found by the check below, and the next one rings again.
        self.frames.ready.clear();
        self.unseen()
    }

    /// Whether the newest frame is one this session has not handed out.
    fn unseen(&self) -> bool {
        self.frames
            .latest
            .lock()
            .is_ok_and(|held| held.as_ref().is_some_and(|(gen, _)| *gen != self.seen))
    }

    /// The newest frame, if it is one this session has not handed out before.
    pub fn fresh(&mut self) -> Option<Arc<Vec<u8>>> {
        let (gen, frame) = self.frames.latest.lock().ok()?.clone()?;
        if gen == self.seen {
            return None;
        }
        self.seen = gen;
        Some(frame)
    }

    /// The newest frame, new or not. For the moment an app comes to the front, where
    /// what matters is that something is shown rather than that it has changed.
    pub fn latest(&mut self) -> Option<Arc<Vec<u8>>> {
        let (gen, frame) = self.frames.latest.lock().ok()?.clone()?;
        self.seen = gen;
        Some(frame)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The reader first, or it would go on reading from a compositor being killed.
        self.frames.stop.store(true, Ordering::Release);
        self.frames.asked.ring();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
        // The group next, because the command is a shell and the program is its child:
        // signalling only what we spawned leaves a game running with no window. The
        // runtime directory is the host's and outlives every app in it.
        crate::app::stop_group(self.app.id());
        let _ = self.app.kill();
        let _ = self.app.wait();
        // However it ended, the app may have drawn on the LEDs, and they are ours again.
        flipper_sys::net_leds::repaint();
    }
}

impl Shm {
    fn new(
        shm: &wl_shm::WlShm,
        qh: &QueueHandle<State>,
        format: wl_shm::Format,
        stride: u32,
        height: u32,
    ) -> io::Result<Self> {
        let len = (stride * height) as usize;
        let fd = memfd("flipctl-frame", &vec![0u8; len])?;
        let pool = shm.create_pool(fd.as_fd(), len as i32, qh, ());
        let buffer = pool.create_buffer(
            0,
            (stride / 4) as i32,
            height as i32,
            stride as i32,
            format,
            qh,
            (),
        );
        pool.destroy();
        let map = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd.as_raw_fd_compat(),
                0,
            )
        };
        if map == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { buffer, map: map.cast(), len, format, stride })
    }
}

trait RawFdCompat {
    fn as_raw_fd_compat(&self) -> i32;
}
impl RawFdCompat for OwnedFd {
    fn as_raw_fd_compat(&self) -> i32 {
        use std::os::fd::AsRawFd;
        self.as_raw_fd()
    }
}

/// Read frames for one app until its session goes away.
///
/// Waits rather than polls: with nothing wanted, or an app that is not drawing, the
/// thread sleeps until the compositor speaks or `asked` is rung. So a still app costs
/// nothing and one that draws costs a readback.
fn read_frames(mut grab: Grab, frames: Arc<Frames>) {
    let mut generation = 0u64;
    // Whether this app has ever put anything on its output, which decides whether a
    // blank frame is worth publishing.
    let mut drew_yet = false;
    // Whether the newest picture may have been missed: at the start, and after a copy
    // that was given up. The compositor counts a change as reported once it has made the
    // copy, collected or not, so the next one takes the output as it stands.
    let mut behind = true;
    // How many of those leading blank frames were dropped, reported once with the
    // first real one rather than a line each: it is eight or so per launch, and the
    // count is the whole of what they said.
    let mut held_back = 0u32;
    // Which of the two buffers the outstanding request belongs to.
    #[cfg(feature = "gpu")]
    let mut slot = 0usize;
    // Built here rather than handed over: an EGL context is current on the thread that
    // created it, and this is the thread that will use it.
    // FLIPCTL_NO_GPU takes the CPU pass instead, which is how "is it the GPU path or
    // the capture" gets answered in one binary.
    #[cfg(feature = "gpu")]
    let mut gpu = if std::env::var_os("FLIPCTL_NO_GPU").is_some() {
        eprintln!("wl: GPU conversion disabled, reading on the CPU");
        None
    } else if grab.turn != Rotate::None {
        // A turned app's frame needs a rotation, and the shader converts and fits but
        // does not rotate: it would letterbox a 144-wide page across a 256-wide panel.
        // The CPU pass turns as it greys, and a frame that needs no scaling pays almost
        // nothing for it, so this is the right side of the trade rather than a
        // shortfall.
        eprintln!("wl: portrait app, reading on the CPU to turn its frames");
        None
    } else {
        match crate::gpu::Converter::new(
            u32::from(flipper_gfx::PANEL_W),
            u32::from(flipper_gfx::PANEL_H),
        ) {
            Ok(c) => {
                eprintln!("wl: frames converted on the GPU");
                Some(c)
            }
            Err(e) => {
                eprintln!("wl: no GPU conversion ({e}), reading on the CPU");
                None
            }
        }
    };
    // One request in flight before the first collection, or there would be nothing to
    // collect and every frame would pay the compositor's wait in full.
    #[cfg(feature = "gpu")]
    if let Some(converter) = gpu.as_mut() {
        if let Err(e) = grab.request_copy(converter, slot, Duration::from_millis(120), false) {
            eprintln!("wl: GPU capture unusable ({e}), reading on the CPU");
            gpu = None;
        }
    }

    loop {
        if frames.stop.load(Ordering::Acquire) {
            return;
        }
        // Nothing wanted: sleep, but keep reading the connection while asleep (see
        // `Grab::listen`), or a long stay in the background costs the app its link.
        let streaming = loop {
            {
                let Ok(mut want) = frames.want.lock() else {
                    return;
                };
                if want.streaming || want.once || frames.stop.load(Ordering::Acquire) {
                    want.once = false;
                    break want.streaming;
                }
            }
            if let Err(e) = grab.listen(&frames.asked) {
                eprintln!("wl: capture stopped while in the background: {e}");
                return;
            }
        };
        if frames.stop.load(Ordering::Acquire) {
            return;
        }
        // Streaming waits for the app to draw; a one-off takes what is there, because
        // a card wants a picture rather than a change. The CPU path waits for every
        // frame, since it cannot afford one it does not need; the GPU path polls while
        // the picture moves and waits once it stands still.
        //
        // How long a copy is worth waiting for depends on who asked. The compositor
        // fulfils one when the output next renders, and an output renders when its app
        // draws: the app in front is drawing constantly and a stall there costs a frame
        // at 63Hz, but a card belongs to an app in the background that redraws when it
        // feels like it. Waiting the front rate for that is how the deck came to show
        // one new picture in eleven seconds: the request was abandoned and the frame
        // that arrived a moment later was collected by nobody.
        let deadline =
            if streaming { Duration::from_millis(120) } else { Duration::from_millis(1200) };
        // A screen that has finished drawing never damages its surface again, so a
        // change is waited for only once the picture as it stands has been taken. That
        // is every still screen: a launcher's facts page, a settings list, anything
        // that draws once and waits for a key.
        let on_change = (streaming && !behind).then_some(&*frames);
        let mut next =
            vec![0u8; usize::from(flipper_gfx::PANEL_W) * usize::from(flipper_gfx::PANEL_H)];
        #[cfg(feature = "gpu")]
        let taken = match gpu.as_mut() {
            Some(converter) => {
                // Collect the copy that was asked for last time round, then ask for the
                // next one straight away, so the compositor's copy overlaps the
                // conversion and the panel commit rather than following them.
                let ready = grab.collect_copy(converter, slot, deadline, &frames, &mut next);
                let outcome = match ready {
                    Ok(got) => {
                        slot = 1 - slot;
                        let on_change = got
                            && frames.still.load(Ordering::Relaxed) >= STILL
                            && frames.streaming();
                        match grab.request_copy(converter, slot, deadline, on_change) {
                            Ok(_) => Ok(got),
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(e),
                };
                match outcome {
                    Ok(got) => Ok(got),
                    Err(e) => {
                        // Said once: a capture that cannot work will not start working,
                        // and the CPU path shows the app meanwhile.
                        eprintln!("wl: GPU capture unusable ({e}), reading on the CPU");
                        gpu = None;
                        grab.capture(deadline, None, &mut next)
                    }
                }
            }
            None => grab.capture(deadline, on_change, &mut next),
        };
        #[cfg(not(feature = "gpu"))]
        let taken = grab.capture(deadline, on_change, &mut next);
        behind = !matches!(taken, Ok(true));

        match taken {
            Ok(true) => {
                // The compositor's output is black until the app has drawn into it,
                // and mapping the window is itself damage, so the first copy of a
                // just-started app can be the empty output rather than its screen.
                // Publishing that puts a black panel in front of the person for as
                // long as the app takes to start. Leading blank frames are dropped
                // until the app has drawn once; after that anything goes out, because
                // an app is allowed to draw black.
                if !drew_yet {
                    let lit = next.iter().filter(|b| **b != 0).count();
                    if lit == 0 {
                        held_back += 1;
                        frames.still.fetch_add(1, Ordering::Relaxed);
                        continue;
                    }
                    eprintln!("wl: first frame has {lit} lit bytes, {held_back} blank held back");
                    drew_yet = true;
                }
                // Is there a picture in it at all? Counted only when asked for, since
                // it is a pass over the frame: FLIPCTL_FRAMELOG=1.
                if std::env::var_os("FLIPCTL_FRAMELOG").is_some() && generation % 10 == 1 {
                    let lit = next.iter().filter(|b| **b != 0).count();
                    eprintln!(
                        "frame          {generation}: {lit} of {} bytes are not black",
                        next.len()
                    );
                }
                let mut published = true;
                if let Ok(mut latest) = frames.latest.lock() {
                    // The comparison is a 36KB memcmp, which is nothing beside the
                    // conversion that produced the frame and the transfer it saves.
                    let same = latest.as_ref().is_some_and(|(_, held)| ***held == next);
                    if same {
                        published = false;
                    } else {
                        generation += 1;
                        *latest = Some((generation, Arc::new(std::mem::take(&mut next))));
                    }
                }
                if published {
                    frames.stir();
                    frames.still.store(0, Ordering::Relaxed);
                    frames.ready.ring();
                } else {
                    frames.still.fetch_add(1, Ordering::Relaxed);
                }
            }
            Ok(false) => {}
            Err(e) => {
                eprintln!("wl: capture stopped: {e}");
                return;
            }
        }
    }
}

/// The panel's own speaker, by name.
///
/// Named rather than numbered: card numbers move between kernels, and this one is
/// derived from the platform device instead. The desktop usually has HDMI or
/// DisplayPort as its default sink, so an app that followed the default would play out
/// of the television while the panel is what the user is looking at; pinning also means
/// unplugging a display cannot silence the panel's apps.
///
/// `FLIPCTL_AUDIO_SINK` overrides it, for a machine whose speaker is something else.
fn speaker() -> String {
    std::env::var("FLIPCTL_AUDIO_SINK")
        .unwrap_or_else(|_| "alsa_output.platform-sound.HiFi__Speaker__sink".into())
}

/// Let one app reach the sound server, playing on the panel's speaker.
///
/// The sockets are linked into the app's private runtime directory rather than handed
/// over as paths, so anything that looks where the convention says to look finds them:
/// PipeWire's own clients, PulseAudio's, and ALSA's through the plugin that ships here.
/// Both pins are set because they answer to different clients: `PIPEWIRE_NODE` steers
/// native and ALSA-bridged ones, `PULSE_SINK` the PulseAudio ones.
///
/// No device access is involved. Sound travels over a socket, so nothing can take the
/// codec for itself.
fn sound(dir: &Path, cmd: &mut Command) {
    let real = runtime_dir();
    let pipewire = real.join("pipewire-0");
    if pipewire.exists() {
        let _ = std::os::unix::fs::symlink(&pipewire, dir.join("pipewire-0"));
    }
    // libpulse refuses a pulse directory that is a symlink, so it gets a real one
    // with only the socket linked in it.
    let pulse = real.join("pulse/native");
    if pulse.exists() {
        use std::os::unix::fs::DirBuilderExt;
        let own = dir.join("pulse");
        if std::fs::DirBuilder::new().mode(0o700).create(&own).is_ok() {
            let _ = std::os::unix::fs::symlink(&pulse, own.join("native"));
        }
    }
    let sink = speaker();
    cmd.env("PIPEWIRE_NODE", &sink);
    cmd.env("PULSE_SINK", &sink);
}

/// A sealed anonymous file holding `bytes`, for handing to the compositor.
pub(crate) fn memfd(name: &str, bytes: &[u8]) -> io::Result<OwnedFd> {
    let cname = CString::new(name).map_err(io::Error::other)?;
    let raw = unsafe { libc::memfd_create(cname.as_ptr(), 0) };
    if raw < 0 {
        return Err(io::Error::last_os_error());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    if unsafe { libc::ftruncate(raw, bytes.len() as libc::off_t) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut written = 0;
    while written < bytes.len() {
        let n = unsafe {
            libc::pwrite(
                raw,
                bytes[written..].as_ptr().cast(),
                bytes.len() - written,
                written as libc::off_t,
            )
        };
        if n <= 0 {
            return Err(io::Error::last_os_error());
        }
        written += n as usize;
    }
    Ok(fd)
}

use flipper_sys::rundir::runtime_dir;

/// An empty 0700 directory under the user's runtime dir, for one app's socket.
pub(crate) fn private_runtime_dir() -> io::Result<PathBuf> {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = runtime_dir().join(format!("flipctl-app-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(dir)
}

impl Dispatch<ZwlrScreencopyFrameV1, usize> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        slot: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer { format, width, height, stride } => {
                state.capture[(*slot).min(1)].format = format.into_result().ok();
                state.capture[(*slot).min(1)].width = width;
                state.capture[(*slot).min(1)].height = height;
                state.capture[(*slot).min(1)].stride = stride;
            }
            #[cfg(feature = "gpu")]
            zwlr_screencopy_frame_v1::Event::LinuxDmabuf { format, width, height } => {
                state.offered = Some((format, width, height));
            }
            zwlr_screencopy_frame_v1::Event::BufferDone => {
                state.capture[(*slot).min(1)].described = true
            }
            zwlr_screencopy_frame_v1::Event::Ready { .. } => {
                state.capture[(*slot).min(1)].ready = true
            }
            zwlr_screencopy_frame_v1::Event::Failed => state.capture[(*slot).min(1)].failed = true,
            _ => {}
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, wayland_client::globals::GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &wayland_client::globals::GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

/// Which way the fit should turn a capture, if at all.
///
/// Separate from the caller so a test can ask it without a compositor: the branch it
/// guards is the one where a turned app names a size of its own, which a headless test
/// cannot otherwise reach.
fn fit_turn(turn: Rotate) -> Option<bool> {
    match turn {
        Rotate::None => None,
        Rotate::Left => Some(true),
        Rotate::Right => Some(false),
    }
}

#[cfg(test)]
mod tests {
    use super::fit_turn;
    use crate::Rotate;

    /// The fit has to turn when the app asked for a turn.
    ///
    /// This is the branch a turned app with its own `size` takes: it is not the panel
    /// transposed, so it is fitted rather than turned whole - and a fit that ignored the
    /// turn left the picture upright inside a turned frame, which is what shipped.
    #[test]
    fn a_turned_capture_is_fitted_the_way_it_is_read() {
        assert_eq!(fit_turn(Rotate::None), None, "a landscape fit turns nothing");
        assert_eq!(fit_turn(Rotate::Left), Some(true), "left turns one way");
        assert_eq!(fit_turn(Rotate::Right), Some(false), "right turns the other");
        assert_ne!(
            fit_turn(Rotate::Left),
            fit_turn(Rotate::Right),
            "the two turns are mirror images, not the same one"
        );
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            if let Some(slot) = state.outputs.iter_mut().find(|(o, _)| o == output) {
                slot.1 = Some(name);
            }
        }
    }
}
delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: ignore wl_shm::WlShm);
delegate_noop!(State: ignore wl_shm_pool::WlShmPool);
delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: ignore ZwlrScreencopyManagerV1);
delegate_noop!(State: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ignore ZwpVirtualKeyboardV1);
#[cfg(feature = "gpu")]
delegate_noop!(State: ignore ZwpLinuxDmabufV1);
#[cfg(feature = "gpu")]
delegate_noop!(State: ignore ZwpLinuxBufferParamsV1);
