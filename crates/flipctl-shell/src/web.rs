//! The browser view, as the panel loop sees it: a second sink over the same frames
//! and a second source of the same key events.

use std::time::{Duration, Instant};

/// The browser view and what it takes to bind it again.
pub(crate) struct Web {
    /// None until the port could be bound: one taken at startup is retried.
    pub(crate) view: Option<flipper_remote::RemoteView>,
    pub(crate) remote: Option<String>,
    pub(crate) assets_dir: std::path::PathBuf,
    pub(crate) peer: Option<String>,
    pub(crate) rebind: std::time::Instant,
    /// The last frame a hosted app put on the glass, kept only while one owns the
    /// panel.
    ///
    /// A browser that connects is primed with the frame flipctl last drew for
    /// itself, which is right on any of our own screens and wrong under an app: our
    /// buffer still holds whatever was up before the app took over, so a viewer
    /// arriving after an app had gone quiet was shown the starting spinner and
    /// nothing after it. The app's own frames are not in that buffer, so they are
    /// kept here.
    pub(crate) app_frame_seen: Vec<flipper_ui::pixel::Gray8>,
}

impl crate::panel::Shell {
    /// A port that was busy at startup, bound again every five seconds until it takes.
    pub(crate) fn rebind_tick(&mut self) {
        if self.web.view.is_none()
            && self.web.remote.is_some()
            && self.web.rebind.elapsed() >= Duration::from_secs(5)
        {
            self.web.rebind = Instant::now();
            let addr = self.web.remote.clone().unwrap_or_default();
            let dir = self.web.assets_dir.clone();
            if let Ok(view) =
                flipper_remote::RemoteView::bind_with_peer(&addr, dir, self.web.peer.clone())
            {
                eprintln!("remote view    http://{}/ (bound on retry)", view.addr());
                self.web.view = Some(view);
            }
        }
    }

    /// The browser page: what is running, told to it, and what it changed or asked
    /// for: the apps folder, Debug Mode, an app to start.
    pub(crate) fn page_tick(&mut self) {
        if let Some(view) = self.web.view.as_ref() {
            #[cfg(feature = "wayland")]
            view.set_running(self.hosting.wl_apps.iter().map(|a| a.name.clone()).collect());
            #[cfg(not(feature = "wayland"))]
            view.set_running(Vec::new());
            if view.take_apps_changed() {
                self.app_list.apps = flipper_host::bundle::discover_all(&self.app_roots);
                self.app_list.dirty = true;
                self.relabel_offers();
                self.mgr.dirty = true;
                eprintln!(
                    "apps           {} found after a change from the page",
                    self.app_list.apps.len()
                );
            }
        }

        // Debug Mode, from the System Update page.
        if let Some(on) = self.web.view.as_ref().and_then(|view| view.take_debug()) {
            if on != flipper_sys::settings::debug_mode() {
                self.set_debug(on);
                self.window.request_redraw();
            }
        }

        // An app the page asked to start. Taken out of the borrow first, because
        // starting one touches half the loop's state, and then run through exactly
        // the path a key press takes: the runtime check is the same whoever
        // pressed it. One already running comes to the front instead.
        {
            let from_page = self.web.view.as_ref().and_then(|view| view.take_launch());
            if let Some(key) = from_page {
                match self.app_list.apps.iter().position(|a| a.key == key) {
                    Some(at) => {
                        #[cfg(feature = "wayland")]
                        let fronted = self.bring_forward(at, "from the page");
                        #[cfg(not(feature = "wayland"))]
                        let fronted = false;
                        if !fronted {
                            eprintln!("apps           starting {key} from the page");
                            let _ = self.begin_app(at as i32);
                        }
                    }
                    None => {
                        eprintln!("apps           the page asked for {key}, which is not here")
                    }
                }
            }
        }
    }
}
