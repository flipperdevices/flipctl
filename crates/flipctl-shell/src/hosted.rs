//! An app hosted through the compositor: starting it, its size and its status strip.

/// An app running as a client of the host compositor.
///
/// One headless output and workspace of its own in the shared sway, sized to whatever
/// the app draws at. flipctl reads that output with screencopy, fits the frames to the
/// panel and commits them itself, so the panel never changes hands and there is no
/// handover to get wrong. The app gets no DRM device, no framebuffer, no VT and no
/// input device, which is stronger isolation than the console kind could offer, and is
/// why it has no way to reach HDMI.
#[cfg(feature = "wayland")]
pub(crate) struct WlApp {
    pub(crate) name: String,
    pub(crate) session: flipper_ui::wl::Session,
    /// Which output shows it and which workspace holds it.
    pub(crate) place: flipper_ui::sway::Placement,
    /// Whether the compositor has been told which window is this app's.
    ///
    /// Not true at launch: the window does not exist yet. Asked for until it takes,
    /// which is how an app ends up on its own output rather than wherever focus
    /// happened to be when it finished starting.
    pub(crate) placed: bool,
    /// What it draws at, so its output can be re-moded without asking it again.
    pub(crate) size: (u32, u32),
    /// Whether flipctl paints its status bar over this app's frames.
    pub(crate) status: bool,
    /// Which edge is the app's own top, so the bar goes there rather than on ours.
    pub(crate) rotate: flipper_ui::Rotate,
    /// Whether Back goes to the app, which asks for the background itself.
    pub(crate) takes_back: bool,
}

/// Where flipctl goes when the app in front goes to the background.
#[cfg(feature = "wayland")]
#[derive(Clone, Copy)]
pub(crate) enum Away {
    /// Back on the app's first step: the screen it was started from.
    Back,
    /// AppSwitch: the deck, over the screen it was started from.
    Deck,
    /// An Esc the app left: the home screen.
    Home,
}

#[cfg(feature = "wayland")]
impl WlApp {
    /// Whether `pid` is this app: the process started for it, or one under it, since
    /// the program is a grandchild of that one in a bundle.
    pub(crate) fn owns(&self, pid: u32) -> bool {
        let started = self.session.pid();
        pid == started || flipper_ui::app::ancestors(pid).contains(&started)
    }
}

/// The arguments saved for `name`'s next start, taken so they go to that start only.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
pub(crate) fn take_args(saved: &mut Option<(String, Vec<String>)>, name: &str) -> Vec<String> {
    match saved.take() {
        Some((for_name, args)) if for_name == name => args,
        other => {
            *saved = other;
            Vec::new()
        }
    }
}

/// The Browser app's bundle, by its file name, which is what the catalogue names it.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
pub(crate) const BROWSER_BUNDLE: &str = "browser-aarch64.fap.AppImage";

