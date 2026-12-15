//! The Wi-Fi screen's state machine, and the mapping onto Slint's own structs.
//!
//! The rows and every measurement they need live in `flipper_ui::wifi`, where a
//! test can build them without a window. What is here is what only this binary
//! has: the pollers a page owns while it is open, which modal is over it, the
//! nmcli write that is out, and the four `From` impls that hand the rows over.

pub use flipper_ui::wifi::{
    detail_layout, detail_rows, ensure_visible, fit_password, keep_row_visible, next_selectable,
    one_line, page_rows, passphrase_warning, reason, saved_content_h, saved_layout, saved_match,
    saved_names, saved_rows, selectable, visible_layout, visible_rows, whole, Act, DetailAct,
    DetailView, Layout, SAVED_TAB, VISIBLE_TAB,
};
use flipper_ui::wifi::{DetailRow, Details, NetRow, Row, Saved};

/// The page's pollers, running only while the page is open.
///
/// Dropping this is the prototype's `exit()`: both threads stop, and with them
/// every `nmcli` this screen was costing.
pub struct Live {
    pub scan: flipper_ui::wifi::ScanSource,
    pub saved: flipper_ui::watch::Watch<Option<Vec<Saved>>>,
}

impl Live {
    pub fn open() -> Self {
        Self { scan: flipper_ui::wifi::ScanSource::spawn(), saved: flipper_ui::wifi::saved_watch() }
    }

    /// Whether either poller has something new. Both are asked, so neither
    /// keeps a change back until the other moves.
    pub fn take_dirty(&self) -> bool {
        let scan = self.scan.take_dirty();
        let saved = self.saved.take_dirty();
        scan || saved
    }
}

/// One of the two list modals: where the cursor is and what is scrolled away.
#[derive(Default)]
pub struct List {
    pub selected: i32,
    /// Rows for the visible list, pixels for the saved one. The visible list
    /// sizes its frame to a whole number of rows and so can index by them; the
    /// saved list cannot.
    pub scroll: i32,
}

/// The settings modal for one profile.
pub struct Detail {
    /// The connection's name, which is what every nmcli call takes.
    pub name: String,
    /// The tab's label, which is the SSID where the two differ.
    pub title: String,
    pub selected: i32,
    /// Pixels scrolled off the top.
    pub scroll: i32,
    pub details: Option<Details>,
    /// The read, while it is out.
    pub rx: Option<std::sync::mpsc::Receiver<Details>>,
    /// Whether this profile is the live connection, which is what puts
    /// Disconnect at the top of it.
    pub active: bool,
    /// OK is being held on the passphrase row.
    pub reveal: bool,
}

impl Detail {
    /// Open it, and start the read.
    pub fn open(name: &str, title: &str, active: bool) -> Self {
        Self {
            name: name.to_string(),
            title: title.to_string(),
            selected: 0,
            scroll: 0,
            details: None,
            rx: Some(read_details(name)),
            active,
            reveal: false,
        }
    }

    pub fn loading(&self) -> bool {
        self.details.is_none()
    }

    /// Flip Auto Join, and tell NetworkManager.
    ///
    /// Optimistic, like the radio toggles: the row flips on the frame the key
    /// was pressed on and the command runs detached, because
    /// `nmcli connection modify` takes long enough that waiting for it would
    /// show as a stuck row. wifi.js only flips its own copy and leaves the
    /// write for later, so this is the row doing what it says.
    pub fn set_autoconnect(&mut self) {
        let Some(details) = self.details.as_mut() else {
            return;
        };
        details.autoconnect = !details.autoconnect;
        flipper_ui::wifi::set_autoconnect(&self.name, details.autoconnect);
    }

    /// The rows as they stand, for both the key handler and the frame.
    pub fn view(&self) -> DetailView {
        detail_rows(self.details.as_ref(), self.loading(), self.active, self.reveal)
    }
}

pub enum Modal {
    None,
    Visible(List),
    Saved(List),
    Details(Detail),
}

/// A write that is out, and what its failure means.
///
/// nmcli takes long enough over all of these that the render loop cannot wait
/// on any of them: a join is ten to twenty-five seconds on a slow AP.
pub enum Op {
    /// Joining a network whose profile already exists. A failure means the
    /// saved passphrase is no longer the right one, so it asks for a new one.
    JoinSaved(String),
    /// Joining an open network. There is no passphrase to ask for, so a
    /// failure is only worth saying.
    JoinOpen,
    /// Joining with a passphrase that was just typed. A failure goes back to
    /// the keyboard with the reason on it.
    JoinKeyed(String),
    /// Leaving or deleting. Either way the modal closes when it lands.
    Profile,
}

/// Read one profile's settings off the render loop.
pub fn read_details(name: &str) -> std::sync::mpsc::Receiver<Details> {
    let (tx, rx) = std::sync::mpsc::channel();
    let name = name.to_string();
    std::thread::Builder::new()
        .name("wifi-details".into())
        .spawn(move || {
            let _ = tx.send(flipper_ui::wifi::details(&name));
        })
        .ok();
    rx
}

/// Run one nmcli write off the render loop.
pub fn spawn_op(
    work: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> std::sync::mpsc::Receiver<Result<(), String>> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("wifi-op".into())
        .spawn(move || {
            let _ = tx.send(work());
        })
        .ok();
    rx
}

/// The page's rows, as Slint's own struct.
pub fn row_model(rows: &[Row]) -> slint::ModelRc<flipper_ui::ui::WifiRow> {
    slint::ModelRc::new(slint::VecModel::from(
        rows.iter()
            .map(|r| flipper_ui::ui::WifiRow {
                kind: r.kind,
                y: r.y as f32,
                text: r.text.as_str().into(),
                value: r.value.as_str().into(),
                text_x: r.text_x as f32,
                chevron: r.chevron,
            })
            .collect::<Vec<_>>(),
    ))
}

/// A list modal's rows.
pub fn net_model(rows: &[NetRow]) -> slint::ModelRc<flipper_ui::ui::WifiNetRow> {
    slint::ModelRc::new(slint::VecModel::from(
        rows.iter()
            .map(|r| flipper_ui::ui::WifiNetRow {
                text: r.text.as_str().into(),
                security: r.security.as_str().into(),
                quality: r.quality,
                divider: r.divider,
            })
            .collect::<Vec<_>>(),
    ))
}

/// The settings modal's rows.
pub fn detail_model(rows: &[DetailRow]) -> slint::ModelRc<flipper_ui::ui::WifiDetailRow> {
    slint::ModelRc::new(slint::VecModel::from(
        rows.iter()
            .map(|r| flipper_ui::ui::WifiDetailRow {
                kind: r.kind,
                y: r.y as f32,
                h: r.h as f32,
                label: r.label.as_str().into(),
                value: r.value.as_str().into(),
                selectable: r.selectable,
                in_card: r.in_card,
                toggle: r.toggle,
                dim: r.dim,
                nudge: r.nudge,
            })
            .collect::<Vec<_>>(),
    ))
}