/// Launch a Wayland app in its own compositor, or name the one already running.
/// `args` go to the app itself, after the bundle.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
pub(crate) fn start_hosted(
    entry: &flipper_ui::app::AppEntry,
    apps: &[flipper_ui::app::AppEntry],
    host: &mut Option<flipper_ui::sway::Host>,
    running: &mut Vec<WlApp>,
    args: &[String],
) -> Option<String> {
    // Only ever one copy. A second instance would draw on a second output that nothing
    // reads, so the app would look started and stay invisible.
    if running.iter().any(|a| a.name == entry.name) {
        eprintln!("app            front is {} (already running)", entry.name);
        return Some(entry.name.clone());
    }
    // The runtime's bundle, which begin_app! has already insisted on: this is the
    // launch, so a list that changed since then is the only way it can be missing.
    let via = match flipper_ui::app::launcher_for(apps, entry) {
        Ok(via) => via,
        Err(e) => {
            eprintln!("app            {} {e}", entry.name);
            return None;
        }
    };
    // Somewhere writable to run in: the bundle itself is a read-only image.
    let work = entry.work_dir();
    if let Err(e) = std::fs::create_dir_all(&work) {
        eprintln!("app            {}: cannot make {}: {e}", entry.name, work.display());
        return None;
    }

    // The compositor starts with the first app rather than with flipctl: a device that
    // never hosts anything should not be paying for one.
    if host.is_none() {
        match flipper_ui::sway::Host::start() {
            Ok(started) => {
                eprintln!("host           compositor up for hosted apps");
                *host = Some(started);
            }
            Err(e) => {
                eprintln!("host           no compositor ({e}); {} cannot run", entry.name);
                return None;
            }
        }
    }
    let host = host.as_mut()?;

    // Its own size if it insists on one, the panel's otherwise. Doom renders 320x200
    // and cannot be told otherwise, and here it simply gets an output that shape. A
    // portrait app asks for the panel transposed, which is what makes its page fill the
    // frame: the capture is turned on the way to the glass, so 144 by 256 becomes 256
    // by 144 with nothing resampled.
    let (w, h) = app_size(entry);
    let place = match host.place(w, h) {
        Ok(place) => place,
        Err(e) => {
            eprintln!("app            no output for {}: {e}", entry.name);
            return None;
        }
    };
    let (dir, display) = host.display();
    let (dir, display) = (dir.to_path_buf(), display.to_string());

    // The manifest's own environment last, so it can override what the launch adds.
    let mut env = flipper_ui::bundle::launch_env();
    env.extend(entry.env.iter().cloned());
    match flipper_ui::wl::Session::attach(
        &dir,
        &display,
        &place.output,
        &entry.launch_line(via, args),
        &work,
        w,
        h,
        &env,
        entry.audio,
        entry.rotate,
    ) {
        Ok(session) => {
            eprintln!(
                "app            {} started on {} at {w}x{h}{}",
                entry.name,
                place.output,
                if entry.audio { ", with sound" } else { "" }
            );
            running.push(WlApp {
                name: entry.name.clone(),
                session,
                place,
                placed: false,
                size: (w, h),
                status: entry.status,
                rotate: entry.rotate,
                takes_back: entry.takes_back(via),
            });
            Some(entry.name.clone())
        }
        Err(e) => {
            eprintln!("app            {} did not start: {e}", entry.name);
            host.release(place, w, h);
            None
        }
    }
}

/// The size a hosted app draws at, and what its output is made.
///
/// The panel's own shape unless the app asks for one. A portrait app asks for nothing
/// and gets the panel transposed: its page is 144 across and 256 down, read with the
/// device turned, so the output is that shape and the capture is turned onto the glass.
/// An app that names a size gets exactly that, rotation or not -- it has said what it
/// draws and is taken at its word.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
pub(crate) fn app_size(entry: &flipper_ui::app::AppEntry) -> (u32, u32) {
    let (pw, ph) = (u32::from(flipper_ui::PANEL_W), u32::from(flipper_ui::PANEL_H));
    entry.size.unwrap_or(match entry.rotate {
        flipper_ui::Rotate::None => (pw, ph),
        _ => (ph, pw),
    })
}

/// Where the portrait bar sits in flipctl's own scene, in panel coordinates.
///
/// `Root` parks a `PortraitBar` in its bottom-left corner when `portrait_strip` is set, and
/// this is that corner. The two numbers are a contract with `root.slint`: the bar is
/// `status_bar_h` tall and sits against the bottom edge, so its top is the panel's height
/// less that. A landscape `Root` is 256 wide, so the strip is read from `x` 0..143 - the
/// turned page's width - rather than to the scene's edge.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
pub(crate) fn portrait_strip_at() -> (usize, usize) {
    (0, usize::from(flipper_ui::PANEL_H) - flipper_ui::theme::metric::STATUS_BAR_H as usize)
}

/// The status bar a turned app wears, at the width a portrait page has.
///
/// Drawn by the framework's own `PortraitBar` - which is the same `StatusBar` the landscape
/// screen draws, at 144 columns instead of 256 - and lifted out of flipctl's scene. The
/// platform here hands out one window and `set_platform` may only be called once, so the
/// component cannot be rendered by itself; drawing it into the scene at a known corner and
/// cutting it out is the same route the landscape bar takes, where the scene is rendered and
/// its top rows are kept.
///
/// `None` when the scene would not render. A black strip is a bar nobody can read, and
/// handing one back would leave the caller thinking it had a bar to show until the status
/// next moved.
///
/// This used to be drawn by hand in Rust, in the built-in `TITLE` face on a strip of its own,
/// which made two bars that disagreed about their ground, their ink, their icons and their
/// typeface. There is one bar now, and a change to `statusbar.slint` reaches both.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
pub(crate) fn portrait_status(
    window: &slint::platform::software_renderer::MinimalSoftwareWindow,
    screen: &flipper_ui::ui::Root,
    long: u16,
) -> Option<Vec<flipper_ui::Gray8>> {
    use flipper_ui::theme::metric::STATUS_BAR_H;

    let (px, py) = portrait_strip_at();
    let (pw, tall) = (usize::from(long), STATUS_BAR_H as usize);

    // Ask for the bar, render the scene, and put the flag back: the scene is flipctl's own
    // screen and must not keep a bar parked in its corner.
    screen.set_portrait_strip(true);
    window.request_redraw();
    let mut frame = Vec::new();
    let drawn = flipper_ui::slint_render::render_into(window, &mut frame).is_some();
    screen.set_portrait_strip(false);
    window.request_redraw();

    if !drawn {
        return None;
    }
    let mut strip = vec![flipper_ui::Gray8::BLACK; pw * tall];
    // The render is the panel's shape, so a row of the strip is `PANEL_W` into the frame.
    let stride = usize::from(flipper_ui::PANEL_W);
    for y in 0..tall {
        for x in 0..pw {
            if let Some(px_v) = frame.get((py + y) * stride + px + x) {
                strip[y * pw + x] = *px_v;
            }
        }
    }
    Some(strip)
}

/// Paint a status strip along the edge that is the app's top.
///
/// The frame is the panel's, landscape; the strip is the app's, so for a turned app
/// every pixel moves. Written as one loop over the strip rather than three cases over
/// the frame: the strip is 13 by 144 and the arithmetic is the only difference.
#[cfg(all(feature = "device", feature = "slint", feature = "wayland"))]
pub(crate) fn paint_status(
    frame: &mut [flipper_ui::Gray8],
    strip: &[flipper_ui::Gray8],
    long: u16,
    turn: flipper_ui::Rotate,
) {
    use flipper_ui::theme::metric::STATUS_BAR_H;
    let (pw, ph) = (usize::from(flipper_ui::PANEL_W), usize::from(flipper_ui::PANEL_H));
    let tall = STATUS_BAR_H as usize;
    for y in 0..tall {
        for x in 0..usize::from(long) {
            let Some(&ink) = strip.get(y * usize::from(long) + x) else {
                continue;
            };
            let (fx, fy) = match turn {
                // Landscape: the strip is the top rows as it stands.
                flipper_ui::Rotate::None => (x, y),
                // The panel's left edge is the app's top, so the strip runs down it,
                // turned the way the device is held: its start is at the bottom of the
                // panel and its rows run outward. The obvious mapping puts it upside
                // down, which is how this was found.
                flipper_ui::Rotate::Left => (y, ph - 1 - x),
                // The other edge, mirrored: `turn_from_xrgb`'s right case puts the page's
                // top on the panel's right-hand column, so the strip runs down that column
                // and its rows go across. `pw - 1 - y` is the column and `x` the row, which
                // is the same piece of frame `Left` covers, reflected. The mapping this
                // replaces turned the strip a further 180 degrees.
                flipper_ui::Rotate::Right => (pw - 1 - y, x),
            };
            if fx < pw && fy < ph {
                frame[fy * pw + fx] = ink;
            }
        }
    }
}
