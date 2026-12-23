//! The boot menu, apart from how it is drawn.
//!
//! Two programs show this screen: flipctl, where it is one screen among many, and
//! the boot menu image, where it is the only one. Everything they would otherwise
//! each implement lives here: which profiles there are and which kernel each one
//! boots, where the cursor is, the countdown, the popups and their actions, and the
//! words each line says. What is
//! left to the caller is drawing it, and the two things it owns that this cannot:
//! the on-screen keyboard a rename needs, and where Back goes.
//!
//! Nothing here mentions Slint. `view()` returns plain data, which each binary maps
//! onto its own compiled components.
//!
//! Nor does anything here read or write the system. What the menu needs done is a
//! `Request`, taken by `take_requests`, and what comes of it is handed back through
//! `answer`; flipper-boot's runner is what does both for either program.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use flipper_data::boot::{self, Kernels, Listing, Profile, Space};
use flipper_gfx::key::{FlipperKey, KeyEvent};
use flipper_gfx::theme::{metric::SPIN_FRAMES, timing::SPIN_FRAME_MS};

/// How quickly an arm has to come back for the menu to treat loading as cheap.
///
/// The load itself is one syscall placing the image and cloning the kernel's page tables.
/// `arm64: trans_pgd: clone only the linear map that exists at runtime` stopped that walk
/// cloning the entire kernel table 16 times over on a VA-52 kernel running at VA 48,
/// which is what this board is. Both kernels measured here, on 7.75GB of RAM:
///
/// |                        | without the fix | with it |
/// |------------------------|-----------------|---------|
/// | the load syscall       | 2481ms          | 432ms   |
/// | the whole arm, wall    | 2770ms          | 695ms   |
/// | load and unload again  | 4970ms          | 703ms   |
///
/// Which says the clone was 88% of that syscall and is now 1/16th of itself, leaving
/// about 295ms of work the fix does not touch: copying and hashing 29MB of kernel and
/// initrd into their destination. So the syscall is 5.7x faster rather than 16x, and the
/// arm 4x, because the tool around it costs 100ms and the fixed part of the load nearly
/// 300ms. Unloading has gone from 2.2s to nothing worth measuring, since it frees the
/// tables the clone made.
///
/// What is timed is the whole arm, so this sits between 695ms and 2770ms and near
/// neither. A threshold set from the syscall alone would call a fixed kernel expensive
/// and switch the whole thing off.
///
/// Measured rather than asked, because nothing in /proc says whether a kernel carries
/// that patch.
const LOAD_IS_CHEAP: Duration = Duration::from_millis(1200);

/// How still the cursor has to be before the profile under it is loaded.
///
/// Somebody walking down the list passes rows they are not choosing, and the kernel holds
/// one image at a time, so each load throws the last away. The wait is what keeps a walk
/// from becoming a queue of loads nobody wanted: long enough to mean "stopped here",
/// short enough to be finished before a hand reaches Ok.
const ARM_SETTLE: Duration = Duration::from_millis(400);

/// How long the marked profile has before it is booted.
///
/// The prototype's own five seconds. Not a token: nothing else in the design uses
/// it, and it is the boot menu's behaviour rather than its geometry.
const TIMEOUT: Duration = Duration::from_secs(5);

/// Something the menu needs done to the system.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Read the profiles. Answered by `Answer::Listing`; a second one replaces the first.
    Listing(Kernels),
    /// Load this profile's image ahead of its boot. Answered by `Answer::Armed`.
    Arm(Profile),
    /// Throw away whatever is loaded, and any load still in flight.
    Disarm,
    /// Measure a profile, by drive and name. Answered by `Answer::Space`.
    Space { dev: String, name: String },
    /// One of the actions a Busy popup waits for. Answered by `Answer::Done`.
    Act(Action),
    /// Boot this profile. `wait_arm` hands over the load in flight for the same entry,
    /// to be waited for rather than done twice. Answered by `Answer::Booted`.
    Boot { profile: Profile, wait_arm: bool },
    /// Reboot, which only a factory reset of the running profile asks for. Answered by
    /// `Answer::RebootRefused` if it is.
    Reboot,
}

/// The actions that change a profile, each run while a Busy popup says so.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Save(Box<Save>),
    Rename { dev: String, from: String, to: String },
    AutoStart(Profile),
    Clone { profile: Profile, dest: String },
    Delete(Profile),
    FactoryReset(Profile),
}

/// What Config's spinners changed, each None where it did not.
#[derive(Clone, Debug, PartialEq)]
pub struct Save {
    pub profile: Profile,
    pub video: Option<usize>,
    pub gpio: Option<Vec<bool>>,
    pub ram: Option<usize>,
    pub swap: Option<usize>,
    pub entry: Option<boot::Entry>,
}

/// What came of a `Request`.
#[derive(Clone, Debug)]
pub enum Answer {
    Listing(Listing),
    /// Whether the kernel now holds an image, or why the load failed.
    Armed(Result<bool, String>),
    Space {
        dev: String,
        name: String,
        space: Option<Space>,
    },
    /// An action finished. The bool is "and now the device has to reboot", which only a
    /// factory reset says yes to.
    Done(Result<bool, String>),
    /// The boot came back: refused, or a dry run (true). Handing over says nothing.
    Booted(Result<bool, String>),
    RebootRefused(String),
}

/// Which popup is open, and what it is doing.
///
/// Info is read-only. Edit lists the actions for the selected profile, asks before
/// the destructive ones, and reports what happened: the tools take tens of seconds,
/// so "working" and "failed" are states the screen has to have.
enum Popup {
    /// What the View key opens: the profile's facts, and the way into Config.
    View,
    /// What this profile boots with: its hardware, the video out and the kernel it
    /// boots.
    Config,
    /// The GPIO header's buses, one line each, opened from Config's GPIO line.
    Gpio,
    Edit,
    /// Waiting for a yes on the action at this index.
    Confirm(usize),
    /// An action is running; the string is what to call it while it does. While the
    /// device is on its way down there is nothing left to wait for, so the message
    /// stays up, without a spinner, until it goes.
    Busy(String),
    /// Finished: what to say. The message is the tool's own words either way.
    Said(String),
}

/// What the caller has to do about a key the menu could not finish itself.
/// Whether the marked profile starts itself when nothing is pressed.
///
/// It is the standalone boot menu's whole reason for existing: a machine left alone
/// has to reach a system. Reached from a booted profile there is nothing to rescue and
/// nobody absent, so a menu opened there counts down to replacing the session that
/// opened it, which is never what was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoStart {
    /// Count down, then boot the marked profile.
    Countdown,
    /// Never boot by itself: the menu waits for a key, with no timer and no bar.
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Handled. Redraw and carry on.
    Stay,
    /// Back out of the menu: where to is the caller's business, because flipctl has
    /// a menu behind it and the boot image has nothing.
    Leave,
    /// A rename wants a name. The caller runs its keyboard, seeded with this label,
    /// and hands the answer back through `typed`.
    Rename { name: String, label: String },
}

/// One row of the list.
pub struct Row {
    pub label: String,
    /// What the row shows on the right: `FAILED`, else `last_used` when it fits beside
    /// the label, else nothing.
    pub status: String,
    /// "Running", "Used 3 hours ago", or empty for one never booted.
    pub last_used: String,
    /// 0 none, else 1-based into the icon table the drawing side holds.
    pub icon: i32,
    pub icon_w: f32,
    pub icon_h: f32,
    /// Marked to boot next, which draws a heart after the label.
    pub auto: bool,
    /// 0 internal, 1 SD, 2 USB, 3 drive: what its filesystem sits on.
    pub medium: i32,
}

/// One line of an open popup.
pub struct PopupLine {
    /// 0 a plain line, 1 an action, 2 a line carrying a value on the right.
    pub kind: i32,
    /// Where it sits in the popup's body, measured from the top. Computed here because
    /// one popup mixes pitches -- the View screen carries facts at the Info pitch and a
    /// Config action at the taller action pitch -- and Slint cannot add up a model.
    pub y: f32,
    pub text: String,
    /// What a kind-2 line shows on the right. Spun with Left and Right while the line
    /// is the selected one, as the menu's own settings rows are.
    pub value: String,
    pub selected: bool,
    pub heart: bool,
    /// The value is at the first or the last of its range, which drops that chevron:
    /// the spinners stop at their ends rather than wrapping.
    pub at_start: bool,
    pub at_end: bool,
}

/// The widest value a settings row of this profile can hold.
///
/// Not the value showing: the kernel line spins through every kernel the profile has,
/// and the other lines through their tables, and a popup measured from whichever one
/// is up would grow and shrink as somebody walked through them, moving the frame under
/// their eyes. Measured across all of them once, so the frame is the size it needs and
/// then stays put.
fn widest_value(p: &Profile) -> u16 {
    use flipper_gfx::font::TITLE;
    let kernels = p.entries.iter().map(|e| if e.short.is_empty() { &e.version } else { &e.short });
    let tables = boot::VIDEO_OUT
        .iter()
        .chain(boot::RAM)
        .map(|(_, label)| *label)
        .chain(boot::SWAP.iter().copied());
    kernels.map(String::as_str).chain(tables).map(|v| TITLE.text_width(v)).max().unwrap_or(0)
}

/// What Config's GPIO line says: the buses that are on, in the page's order, with the
/// PWM channels folded into one item so the fullest set still fits the line, "UART5,
/// I2C3, PWM2 ch4-7". Off when none is.
fn gpio_summary(on: &[bool]) -> String {
    const PWM: &str = "PWM2 ch";
    let mut items: Vec<String> = Vec::new();
    let mut channels: Vec<u8> = Vec::new();
    for ((_, label, _), _) in boot::GPIO_HEADER.iter().zip(on).filter(|(_, &set)| set) {
        match label.strip_prefix(PWM).and_then(|n| n.parse().ok()) {
            Some(ch) => channels.push(ch),
            None => items.push((*label).to_string()),
        }
    }
    if !channels.is_empty() {
        // Runs of neighbouring channels as a range: ch4-7, ch4-5, ch7.
        let mut runs: Vec<String> = Vec::new();
        let mut start = 0;
        for i in 1..=channels.len() {
            if i == channels.len() || channels[i] != channels[i - 1] + 1 {
                runs.push(match i - start {
                    1 => format!("ch{}", channels[start]),
                    _ => format!("ch{}-{}", channels[start], channels[i - 1]),
                });
                start = i;
            }
        }
        items.push(format!("PWM2 {}", runs.join(", ")));
    }
    if items.is_empty() {
        "Off".to_string()
    } else {
        items.join(", ")
    }
}

/// How tall a popup line of each kind is, matching what boot.slint draws.
fn line_h(kind: i32) -> f32 {
    use flipper_gfx::theme::metric::{POPUP_LINE_H, POPUP_ROW_H};
    if kind == 0 {
        POPUP_LINE_H as f32
    } else {
        POPUP_ROW_H as f32
    }
}

/// Which of `profile`'s entries names the kernel `running`.
///
/// Only for the profile that is actually running: another profile's rows say nothing
/// about this machine's kernel, and its own first entry is what it would boot. Falls
/// back to the first entry when the running kernel has no entry here at all, which is
/// a profile booted from an entry that has since been removed.
fn kernel_base_of(profile: &Profile, running: &str) -> usize {
    if !profile.booted || running.is_empty() {
        return 0;
    }
    profile.entries.iter().position(|e| e.version == running).unwrap_or(0)
}

/// The Config screen, top to bottom.
///
/// GPIO opens the GPIO header's buses. Hardware config and Services are the hardware
/// groups this screen is going to hold, listed so the shape is visible and dimmed
/// because neither of the two things they need exists yet: a catalog shipped with the
/// kernel that maps a `.dtbo` to a category and a readable label, and a way to enable a
/// unit inside a profile that is not running. The profile's facts are not here: they
/// are the View screen this opens from.
const CONFIG_LINES: [&str; 7] =
    ["GPIO", "Hardware config", "Video Out", "Services", "Kernel", "RAM", "Swap"];
/// Opens the GPIO header page, `Popup::Gpio`.
const CONFIG_GPIO: usize = 0;
/// Which output the display pipeline is wired to, from `boot::VIDEO_OUT`.
const CONFIG_VIDEO: usize = 2;
const CONFIG_KERNEL: usize = 4;
const CONFIG_RAM: usize = 5;
const CONFIG_SWAP: usize = 6;

/// Whether a line has a value to spin through, rather than one to read.
fn spins(line: usize) -> bool {
    matches!(line, CONFIG_VIDEO | CONFIG_KERNEL | CONFIG_RAM | CONFIG_SWAP)
}

/// One step of a spinner of `n` values from `at`: Right goes on, Left goes back, and
/// both stop at the end.
fn spun(at: usize, n: usize, key: FlipperKey) -> usize {
    match key {
        FlipperKey::Left => at.saturating_sub(1),
        _ => (at + 1).min(n.saturating_sub(1)),
    }
}

/// Everything on screen, as data.
pub struct View {
    pub rows: Vec<Row>,
    pub selected: i32,
    pub scroll: i32,
    /// How far the countdown has run, 0 to 100, or -1 when it is not running.
    pub countdown: i32,
    /// Seconds left, for the text beside the bar.
    pub remaining: i32,
    /// The profile read is still in flight, so the list is empty without saying so.
    pub loading: bool,
    /// The load spinner frame, for the terminal and flipctl's OS Profiles.
    pub spin_frame: i32,
    /// Non-empty while a profile is being booted. The panel keeps the list; the
    /// terminal hands over.
    pub booting: String,
    /// The machine has been asked to reboot. The same commitment a boot is, and told
    /// apart from it only because this one says so in a popup over the list.
    pub going_down: bool,
    pub popup_open: bool,
    pub popup_title: String,
    pub popup_icon: i32,
    pub popup_lines: Vec<PopupLine>,
    /// A dialog's message lines, for the popups that ask or report rather than list.
    pub popup_message: Vec<String>,
    pub popup_button: String,
    /// The exclusive size: what deleting this profile alone would free.
    pub size_num: String,
    pub size_unit: String,
    /// True while the size is still a spinner, so the slot keeps its widest width.
    pub size_loading: bool,
    /// Whether the header carries the size line at all. Config has no room for it: its
    /// lines fill the panel once the band is only as tall as the name.
    pub show_size: bool,
    /// The popup frame's width, measured from its own content.
    pub popup_w: f32,
    /// How tall its rows come to, measured the same way: they are not all one pitch.
    pub popup_body_h: f32,
    /// How many rows the popup has, how many fit and are in `popup_lines`, and the
    /// first of them, for its scrollbar. Total and shown are equal when all fit.
    pub popup_scroll_total: i32,
    pub popup_scroll_visible: i32,
    pub popup_scroll_offset: i32,
    /// The width the size value's slot holds while it is still a spinner, so the
    /// line does not change width as the value lands.
    pub size_slot_w: f32,
    /// The five soft keys, as the prototype labels them on this screen.
    pub buttons: [&'static str; 5],
    /// The selected profile's own size, when it has already been measured.
    ///
    /// Not `size_num`/`size_unit`: those belong to the open popup and hold whatever
    /// was last measured, which on the list screen is another profile's number. A
    /// screen that shows a size beside every row needs one that is about that row, so
    /// this is looked up per profile and is `None` until View has measured it.
    pub selected_size: Option<(String, String)>,
}

/// Whether a row can show its status text beside its name.
///
/// A derived profile's name is its label in brackets and can be long, while the status is
/// right-aligned against the other edge, so on the widest rows the two would meet. When
/// they would, the status goes: it is the half that says least about which profile this
/// is, and the View screen has it in full either way.
///
/// Measured in HaxrCorp 4090, which is what a boot row is drawn in: this screen keeps one
/// font in every state, unlike the menu's rows, which swap to Born2bSportyV2 when active.
///
/// The heart or the medium badge sits right after the name, so it is part of what has to
/// fit; only one of the two is ever drawn.
pub fn status_fits(label: &str, status: &str, auto: bool, medium: boot::Medium) -> bool {
    status.is_empty() || flipper_gfx::font::tw(label) <= label_room(status, auto, medium)
}

/// How wide a row's label can be with `status` drawn beside it.
fn label_room(status: &str, auto: bool, medium: boot::Medium) -> i32 {
    use flipper_gfx::theme::metric::{
        BOOT_ICON_BOX_W, BOOT_SD_W, BOOT_TEXT_GAP, ICON_PAD, STATUS_PAD_R,
    };

    let badge = if auto {
        BADGE_GAP + HEART_W
    } else if medium != boot::Medium::Internal {
        BADGE_GAP + BOOT_SD_W
    } else {
        0
    };
    let label_x = ICON_PAD + BOOT_ICON_BOX_W + BOOT_TEXT_GAP;
    flipper_gfx::PANEL_W as i32
        - label_x
        - badge
        - GAP
        - flipper_gfx::font::tw(status)
        - STATUS_PAD_R
}

/// What a failed profile's row says in place of when it was last used.
pub const FAILED: &str = "Failed";

/// Why Auto Start refuses a failed profile, and the way out: a clean boot by hand
/// blesses it again.
const AUTO_START_FAILED: &str = "Last boot failed\nBoot it once first";

/// The gap boot.slint leaves between a label and the badge after it, and the least this
/// leaves between either of them and the status.
const BADGE_GAP: i32 = 3;
const GAP: i32 = 4;
/// The auto-start heart, as boot.slint draws it.
const HEART_W: i32 = 7;

/// Which image, for telling one from another: the filesystem it is on and the entry that
/// names it. Two profiles of the same name on two drives boot different kernels, so the
/// device is half of the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Aim {
    dev: String,
    entry: String,
}

/// The image a profile would be loaded from, or None for a profile with no kernel.
fn aim(p: &Profile) -> Option<Aim> {
    p.entries.first().map(|e| Aim { dev: p.dev.clone(), entry: e.id.clone() })
}

/// What the load that just finished says about this kernel, if anything.
///
/// A load that put nothing in the kernel measured nothing. `--arm` on a profile that
/// would be pivoted into comes back in the time it takes to decide that, a few tens of
/// milliseconds, and taking it as evidence would turn cursor-following on for a kernel
/// where every real load costs 2.4s. The marked profile is usually the running one and
/// usually pivotable, so that is the common case rather than a corner.
fn cheap_from(loaded_an_image: bool, took: Duration) -> Option<bool> {
    loaded_an_image.then(|| took < LOAD_IS_CHEAP)
}

/// Whether the profile under the cursor is worth loading now.
///
/// A free function because the policy is the part worth testing and it is made of three
/// facts, none of which needs a menu, a device or a kexec to state:
///
///   * loading has not been found expensive. Not the same as having been found cheap:
///     until one real load has been timed there is nothing to go on, and the way to get
///     a measurement is to do one. So an unmeasured menu will load once, which is what
///     it did before any of this, and a kernel where that turns out to cost 2.4s never
///     loads on a cursor move again.
///   * the cursor has stopped rather than passed through.
///   * this is not what was last asked for. Asked rather than loaded, because a profile
///     the tool pivots into loads nothing, and comparing against what the kernel holds
///     would ask for it again on every tick the cursor sat there.
fn worth_arming(cheap: Option<bool>, still: Duration, asked: Option<&Aim>, next: &Aim) -> bool {
    cheap != Some(false) && still >= ARM_SETTLE && asked != Some(next)
}

/// The boot menu's state.
pub struct BootMenu {
    /// The rows: one per profile, each carrying its entries in boot order, so
    /// `entries[0]` is the kernel that row boots. A profile whose every kernel is
    /// hidden has no entries and no row, and is still here for a name check.
    profiles: Vec<Profile>,
    /// Which profile boots when nobody presses anything, as `boot::listing` decides.
    first: Option<usize>,
    /// Whether a list has been asked for and not answered.
    pending: bool,
    /// What the menu has asked for since the runner last looked.
    requests: Vec<Request>,
    /// The kernel this machine is running, for the row that is up.
    running: String,
    /// Which kernels have rows, as the caller was told on its command line.
    kernels: Kernels,
    selected: i32,
    /// When the countdown started, and whether a key has stopped it.
    started: Option<Instant>,
    cancelled: bool,
    auto_start: AutoStart,
    /// The label of the profile being booted, while it is.
    booting: Option<String>,
    /// An arm in flight: an image being loaded ahead of the boot that would ask for it.
    arming: bool,
    /// Which image that load is for, so a boot knows whether it is worth waiting for.
    arming_for: Option<Aim>,
    /// When it started, so the first one can be timed.
    arm_started: Option<Instant>,
    /// What the last arm was for, whatever came of it, so the same one is not asked for
    /// twice over while the cursor sits on it.
    asked: Option<Aim>,
    /// Whether the kernel took an image from this menu, and so whether closing it has
    /// something to discard.
    ///
    /// Read back from the kernel rather than assumed: `--arm` on a profile that would be
    /// pivoted into loads nothing. Cleared only by a load that put nothing there, since a
    /// list being read again unloads nothing and forgetting here is how an image outlives
    /// the menu that loaded it.
    holding: bool,
    /// Whether a load has been seen to come back inside `LOAD_IS_CHEAP`, and so whether
    /// the cursor is worth following. None until the first one has been timed.
    cheap: Option<bool>,
    /// When the cursor last moved, for the settle before the row under it is loaded.
    moved_at: Instant,
    /// The profile the cursor was on across a re-read nobody asked for, so it lands
    /// back on it rather than wherever the new list happens to put that row.
    keep: Option<(String, String)>,
    popup: Option<Popup>,
    popup_index: usize,
    /// Where the kernel spinner stands, as an index into the selected profile's
    /// entries, while it is somewhere other than the kernel that profile boots.
    ///
    /// A spin is not a write: walking past three kernels would otherwise rewrite the
    /// profile's entries and put each one on trial in turn. The value is saved when
    /// the Config screen is left, so one choice is one write.
    kernel_pick: Option<usize>,
    /// Where the Video Out spinner stands, while it is somewhere other than what the
    /// profile's own entry applies.
    video_pick: Option<usize>,
    /// Where the RAM and Swap spinners stand, on the same terms.
    ram_pick: Option<usize>,
    swap_pick: Option<usize>,
    /// Which GPIO header buses are on, while that differs from what the profile's own
    /// entry applies. One flag per row of `boot::GPIO_HEADER`.
    gpio_pick: Option<Vec<bool>>,
    space: Option<Space>,
    space_done: bool,
    /// Sizes already measured, by drive and profile: the same profile name exists on
    /// more than one drive and they are different sizes. Kept because the measurement
    /// walks the subvolume and takes seconds, and nothing here can change a profile's
    /// size, so a second look at one costs nothing. Only answers are kept; a failed
    /// measurement is asked again.
    measured: HashMap<(String, String), Space>,
    /// The profile a rename is asking the keyboard to name.
    renaming: Option<String>,
    /// The measurement View is waiting for, by drive and profile.
    space_key: Option<(String, String)>,
    /// A reboot this menu asked for. While it is set the machine is on its way down and
    /// the popup says so; only a refusal clears it.
    rebooting: bool,
    /// Where the spinners count their frames from.
    spin_at: Instant,
    /// How many rows the list can show at once, from the caller's own metrics.
    visible: i32,
}

impl BootMenu {
    /// Open the menu, asking for the list: the screen appears first and the list lands
    /// when it is read, because listing the profiles walks every subvolume on every
    /// filesystem. `running` is the release of the kernel this machine is running.
    pub fn open(visible: i32, auto_start: AutoStart, kernels: Kernels, running: &str) -> Self {
        Self {
            profiles: Vec::new(),
            first: None,
            pending: true,
            requests: vec![Request::Listing(kernels)],
            running: running.to_string(),
            kernels,
            selected: 0,
            started: None,
            cancelled: false,
            auto_start,
            booting: None,
            arming: false,
            arming_for: None,
            arm_started: None,
            asked: None,
            holding: false,
            cheap: None,
            moved_at: Instant::now(),
            keep: None,
            popup: None,
            popup_index: 0,
            kernel_pick: None,
            video_pick: None,
            ram_pick: None,
            swap_pick: None,
            gpio_pick: None,
            space: None,
            space_done: false,
            measured: HashMap::new(),
            space_key: None,
            renaming: None,
            rebooting: false,
            spin_at: Instant::now(),
            visible: visible.max(1),
        }
    }

    /// Put the cursor on the profile the countdown would boot.
    ///
    /// The highlighted row is what a person reads as "this is what happens next", so it has
    /// to be the marked one rather than whatever sorts first: otherwise the menu shows one
    /// row and boots another when the countdown ends, and pressing OK on what looks
    /// selected boots something else again. Nothing marked leaves the cursor alone, and so
    /// does a list that arrived after somebody already started moving around in it.
    fn select_marked(&mut self) {
        if self.cancelled {
            return;
        }
        if let Some(at) = self.first {
            self.selected = at as i32;
        }
    }

    /// Load the image of the profile that boots by itself, so the boot that follows
    /// does not have to.
    ///
    /// The first load the menu does, and the one it times: it is what a countdown boots
    /// unattended and what somebody opening this list most often picks, so it is worth
    /// doing before anything is asked for whatever a load costs.
    fn arm_marked(&mut self) {
        let Some(p) = self.first.and_then(|at| self.profiles.get(at)).cloned() else {
            return;
        };
        self.arm(&p);
    }

    /// Load the image of the profile under the cursor, once the cursor has stopped
    /// there and only where loading is cheap.
    ///
    /// What the page table fix bought. A load used to cost 2.4s of this board's time, so
    /// the menu could afford exactly one and spent it on the profile a countdown would
    /// boot; at 0.16s it can afford to follow a person around the list, and the boot
    /// they ask for by pressing Ok hands over as fast as the unattended one.
    ///
    /// The marked profile's image is thrown away when the cursor moves off it, and the
    /// countdown then loads again. That is the trade: 0.16s to the boot nobody is
    /// watching, so the boot somebody is waiting on has none.
    fn arm_cursor(&mut self) {
        if self.arming || self.popup.is_some() || self.booting.is_some() {
            return;
        }
        let Some(next) = self.selected_profile().and_then(aim) else {
            return;
        };
        if !worth_arming(self.cheap, self.moved_at.elapsed(), self.asked.as_ref(), &next) {
            return;
        }
        let Some(p) = self.selected_profile().cloned() else {
            return;
        };
        self.arm(&p);
    }

    /// Load one profile's image, unless it is already loaded or a load is in flight.
    ///
    /// The kernel holds one image at a time, so a second load waits out the kexec lock
    /// and then replaces what the first one put there: one at a time, and never the one
    /// already in place. Where the profile can be pivoted into, which is usually the
    /// case for the running one, the tool loads nothing and this costs a decision.
    fn arm(&mut self, p: &Profile) {
        let Some(next) = aim(p) else {
            return;
        };
        if self.arming || self.asked.as_ref() == Some(&next) {
            return;
        }
        self.requests.push(Request::Arm(p.clone()));
        self.arming = true;
        self.arming_for = Some(next.clone());
        self.arm_started = Some(Instant::now());
        self.asked = Some(next);
    }

    /// Throw away whatever is loaded, and let the next `tick` load what is wanted now.
    ///
    /// Detached, like the disarm on the way out: the panel must not stop for it, and
    /// the tool waits out a load that is still in flight before discarding what lands.
    fn discard_arm(&mut self) {
        if self.holding || self.arming {
            flipper_log::logline!("boot menu      something changed, discarding the loaded image");
            self.requests.push(Request::Disarm);
        }
        self.arming = false;
        self.arming_for = None;
        self.arm_started = None;
        self.asked = None;
        self.holding = false;
    }

    /// Whether closing this menu should discard an image it loaded.
    ///
    /// True once an arm has been asked for, and false while a boot is under way: the
    /// image a handover is about to use is not one to throw away. An arm still
    /// loading counts, since the tool waits for it and discards what lands.
    pub fn holds_an_arm(&self) -> bool {
        (self.holding || self.arming) && self.booting.is_none()
    }

    /// Read the drives again because one appeared, without moving anything the user is
    /// looking at.
    ///
    /// The card that arrives 2.7s into a boot is the case: enumerating an UHS-I card takes
    /// longer than this menu takes to draw, so a list read once can be a list read too
    /// early, and after a warm reboot it loses that race more often, since the card has to
    /// be brought back down from 1.8V signalling first. Someone pushing a card in while the
    /// menu sits there is the same thing, later.
    ///
    /// Nothing about the screen is reset: the cursor comes back to the profile it was on,
    /// the countdown keeps whatever time it had left, and a popup or a boot already under
    /// way defers this rather than being interrupted. The list itself changes, which is the
    /// whole point, and a row appearing above the cursor is what the restore is for.
    pub fn drives_changed(&mut self) {
        if self.popup.is_some() || self.booting.is_some() || self.pending {
            return;
        }
        flipper_log::logline!("boot menu      the drives changed, reading them again");
        self.keep = self.selected_profile().map(|p| (p.name.clone(), p.dev.clone()));
        self.ask_listing();
    }

    fn ask_listing(&mut self) {
        self.pending = true;
        self.requests.push(Request::Listing(self.kernels));
    }

    /// What the menu has asked for since the last call, oldest first.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.requests)
    }

    /// Read the drives again, from nothing: the list, the marker and the cursor.
    ///
    /// What it is for is a drive that was not there a moment ago. A card can be pushed in
    /// while this screen is up, and nothing else in the program goes looking for it, so a
    /// list read once at startup would show a machine that no longer exists.
    ///
    /// What is loaded is not forgotten: a list changing unloads nothing, and an image
    /// this menu no longer remembers is one nobody discards. The marker may now name a
    /// different profile, since a card carries its own, and that one is loaded in its
    /// place; where it names the same one, there is nothing to do.
    pub fn reread(&mut self) {
        flipper_log::logline!("boot menu      reading the drives again");
        self.profiles = Vec::new();
        self.first = None;
        self.ask_listing();
        self.selected = 0;
        self.popup_index = 0;
    }

    /// The profiles as listed, for a caller judging a new name against them.
    pub fn profiles(&self) -> &[Profile] {
        &self.profiles
    }

    /// What a new name for profile `name` has to get past, for a field that checks
    /// it as it is typed.
    pub fn rename_rules(&self, name: &str) -> RenameRules {
        RenameRules {
            being: Profile { name: name.into(), ..Default::default() },
            profiles: self.profiles.clone(),
        }
    }

    /// The profile under the cursor.
    pub fn selected_profile(&self) -> Option<&Profile> {
        self.profiles.get(self.selected as usize)
    }

    /// Whether a popup is open, which is what tells a caller its soft keys are not
    /// the list's.
    pub fn popup_open(&self) -> bool {
        self.popup.is_some()
    }
}

impl BootMenu {
    /// Whether nothing is running that leaving would hide the end of: no action in
    /// its Busy popup and no boot or reboot under way. A popup that only shows or
    /// asks something is left with the menu.
    pub fn can_leave(&self) -> bool {
        !matches!(self.popup, Some(Popup::Busy(..))) && self.booting.is_none() && !self.rebooting
    }

    /// A key. Every one of them stops the countdown first: a person pressing buttons
    /// is not waiting for the default to be chosen for them.
    pub fn key(&mut self, event: KeyEvent) -> Outcome {
        if !event.down {
            return Outcome::Stay;
        }
        self.cancelled = true;

        if let Some(open) = self.popup.take() {
            return self.popup_key(open, event.key);
        }
        // Nothing to answer once the kexec is loading: the machine is on its way
        // out, and Back to a list that is about to stop existing is not a choice
        // worth offering.
        if self.booting.is_some() {
            return Outcome::Stay;
        }

        let count = self.profiles.len() as i32;
        let was = self.selected;
        match event.key {
            FlipperKey::Down if count > 0 => self.selected = (self.selected + 1).rem_euclid(count),
            FlipperKey::Up if count > 0 => self.selected = (self.selected - 1).rem_euclid(count),
            // Boot the one under the cursor, with the kernel its row shows. Nothing
            // else acts on a choice: U-Boot boots the boot menu itself and never lists
            // these entries, so this and the countdown are the only ways over.
            FlipperKey::Ok | FlipperKey::Run if count > 0 => self.boot_selected(),
            // View is slot 1 and Edit slot 3, the two labelled keys.
            FlipperKey::View if count > 0 => self.open_view(),
            FlipperKey::Edit if count > 0 => self.open_popup(Popup::Edit),
            FlipperKey::Escape | FlipperKey::Back => return Outcome::Leave,
            _ => {}
        }
        if self.selected != was {
            self.moved_at = Instant::now();
        }
        Outcome::Stay
    }

    /// A key while a popup is open. The popup was taken out, so every arm that keeps
    /// it has to put it back.
    fn popup_key(&mut self, open: Popup, key: FlipperKey) -> Outcome {
        let profile = self.selected_profile().cloned();
        let actions = profile.as_ref().map(edit_actions).unwrap_or_default();
        match open {
            Popup::Config => return self.config_key(key, &profile),
            Popup::Gpio => return self.gpio_key(key, &profile),
            // The facts, and one line that leads on: OK follows it, Back and Escape
            // leave, and anything else leaves too, as this screen always has.
            Popup::View => match key {
                // Right as well as OK: the row ends in a chevron, and a chevron is a
                // promise that Right does something.
                FlipperKey::Ok | FlipperKey::Run | FlipperKey::Right => {
                    self.popup = Some(Popup::Config);
                    self.popup_index = 0;
                    self.kernel_pick = None;
                    self.video_pick = None;
                    self.ram_pick = None;
                    self.swap_pick = None;
                    self.gpio_pick = None;
                }
                FlipperKey::Escape | FlipperKey::Back | FlipperKey::Edit => {}
                _ => self.popup = Some(Popup::View),
            },
            Popup::Edit => match key {
                FlipperKey::Down => {
                    self.popup_index = (self.popup_index + 1) % actions.len().max(1);
                    self.popup = Some(Popup::Edit);
                }
                FlipperKey::Up => {
                    self.popup_index =
                        (self.popup_index + actions.len().saturating_sub(1)) % actions.len().max(1);
                    self.popup = Some(Popup::Edit);
                }
                FlipperKey::Ok | FlipperKey::Run => {
                    // Auto Start is reversible and immediate; the rest change or
                    // destroy a profile, so they ask first.
                    match actions.get(self.popup_index).copied() {
                        // The digit would move, but a spent entry sorts last whatever
                        // its digit, so the profile still would not boot by itself.
                        Some("Auto Start") if profile.as_ref().is_some_and(Profile::failed) => {
                            self.popup = Some(Popup::Said(AUTO_START_FAILED.into()))
                        }
                        Some("Auto Start") => self.start_action("Auto Start", &profile),
                        // Rename asks for the name first. The popup stays as it was,
                        // so backing out of the keyboard returns to the same list of
                        // actions.
                        Some("Rename") => {
                            let p = profile.unwrap_or_default();
                            self.popup = Some(Popup::Edit);
                            self.renaming = Some(p.name.clone());
                            return Outcome::Rename { label: profile_label(&p.name), name: p.name };
                        }
                        Some(_) => self.popup = Some(Popup::Confirm(self.popup_index)),
                        None => {}
                    }
                }
                FlipperKey::Escape | FlipperKey::Back => {}
                _ => self.popup = Some(Popup::Edit),
            },
            Popup::Confirm(at) => match key {
                FlipperKey::Ok | FlipperKey::Run => {
                    let action = actions.get(at).copied().unwrap_or("");
                    self.start_action(action, &profile);
                }
                // Anything else is a no, and returns to the list.
                _ => self.popup = Some(Popup::Edit),
            },
            // Not interruptible: stopping a create-profile halfway would leave a
            // half-made subvolume.
            Popup::Busy(what) => self.popup = Some(Popup::Busy(what)),
            // The only thing this says is why an action failed, so any key dismisses
            // it and the list stands: a failed action changed nothing to re-read.
            Popup::Said(_) => {}
        }
        Outcome::Stay
    }

    /// Which entry the spinner is on: what has been picked, or where it starts.
    fn kernel_at(&self, profile: &Option<Profile>) -> usize {
        self.kernel_pick.unwrap_or_else(|| profile.as_ref().map_or(0, |p| self.kernel_base(p)))
    }

    /// Which video out the spinner is on: what has been picked, or what the profile's
    /// own entry applies.
    fn video_at(&self, profile: &Option<Profile>) -> usize {
        self.video_pick.unwrap_or_else(|| profile.as_ref().map_or(0, boot::video_out_for))
    }

    fn ram_at(&self, profile: &Option<Profile>) -> usize {
        self.ram_pick.unwrap_or_else(|| profile.as_ref().map_or(boot::RAM_ALL, boot::ram_for))
    }

    fn swap_at(&self, profile: &Option<Profile>) -> usize {
        self.swap_pick.unwrap_or_else(|| profile.as_ref().map_or(0, |p| p.swap))
    }

    /// Where a Config line's spinner stands and how many values it has, or None for a
    /// line with nothing to spin. One kernel installed is a value to read, not a choice
    /// to make.
    fn config_spin(&self, line: usize, profile: &Option<Profile>) -> Option<(usize, usize)> {
        let kernels = profile.as_ref().map_or(0, |p| p.entries.len());
        match line {
            CONFIG_KERNEL if kernels > 1 => Some((self.kernel_at(profile), kernels)),
            CONFIG_VIDEO => Some((self.video_at(profile), boot::VIDEO_OUT.len())),
            CONFIG_RAM => Some((self.ram_at(profile), boot::RAM.len())),
            CONFIG_SWAP => Some((self.swap_at(profile), boot::SWAP.len())),
            _ => None,
        }
    }

    /// A key on the Config screen.
    ///
    /// Up and Down move; OK opens what a line opens; Left and Right spin the value of a
    /// line that has one: the video out, the kernel, the memory and the swap. Nothing is written
    /// until the screen is left: the spinners keep what they show while the cursor
    /// moves between lines, and Back saves every one that changed in one go. Saving on
    /// leaving a line instead swapped this screen for the saving popup, and finishing
    /// closed it, so moving the cursor threw the person out of the screen they were in.
    fn config_key(&mut self, key: FlipperKey, profile: &Option<Profile>) -> Outcome {
        let lines = CONFIG_LINES.len();
        self.popup = Some(Popup::Config);
        match key {
            FlipperKey::Down => self.popup_index = (self.popup_index + 1) % lines,
            FlipperKey::Up => self.popup_index = (self.popup_index + lines - 1) % lines,
            FlipperKey::Right | FlipperKey::Left => {
                if let Some((at, n)) = self.config_spin(self.popup_index, profile) {
                    let next = Some(spun(at, n, key));
                    match self.popup_index {
                        CONFIG_KERNEL => self.kernel_pick = next,
                        CONFIG_VIDEO => self.video_pick = next,
                        CONFIG_RAM => self.ram_pick = next,
                        _ => self.swap_pick = next,
                    }
                }
            }
            FlipperKey::Ok | FlipperKey::Run => match self.popup_index {
                // A spinner is set with Left and Right and saved on the way out.
                at if spins(at) => {}
                CONFIG_GPIO => {
                    self.popup = Some(Popup::Gpio);
                    self.popup_index = 0;
                }
                // The two hardware lines not built yet: listed, and honest about it.
                at => {
                    self.popup = Some(Popup::Said(format!(
                        "{} is not configurable yet",
                        CONFIG_LINES.get(at).copied().unwrap_or("that")
                    )));
                }
            },
            FlipperKey::Escape | FlipperKey::Back => {
                self.save(profile);
                if self.popup.as_ref().is_some_and(|p| matches!(p, Popup::Config)) {
                    // Nothing to save, so Back goes up to View, which opened this.
                    self.popup = Some(Popup::View);
                    self.popup_index = 0;
                }
            }
            _ => {}
        }
        Outcome::Stay
    }

    /// A key on the GPIO header page.
    ///
    /// Each line is a two-value spinner, off then on: Right turns a bus on, Left turns
    /// it off, and OK flips it. A bus whose pins another one holds stays off. Back goes
    /// up to Config with the choice held, and leaving Config saves it with the rest.
    fn gpio_key(&mut self, key: FlipperKey, profile: &Option<Profile>) -> Outcome {
        let lines = boot::GPIO_HEADER.len();
        self.popup = Some(Popup::Gpio);
        let at = self.popup_index;
        let mut on = self.gpio_at(profile);
        let want = match key {
            FlipperKey::Down => {
                self.popup_index = (at + 1) % lines;
                return Outcome::Stay;
            }
            FlipperKey::Up => {
                self.popup_index = (at + lines - 1) % lines;
                return Outcome::Stay;
            }
            FlipperKey::Right => true,
            FlipperKey::Left => false,
            FlipperKey::Ok | FlipperKey::Run => !on[at],
            FlipperKey::Escape | FlipperKey::Back => {
                self.popup = Some(Popup::Config);
                self.popup_index = CONFIG_GPIO;
                return Outcome::Stay;
            }
            _ => return Outcome::Stay,
        };
        if want && boot::gpio_header_clash(&on, at) {
            return Outcome::Stay;
        }
        on[at] = want;
        self.gpio_pick = Some(on);
        Outcome::Stay
    }

    /// Which GPIO header buses are on: what has been picked, or what the profile's own
    /// entry applies.
    fn gpio_at(&self, profile: &Option<Profile>) -> Vec<bool> {
        self.gpio_pick.clone().unwrap_or_else(|| {
            profile
                .as_ref()
                .map_or_else(|| vec![false; boot::GPIO_HEADER.len()], boot::gpio_header_for)
        })
    }

    /// Where the kernel spinner starts, and what its line shows before it is touched.
    ///
    /// The kernel this profile is *running*, for the profile that is running, and
    /// otherwise the one it boots. Not always the first entry: installing a kernel
    /// writes its entry at rank 0, so a machine that has taken an update is running
    /// one kernel and set to boot another. Opening on the one it would boot said the
    /// running kernel had already been changed away from, and offered no way to see
    /// what it is running.
    fn kernel_base(&self, profile: &Profile) -> usize {
        kernel_base_of(profile, &self.running)
    }

    /// Write what the spinners show, where it differs from what the profile has.
    ///
    /// One popup for all of them, and one thread doing them in turn. The video out and
    /// the RAM go first: they write into the entry files by the names the list read,
    /// and the boot order tool may rename them. The swap is in the profile's own root,
    /// which no rename touches. Clearing the picks first: the write is what makes them
    /// true, and a pick left behind a failed write would show a choice the profile does
    /// not have.
    fn save(&mut self, profile: &Option<Profile>) {
        let kernel = self.kernel_pick.take();
        let video = self.video_pick.take();
        let ram = self.ram_pick.take();
        let swap = self.swap_pick.take();
        let gpio = self.gpio_pick.take();
        let Some(p) = profile.clone() else { return };
        // Against where the spinner started, which is the running kernel and not always
        // entry 0: comparing with entry 0 dropped a pick of the kernel set to boot.
        let base = self.kernel_base(&p);
        let entry = kernel.filter(|&at| at != base).and_then(|at| p.entries.get(at).cloned());
        let video = video.filter(|&at| at != boot::video_out_for(&p));
        let ram = ram.filter(|&at| at != boot::ram_for(&p));
        let swap = swap.filter(|&at| at != p.swap);
        let gpio = gpio.filter(|on| *on != boot::gpio_header_for(&p));
        if entry.is_none() && video.is_none() && ram.is_none() && swap.is_none() && gpio.is_none() {
            return;
        }
        if let Some(on) = &gpio {
            let names: Vec<&str> = boot::GPIO_HEADER
                .iter()
                .zip(on)
                .filter_map(|((_, label, _), &set)| set.then_some(*label))
                .collect();
            flipper_log::logline!(
                "boot menu      {} GPIO header is to be [{}]",
                p.name,
                names.join(", ")
            );
        }
        if let Some(at) = video {
            let label = boot::VIDEO_OUT.get(at).map_or("", |(_, label)| label);
            flipper_log::logline!(
                "boot menu      {} video out is to be {label} on {} entr{}",
                p.name,
                p.entries.len(),
                if p.entries.len() == 1 { "y" } else { "ies" }
            );
        }
        if let Some(at) = ram {
            let label = boot::RAM.get(at).map_or("", |(_, label)| label);
            flipper_log::logline!("boot menu      {} is to boot with {label} of RAM", p.name);
        }
        if let Some(at) = swap {
            let label = boot::SWAP.get(at).copied().unwrap_or("");
            flipper_log::logline!("boot menu      {} swap is to be {label}", p.name);
        }
        if let Some(e) = &entry {
            flipper_log::logline!("boot menu      {} is to boot {}", p.name, e.id);
        }
        let save = Save { profile: p, video, gpio, ram, swap, entry };
        self.act("Saving", Action::Save(Box::new(save)));
    }

    /// What the kernel line shows: the spinner's kernel while one is picked, else the
    /// kernel this profile boots. Empty for a profile with none.
    ///
    /// See `widest_value` for why the popup is not measured from this.
    fn kernel_value(&self, profile: &Profile) -> String {
        let at = self.kernel_pick.unwrap_or_else(|| self.kernel_base(profile));
        match profile.entries.get(at) {
            Some(e) if e.short.is_empty() => e.version.clone(),
            Some(e) => e.short.clone(),
            None => String::new(),
        }
    }

    /// The name the caller's keyboard came back with for the rename it was asked
    /// for, or nothing if it was cancelled.
    pub fn typed(&mut self, text: Option<&str>) {
        if let Some(name) = self.renaming.take() {
            self.renamed(&name, text);
        }
    }

    /// An unchanged name is not a rename: it would move a subvolume onto itself.
    fn renamed(&mut self, name: &str, text: Option<&str>) {
        let Some(text) = text else { return };
        let dest =
            boot::rename_dest(&Profile { name: name.to_string(), ..Default::default() }, text);
        if dest.is_empty() || dest == name {
            self.popup = Some(Popup::Edit);
            return;
        }
        // Which drive: a name does not say, since the same one exists on more than one.
        // The rename was started from the selection, so that is the profile it means.
        let dev = self
            .selected_profile()
            .filter(|p| p.name == name)
            .or_else(|| self.profiles.iter().find(|p| p.name == name))
            .map(|p| p.dev.clone())
            .unwrap_or_default();

        self.act("Renaming", Action::Rename { dev, from: name.to_string(), to: dest });
    }

    /// Ask for an action, with the Busy popup that waits for it.
    fn act(&mut self, busy: &str, action: Action) {
        self.requests.push(Request::Act(action));
        self.popup = Some(Popup::Busy(busy.into()));
    }

    /// Open View, and ask for the read its size line needs.
    ///
    /// Asked rather than done, because it mounts the top level and then walks the
    /// subvolume, which is seconds. The overlays it also shows need no read: they were
    /// parsed from the entry when the list was.
    fn open_view(&mut self) {
        self.popup = Some(Popup::View);
        self.popup_index = 0;
        self.kernel_pick = None;
        self.video_pick = None;
        self.ram_pick = None;
        self.swap_pick = None;
        self.gpio_pick = None;
        self.space = None;
        self.space_done = false;
        let Some(p) = self.selected_profile().cloned() else { return };

        let key = (p.dev.clone(), p.name.clone());
        if let Some(space) = self.measured.get(&key) {
            self.space = Some(space.clone());
            self.space_done = true;
        } else {
            self.space_key = Some(key);
            self.requests.push(Request::Space { dev: p.dev, name: p.name });
        }
    }

    /// Open one of the screens the soft keys reach: Config, or Edit.
    fn open_popup(&mut self, which: Popup) {
        self.popup = Some(which);
        self.popup_index = 0;
        self.kernel_pick = None;
        self.video_pick = None;
        self.ram_pick = None;
        self.swap_pick = None;
        self.gpio_pick = None;
    }

    /// Ask for one of the Edit actions.
    ///
    /// Every one of these shells out to a tool that takes seconds to a minute. The
    /// message each reports is the tool's own last line, because that is where these
    /// tools put the reason.
    fn start_action(&mut self, action: &str, profile: &Option<Profile>) {
        let Some(p) = profile.clone() else {
            self.popup = None;
            return;
        };
        match action {
            // Which moves a digit in this profile's entries: what boots by itself is
            // the first entry there is, not a marker naming one.
            "Auto Start" => self.act("Saving", Action::AutoStart(p)),
            "Clone" => {
                let dest = boot::clone_dest(&p, &self.profiles);
                self.act("Cloning", Action::Clone { profile: p, dest })
            }
            "Delete" => self.act("Deleting", Action::Delete(p)),
            // The one action that can answer "and now the device has to reboot": the
            // running root is the copy moved aside, so the fresh one is only
            // reachable through a reboot.
            "Factory Reset" => self.act("Resetting", Action::FactoryReset(p)),
            // Rename is not started here: it needs a name first.
            _ => self.popup = Some(Popup::Edit),
        }
    }

    /// Boot the profile under the cursor, and give the panel over to saying so.
    fn boot_selected(&mut self) {
        let Some(p) = self.selected_profile().cloned() else { return };
        // Whatever was being read stops mattering here, and a read of ours in flight is
        // not free: a size walk holds a top-level mount for seconds, and the machine
        // leaves with that filesystem still mounted. The answers are dropped so nothing
        // new starts and no spinner outlives the boot; boot-profile unmounts what
        // the tools still hold before it jumps.
        self.popup = None;
        self.space_key = None;
        flipper_log::logline!(
            "boot menu      boot {} ({}) on {}",
            p.name,
            p.entries.first().map_or("no kernel", |e| e.id.as_str()),
            if p.dev.is_empty() { "the booted filesystem" } else { p.dev.as_str() }
        );
        let label = boot::display_name(&p.name);
        // An arm still loading for this same entry is this boot's own image being made
        // ready, and the kernel takes one caller at a time: starting the boot now means
        // loading it again behind the first load. Wait for that one instead, on the
        // boot's thread so the panel keeps painting, and then hand over with nothing
        // left to load. Bounded, because a wait that never ends is a menu that never
        // boots.
        //
        // A load for some other entry is not waited for. Following the cursor makes that
        // the ordinary case (move, then press Ok before the load lands), and the wait
        // would buy nothing: the image being built is not the one wanted. The kexec lock
        // is still held, and boot-profile retries the syscall for it, so the waiting
        // happens where it belongs and this boot is not held up by an image it is about
        // to replace.
        let wait_arm = self.arming && aim(&p).is_some_and(|want| self.arming_for == Some(want));
        if wait_arm {
            self.arming = false;
        }
        self.requests.push(Request::Boot { profile: p, wait_arm });
        self.booting = Some(label);
    }
}

impl BootMenu {
    /// What came of something the menu asked for.
    ///
    /// An answer nothing is waiting for any more is dropped: a list read again, a View
    /// closed by a boot, an arm discarded. A size is kept whatever happens to View,
    /// since nothing here can change it.
    pub fn answer(&mut self, answer: Answer) {
        match answer {
            Answer::Listing(listing) if self.pending => self.listed(listing),
            Answer::Listing(_) => {}
            Answer::Space { dev, name, space } => {
                let key = (dev, name);
                if let Some(measured) = space.as_ref() {
                    self.measured.insert(key.clone(), measured.clone());
                }
                if self.space_key.as_ref() == Some(&key) {
                    self.space_key = None;
                    self.space = space;
                    self.space_done = true;
                }
            }
            // Nothing on screen turns on this: an arm is a boot made faster, not an
            // answer. It is collected only so a failure is said out loud.
            Answer::Armed(res) if self.arming => self.armed(res),
            Answer::Armed(_) => {}
            Answer::Done(res) if matches!(self.popup, Some(Popup::Busy(_))) && !self.rebooting => {
                self.done(res)
            }
            Answer::Done(_) => {}
            // A refused reboot leaves the machine where it stood, and a popup saying it
            // is going down is then the one thing on screen that is not true. The list
            // is read again with it: the reset itself worked, so the fresh profile is
            // there to be booted by hand.
            Answer::RebootRefused(reason) if self.rebooting => {
                flipper_log::logline!("boot action    reboot refused: {reason}");
                self.rebooting = false;
                self.popup = Some(Popup::Said("Reboot refused".into()));
                self.reread();
            }
            Answer::RebootRefused(_) => {}
            Answer::Booted(res) => self.booted(res),
        }
    }

    fn listed(&mut self, listing: Listing) {
        flipper_log::logline!(
            "boot menu      {} profiles, {} entries{}",
            listing.profiles.len(),
            listing.profiles.iter().map(|p| p.entries.len()).sum::<usize>(),
            if listing.hidden == 0 {
                String::new()
            } else {
                format!(
                    ", {} below {}.{} not shown",
                    listing.hidden,
                    boot::MIN_KERNEL.0,
                    boot::MIN_KERNEL.1
                )
            }
        );
        self.profiles = listing.profiles;
        self.first = listing.first;
        self.pending = false;
        match self.keep.take() {
            // A re-read nobody asked for: back onto the same profile, or as close as the
            // shorter list allows if it is gone.
            Some((name, dev)) => {
                match self.profiles.iter().position(|p| p.name == name && p.dev == dev) {
                    Some(at) => self.selected = at as i32,
                    None => {
                        let last = self.profiles.len().saturating_sub(1) as i32;
                        self.selected = self.selected.clamp(0, last.max(0));
                    }
                }
            }
            None => self.select_marked(),
        }
        // The countdown only runs when there is something for it to boot: it boots the
        // row wearing the heart, so with nothing marked -- including a mark on an entry
        // that is gone -- there is nothing to count down to and the menu waits. Started
        // when the list lands rather than when the screen opens, because counting down
        // against an empty list is a race.
        if self.auto_start == AutoStart::Countdown
            && !self.cancelled
            && self.started.is_none()
            && self.first.is_some()
        {
            self.started = Some(Instant::now());
            if let Some(p) = self.first.and_then(|at| self.profiles.get(at)) {
                flipper_log::logline!(
                    "boot menu      countdown {}s to {} ({})",
                    TIMEOUT.as_secs(),
                    p.name,
                    p.entries.first().map_or("no kernel", |e| e.id.as_str())
                );
            }
        }
        // Not part of the countdown: flipctl opens this list without one and still boots
        // the marked profile more often than any other. Loading starts as the list lands
        // rather than near a deadline, since the whole point is to spend the wait on it,
        // and a boot asked for while it runs waits out the kexec lock either way.
        self.arm_marked();
    }

    fn armed(&mut self, res: Result<bool, String>) {
        self.arming = false;
        let for_what = self.arming_for.take();
        let took = self.arm_started.take().map(|at| at.elapsed());
        let holding = match res {
            Ok(holding) => holding,
            Err(e) => {
                flipper_log::logline!("boot menu      arming failed: {e}");
                false
            }
        };
        // What the kernel took, or did not: a failure and a profile the tool pivots
        // into both leave nothing behind to discard.
        if self.asked == for_what {
            self.holding = holding;
        }
        // The first real load answers the only question about this kernel that matters
        // here, which is what a load costs on it.
        if let (None, Some(took)) = (self.cheap, took) {
            if let Some(cheap) = cheap_from(holding, took) {
                self.cheap = Some(cheap);
                flipper_log::logline!(
                    "boot menu      loading took {}ms, {}",
                    took.as_millis(),
                    if cheap { "following the cursor" } else { "arming the marked profile only" }
                );
            }
        }
    }

    /// A finished action says nothing: the popup closes and the list is read again,
    /// which is the answer. Only a failure has something to report, and it waits for a
    /// key.
    fn done(&mut self, res: Result<bool, String>) {
        let what = match &self.popup {
            Some(Popup::Busy(what)) => what.clone(),
            _ => String::new(),
        };
        match res {
            Ok(rebooting) => {
                flipper_log::logline!("boot action    {what} done, rebooting={rebooting}");
                if rebooting {
                    // The popup only says the machine is going down; this is what sends
                    // it. The running root is the copy the reset moved aside, so the
                    // fresh profile is reachable no other way.
                    self.rebooting = true;
                    self.requests.push(Request::Reboot);
                    self.popup = Some(Popup::Busy("Rebooting".into()));
                } else {
                    self.popup = None;
                }
            }
            Err(e) => {
                flipper_log::logline!("boot action    {what} failed: {e}");
                self.popup = Some(Popup::Said(e));
            }
        }
        // However it went: one that failed may have got part of the way. What is loaded
        // was built from how things were before that action, and the entry's own name
        // is not enough to tell: setting the video out leaves the id alone and changes
        // what the entry boots, so an image loaded from it is stale while looking
        // current. So the image goes and the next tick loads what is wanted now.
        self.discard_arm();
        if !self.rebooting && self.popup.is_none() {
            self.reread();
        }
    }

    /// The two ways the machine can still be here after a boot: a boot that would not
    /// load, which is the one boot failure a person can act on, and a dry run, which
    /// loaded the image and unloaded it again. Both have to say so, or the panel stands
    /// still on a boot that never happened. Handing over has nothing left to say.
    fn booted(&mut self, res: Result<bool, String>) {
        let Some(label) = self.booting.as_ref() else { return };
        let message = match res {
            Err(e) => {
                flipper_log::logline!("boot menu      boot refused: {e}");
                e
            }
            Ok(true) => {
                flipper_log::logline!("boot menu      dry run: {label} loaded and unloaded");
                format!("{label}: loaded OK (dry run)")
            }
            Ok(false) => return,
        };
        self.booting = None;
        self.popup = Some(Popup::Said(message));
        self.popup_index = 0;
    }

    /// What runs on the clock: the countdown and the arm that follows the cursor.
    ///
    /// Returns whether anything changed, so a caller can skip a repaint. Spinners count
    /// as change: nothing else asks for a frame while a read is in flight, and a minute
    /// of still spinner reads as a hung program.
    pub fn tick(&mut self) -> bool {
        // The load spinner, the size spinner and the Busy one pick their frame from the
        // clock, so they need a repaint asked for while they wait.
        let mut moved = self.pending
            || (self.space_key.is_some() && !self.space_done)
            || (matches!(self.popup, Some(Popup::Busy(_))) && !self.rebooting);

        // Keep whatever the cursor has settled on loaded, where that is cheap.
        self.arm_cursor();

        // Time up: boot the first entry there is. The countdown is cleared first, so a boot
        // that fails leaves the menu sitting there rather than trying again every
        // turn.
        if let Some(at) = self.started {
            if !self.cancelled && self.booting.is_none() && at.elapsed() >= TIMEOUT {
                self.started = None;
                self.cancelled = true;
                if let Some(at) = self.first {
                    flipper_log::logline!("boot menu      countdown done");
                    self.selected = at as i32;
                    self.boot_selected();
                }
                moved = true;
            } else if !self.cancelled {
                // The bar sweeps, so every turn is a change while it does.
                moved = true;
            }
        }
        moved
    }
}

impl BootMenu {
    /// Everything on screen, as data. Called per frame; nothing here does I/O.
    pub fn view(&self) -> View {
        let now = std::time::SystemTime::now();
        // The text spinner, for a value still being read: four frames at the same
        // rate the icon spinner turns, so nothing on screen beats to two clocks.
        let frame = self.spin_at.elapsed().as_millis() / SPIN_FRAME_MS as u128;
        let spin = ["-", "\\", "|", "/"][frame as usize % 4];

        let rows: Vec<Row> = self
            .profiles
            .iter()
            .map(|p| {
                // Each sprite's own size, so none is stretched: the fallback is
                // 14x14 where the profile icons are 10x8, and router_small is 9x7.
                let (icon, (icon_w, icon_h)) = match icon_key(&p.name, &p.origin) {
                    "basic" => (1, (10.0, 8.0)),
                    "desktop" => (2, (10.0, 8.0)),
                    "router" => (3, (9.0, 7.0)),
                    "media" => (4, (10.0, 8.0)),
                    _ => (6, (14.0, 14.0)),
                };
                let label = boot::display_name(&p.name);
                let last_used = used_ago(&p.last_used, now);
                // A failed profile keeps its mark and gives up the end of its name instead.
                let (label, status) = if p.failed() {
                    let room = label_room(FAILED, p.auto_boot, p.medium);
                    (flipper_gfx::font::fit(&label, room), FAILED.to_string())
                } else if status_fits(&label, &last_used, p.auto_boot, p.medium) {
                    (label, last_used.clone())
                } else {
                    (label, String::new())
                };
                Row {
                    status,
                    last_used,
                    label,
                    icon,
                    icon_w,
                    icon_h,
                    auto: p.auto_boot,
                    medium: p.medium.as_i32(),
                }
            })
            .collect();

        // The window the cursor is in, clamped to the ends: the list is taller than
        // the panel as soon as a card is in the slot.
        let count = self.profiles.len() as i32;
        let scroll = (self.selected - self.visible + 1).max(0).min((count - self.visible).max(0));

        let counting = self.started.is_some() && !self.cancelled;
        let countdown = match self.started {
            Some(at) if !self.cancelled => {
                let elapsed = at.elapsed().min(TIMEOUT);
                (elapsed.as_secs_f32() / TIMEOUT.as_secs_f32() * 100.0) as i32
            }
            // Cancelled, or never started: no bar and no countdown text.
            _ => -1,
        };
        let remaining = if counting {
            let at = self.started.unwrap_or_else(Instant::now);
            TIMEOUT.saturating_sub(at.elapsed()).as_secs_f32().ceil() as i32
        } else {
            0
        };

        let profile = self.selected_profile().cloned().unwrap_or_default();
        // The kernel this profile boots, which every screen below describes.
        let entry = profile.entries.first().cloned().unwrap_or_default();
        let popup_icon = match icon_key(&profile.name, &profile.origin) {
            "basic" => 1,
            "desktop" => 2,
            "router" => 3,
            "media" => 4,
            _ => 6,
        };

        let mut lines: Vec<PopupLine> = Vec::new();
        let mut message: Vec<String> = Vec::new();
        let mut button = String::new();
        let plain = |text: String| PopupLine {
            kind: 0,
            y: 0.0,
            text,
            value: String::new(),
            selected: false,
            heart: false,
            at_start: false,
            at_end: false,
        };
        let joined = |v: &Vec<String>| if v.is_empty() { "none".to_string() } else { v.join(" ") };

        match self.popup.as_ref() {
            Some(Popup::View) => {
                // Where it is. First, because on a machine with a card in it two
                // profiles can carry the same name, and this is what says which one.
                if !profile.disk.is_empty() {
                    lines.push(plain(format!("Drive: {} ({})", profile.disk, profile.kind)));
                }
                // The kernel this line is about: the one the profile is running where
                // it is the running profile, else the one it would boot. The state in
                // brackets has to describe the version beside it, and for a profile
                // that is up those are two different kernels the moment a newer one is
                // installed: the installed one has never booted, while the one carrying
                // the session plainly has. The kernel it will boot next is the Kernel
                // line in Config, which is where choosing it happens.
                let shown = if profile.booted {
                    profile.entries.iter().find(|e| e.version == self.running).unwrap_or(&entry)
                } else {
                    &entry
                };
                // The kernel that is running is good, whatever its counter says: it
                // booted, and the machine is the proof. Its entry can still carry a
                // counter -- a kernel reinstalled or handed new overlays goes back on
                // trial, and the boot that would have cleared it has already happened
                // -- but "untried" about the kernel underneath the screen is wrong.
                //
                // "good" is said here and nowhere else, because here it is known.
                // An entry with no counter at all says nothing: the spec makes an entry
                // good by REMOVING its counter, so one a boot blessed and one that was
                // never counted are the same file, and set-boot-order --list prints a
                // dash for both.
                let state = if profile.booted && shown.version == self.running {
                    Some("good")
                } else {
                    shown.state()
                };
                lines.push(plain(format!(
                    "Kernel: {}",
                    match (shown.version.as_str(), state) {
                        ("", _) => "-".to_string(),
                        (version, None) => version.to_string(),
                        (version, Some(state)) => format!("{version} ({state})"),
                    }
                )));
                lines.push(plain(format!(
                    "Cloned from: {}",
                    if profile.parent.is_empty() {
                        "-".to_string()
                    } else {
                        boot::display_name(&profile.parent)
                    }
                )));
                lines.push(plain(format!(
                    "Factory: {}",
                    if profile.origin.is_empty() {
                        "-".to_string()
                    } else {
                        profile.origin.trim_start_matches('@').to_string()
                    }
                )));
                lines
                    .push(plain(format!("Last used: {}", info_last_used(&profile.last_used, now))));
                // Read from the entry itself, so they are the overlays of the kernel
                // this profile boots rather than of whichever entry a second look picked.
                lines.push(plain(format!("DTBO system: {}", joined(&entry.system))));
                lines.push(plain(format!("DTBO user: {}", joined(&entry.user))));
                // The way on, drawn as the current action because it is the only
                // one: the facts above it cannot be selected, so there is nothing for
                // Up and Down to move between.
                lines.push(PopupLine {
                    kind: 1,
                    y: 0.0,
                    text: "Config".into(),
                    value: String::new(),
                    selected: true,
                    heart: false,
                    at_start: false,
                    at_end: false,
                });
            }
            Some(Popup::Config) => {
                let held = Some(profile.clone());
                for (i, line) in CONFIG_LINES.iter().enumerate() {
                    // A line with nothing to spin is at both ends.
                    let (at, n) = self.config_spin(i, &held).unwrap_or((0, 1));
                    lines.push(PopupLine {
                        // All one kind: a setting, its name on the left and its value on
                        // the right. The three that are not built yet have no value to
                        // show; when they do, it is drawn like the kernel's version and
                        // the video out, in the same black as the name.
                        kind: 2,
                        y: 0.0,
                        text: (*line).to_string(),
                        value: match i {
                            CONFIG_GPIO => gpio_summary(&self.gpio_at(&Some(profile.clone()))),
                            CONFIG_KERNEL => self.kernel_value(&profile),
                            CONFIG_VIDEO => boot::VIDEO_OUT
                                .get(self.video_at(&Some(profile.clone())))
                                .map_or(String::new(), |(_, label)| (*label).to_string()),
                            CONFIG_RAM => boot::RAM
                                .get(self.ram_at(&Some(profile.clone())))
                                .map_or(String::new(), |(_, label)| (*label).to_string()),
                            CONFIG_SWAP => boot::SWAP
                                .get(self.swap_at(&Some(profile.clone())))
                                .map_or(String::new(), |label| (*label).to_string()),
                            _ => String::new(),
                        },
                        selected: i == self.popup_index,
                        heart: false,
                        at_start: at == 0,
                        at_end: at + 1 >= n,
                    });
                }
            }
            Some(Popup::Gpio) => {
                let on = self.gpio_at(&Some(profile.clone()));
                for (i, (_, label, pins)) in boot::GPIO_HEADER.iter().enumerate() {
                    // Each signal by its role and pin, "TX B5", or the pin alone for a
                    // bus with a single one.
                    let signals: Vec<String> = pins
                        .iter()
                        .map(|(role, pin)| {
                            if role.is_empty() {
                                pin.to_string()
                            } else {
                                format!("{role} {pin}")
                            }
                        })
                        .collect();
                    lines.push(PopupLine {
                        kind: 2,
                        y: 0.0,
                        text: format!("{label} {}", signals.join(", ")),
                        value: if on[i] { "ON" } else { "OFF" }.to_string(),
                        selected: i == self.popup_index,
                        heart: false,
                        // Off then on, so each end drops its chevron. A bus that cannot
                        // go on drops the one that would turn it on.
                        at_start: !on[i],
                        at_end: on[i] || boot::gpio_header_clash(&on, i),
                    });
                }
            }
            Some(Popup::Edit) => {
                for (i, action) in edit_actions(&profile).iter().enumerate() {
                    lines.push(PopupLine {
                        kind: 1,
                        y: 0.0,
                        text: (*action).to_string(),
                        value: String::new(),
                        selected: i == self.popup_index,
                        heart: *action == "Auto Start" && profile.auto_boot,
                        at_start: false,
                        at_end: false,
                    });
                }
            }
            Some(Popup::Confirm(at)) => {
                let action = edit_actions(&profile).get(*at).copied().unwrap_or("");
                message.push(action.to_string());
                message.push(boot::display_name(&profile.name));
                button = "OK = yes    Back = no".into();
            }
            // A spinner is a frame a second, and with nothing left to wait for those
            // frames are committed to the panel while the machine is going down: a
            // boot leaves it alone for the same reason. So the word stands on
            // its own and the last frame is the one already drawn.
            Some(Popup::Busy(what)) if self.rebooting => message.push(what.clone()),
            Some(Popup::Busy(what)) => message.push(format!("{what} {spin}")),
            Some(Popup::Said(msg)) => {
                message.extend(msg.lines().map(str::to_string));
                button = "Press any key".into();
            }
            None => {}
        }

        // Every message line is wrapped to the widest frame, and to as many lines as
        // fit under the band: what a tool said is one line of any length, and a
        // profile name can be as long as the frame.
        if !message.is_empty() {
            use flipper_gfx::theme::metric::{
                POPUP_BODY_PAD, POPUP_HDR_H, POPUP_LINE_H, POPUP_MAX_W, POPUP_PAD_H,
            };
            let budget = POPUP_MAX_W - 12 - 2 * POPUP_PAD_H;
            let room = (i32::from(flipper_gfx::theme::PANEL_H) - POPUP_HDR_H - 2 * POPUP_BODY_PAD)
                / POPUP_LINE_H
                - i32::from(!button.is_empty());
            let mut wrapped: Vec<String> = Vec::new();
            for line in &message {
                let left = (room as usize).saturating_sub(wrapped.len());
                if left == 0 {
                    break;
                }
                wrapped.extend(flipper_gfx::font::wrap(line, budget, left));
            }
            message = wrapped;
        }

        // The exclusive size: what deleting this profile alone would free, which is
        // the number the popup labels "Size".
        let (size_num, size_unit) = match (self.space.as_ref(), self.space_done) {
            (Some(sp), _) => size_parts(&sp.unique),
            // Asked and got nothing: "?" as sizeParts gives for a null, rather than
            // a spinner that never stops.
            (None, true) => ("?".to_string(), String::new()),
            (None, false) => (spin.to_string(), String::new()),
        };

        // The frame is sized to its content, as boot_menu.js does:
        //
        //     min(252, max(sizeLine, nameLine, body + 2 * padH) + 12)
        //
        // Measured here rather than in Slint, which cannot take a maximum across a
        // model, and because the advance tables are on this side. The name is in
        // Born2bSportyV2 and everything else in HaxrCorp, so two tables are involved.
        let show_size = !matches!(self.popup, Some(Popup::Config | Popup::Gpio));

        // Rows that do not all fit under the band show the window the cursor is in,
        // by the same rule as the menu's own list, and the frame keeps room for a
        // scrollbar. The width is still measured over every row, so the frame does not
        // change width as the window moves.
        let total = lines.len();
        let shown = if lines.iter().all(|l| l.kind != 0) {
            use flipper_gfx::theme::metric::{
                POPUP_BODY_PAD, POPUP_HDR_BARE_H, POPUP_HDR_H, POPUP_ROW_H,
            };
            let hdr = if show_size { POPUP_HDR_H } else { POPUP_HDR_BARE_H };
            let fit =
                (i32::from(flipper_gfx::theme::PANEL_H) - hdr - 2 * POPUP_BODY_PAD) / POPUP_ROW_H;
            total.min(fit.max(1) as usize)
        } else {
            total
        };
        let first = (self.popup_index + 1).saturating_sub(shown).min(total - shown);
        let title = match self.popup {
            Some(Popup::Gpio) => "GPIO Header".to_string(),
            _ => boot::display_name(&profile.name).replace(['[', ']'], ""),
        };
        let popup_w = {
            use flipper_gfx::font::{ROW_ACTIVE, TITLE};
            use flipper_gfx::theme::metric::{POPUP_MAX_W, POPUP_PAD_H, SIZE_GAP};

            let size_line = TITLE.text_width("Size:")
                + SIZE_GAP as u16
                + TITLE.text_width(&size_num)
                + if size_unit.is_empty() {
                    0
                } else {
                    SIZE_GAP as u16 + TITLE.text_width(&size_unit)
                };
            let name_line =
                POPUP_PAD_H as u16 + 14 + 4 + ROW_ACTIVE.text_width(&title) + POPUP_PAD_H as u16;
            // This page's values are its own two words; every other settings row can
            // hold what Config's spinners can.
            // The GPIO line's value is not a spinner's, so it is measured as it stands.
            let widest = if matches!(self.popup, Some(Popup::Gpio)) {
                TITLE.text_width("ON").max(TITLE.text_width("OFF"))
            } else {
                lines
                    .iter()
                    .filter(|l| l.kind == 2)
                    .map(|l| TITLE.text_width(&l.value))
                    .fold(widest_value(&profile), u16::max)
            };
            // The body is whichever of the two lists is showing. A settings row is its
            // name, a gap, the widest value it can hold and the chevrons either side --
            // the WIDEST, not the one showing, so spinning through a profile's kernels
            // does not resize the popup under the person doing the spinning. Same
            // reason the size line keeps a fixed slot while it is still a spinner.
            let mut body = 0u16;
            for line in &lines {
                let mut w = TITLE.text_width(&line.text);
                if line.kind == 2 && !line.value.is_empty() {
                    w += SIZE_GAP as u16 + widest + 2 * (SIZE_GAP as u16 + TITLE.text_width(">"));
                }
                body = body.max(w);
            }
            for line in &message {
                body = body.max(TITLE.text_width(line));
            }
            if !button.is_empty() {
                body = body.max(TITLE.text_width(&button));
            }
            let size_line = if show_size { size_line } else { 0 };
            let gutter =
                if shown < total { flipper_gfx::theme::metric::POPUP_GUTTER as u16 } else { 0 };
            let widest = size_line.max(name_line).max(body + 2 * POPUP_PAD_H as u16 + gutter);
            f32::from((widest + 12).min(POPUP_MAX_W as u16))
        };

        // Each shown row's offset, and what they come to: two pitches in one popup.
        let mut lines: Vec<PopupLine> = lines.into_iter().skip(first).take(shown).collect();
        let mut popup_body_h = 0.0f32;
        for line in &mut lines {
            line.y = popup_body_h;
            popup_body_h += line_h(line.kind);
        }

        View {
            rows,
            selected: self.selected,
            scroll,
            countdown,
            remaining,
            loading: self.pending,
            spin_frame: (frame % SPIN_FRAMES as u128) as i32,
            booting: self.booting.clone().unwrap_or_default(),
            going_down: self.rebooting,
            popup_open: self.popup.is_some(),
            popup_title: title,
            popup_icon,
            popup_lines: lines,
            popup_message: message,
            popup_button: button,
            size_num,
            size_unit,
            size_loading: !(self.space.is_some() || self.space_done),
            show_size,
            popup_w,
            popup_body_h,
            popup_scroll_total: total as i32,
            popup_scroll_visible: shown as i32,
            popup_scroll_offset: first as i32,
            // While loading, the slot is the widest spinner frame; once the value
            // lands it is the value's own width.
            size_slot_w: if self.space.is_some() || self.space_done {
                0.0
            } else {
                // The widest spinner frame, not an arbitrary character: the slot has
                // to hold every frame without the line reflowing between them.
                let w = ["-", "\\", "|", "/"]
                    .iter()
                    .map(|f| flipper_gfx::font::TITLE.text_width(f))
                    .max()
                    .unwrap_or(0);
                f32::from(w)
            },
            // Config on slot 2 and Edit on slot 4, which is where boot_menu.js puts
            // its two labels: the outer slots stay empty on this screen. Once a boot is
            // under way `key` answers nothing, so the labels go with it rather than
            // offer two presses that do not happen.
            buttons: if self.booting.is_some() {
                ["", "", "", "", ""]
            } else {
                ["", "View", "", "Edit", ""]
            },
            selected_size: self
                .measured
                .get(&(profile.dev.clone(), profile.name.clone()))
                .map(|space| size_parts(&space.unique)),
        }
    }
}

/// The gate a rename has to pass, the panel's and the terminal's alike.
///
/// A copy rather than a borrow: the profiles belong to the loop that owns the menu,
/// and the terminal's field checks on its own thread.
pub struct RenameRules {
    /// The profile being renamed, which is not a clash with itself.
    being: Profile,
    profiles: Vec<Profile>,
}

impl RenameRules {
    /// Why `text` will not do as the name, or empty when it will.
    pub fn check(&self, text: &str) -> String {
        rename_warning(text, &self.being, &self.profiles)
    }
}

/// A new name is checked as it is typed, against every profile listed.
impl crate::keyboard::Asking for BootMenu {
    fn warning(&self, text: &str) -> String {
        match &self.renaming {
            Some(name) => self.rename_rules(name).check(text),
            None => String::new(),
        }
    }
}

// ── How a profile reads ────────────────────────────────────────────────────────

/// Which icon a profile takes, keyed off its origin's base name and falling back
/// to its own. Minimal and No Graphics are what Basic was called before.
pub fn icon_key(name: &str, origin: &str) -> &'static str {
    let base = boot::origin_base(origin);
    for candidate in [base.as_str(), name] {
        let n = candidate.to_lowercase();
        if n.contains("basic") || n.contains("minimal") || n.contains("graphics") {
            return "basic";
        }
        if n.contains("desktop") {
            return "desktop";
        }
        if n.contains("router") {
            return "router";
        }
        if n.contains("media") || n.contains("tv") {
            return "media";
        }
    }
    ""
}

/// The status text: how long ago the profile was last booted.
///
/// Singular units, matching the mockup. Two sentinels: nothing at all for a
/// profile never booted, and `Running` for the one running now, because "used 0
/// minutes ago" is a strange way to say that.
pub fn used_ago(last_used: &str, now: std::time::SystemTime) -> String {
    match last_used {
        "" | "never" => return String::new(),
        "now" => return "Running".into(),
        _ => {}
    }
    let Some(then) = boot::parse_stamp(last_used) else {
        // Not a timestamp: show it verbatim rather than inventing one.
        return last_used.to_string();
    };
    let now_secs = now.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let secs = (now_secs - then).max(0);
    let plural =
        |n: i64, unit: &str| format!("Used {n} {unit}{} ago", if n == 1 { "" } else { "s" });
    if secs < 60 {
        return "Used just now".into();
    }
    let mins = secs / 60;
    if mins < 60 {
        return plural(mins, "min");
    }
    let hours = mins / 60;
    if hours < 24 {
        return plural(hours, "hour");
    }
    let days = hours / 24;
    if days < 30 {
        return plural(days, "day");
    }
    let months = days / 30;
    if months < 12 {
        return plural(months, "month");
    }
    plural(days / 365, "year")
}

/// Why the name being typed cannot be used, or empty when it can.
///
/// Shown under the field and used to gate saving, so both have one answer. A name
/// that resolves to what the profile is already called is allowed here and refused
/// later: retyping the same name is not an error, it just is not a rename.
pub fn rename_warning(text: &str, profile: &Profile, existing: &[Profile]) -> String {
    let dest = boot::rename_dest(profile, text);
    if dest.is_empty() {
        return "Name required".into();
    }
    if dest != profile.name && existing.iter().any(|p| p.name == dest) {
        return "Name already exists".into();
    }
    String::new()
}

/// The label to seed the Rename field with: dashes read as spaces, and a name
/// with no label offered whole.
pub fn profile_label(name: &str) -> String {
    if boot::obsolete_of(name).is_some() {
        return boot::display_name(name).replace(['[', ']'], "");
    }
    match boot::label_of(name) {
        Some(label) => label.replace('-', " "),
        None => name.trim_start_matches('@').to_string(),
    }
}

/// The actions offered for a profile.
///
/// Rename and Delete are only offered on a profile a user made. The booted one
/// cannot be renamed or deleted either, because `rename-profile` and
/// `delete-profile` refuse it and there is no point offering what will fail.
pub fn edit_actions(p: &Profile) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = if boot::is_user_profile(&p.name) {
        vec!["Rename", "Clone", "Factory Reset", "Delete", "Auto Start"]
    } else {
        vec!["Clone", "Factory Reset", "Auto Start"]
    };
    // The tools refuse both on the running profile.
    if p.booted {
        out.retain(|a| *a != "Delete" && *a != "Rename");
    }
    // Only the machine's own storage can be marked: what boots by itself is the first
    // entry there, and a card's own order says what that card would boot on its own
    // hardware. See `listing`.
    if p.medium != boot::Medium::Internal {
        out.retain(|a| *a != "Auto Start");
    }
    out
}

/// The Info popup's "Last used" line.
///
/// Longer than the row's version on purpose: the row has to fit beside a name, so
/// it says "Used 3 hours ago", while the popup has the width to give the relative
/// time and the timestamp it came from.
pub fn info_last_used(last_used: &str, now: std::time::SystemTime) -> String {
    match last_used {
        "now" => return "Running".into(),
        "" | "never" => return "never".into(),
        _ => {}
    }
    let rel = used_ago(last_used, now);
    match rel.strip_prefix("Used ") {
        Some(r) => format!("{r} ({last_used})"),
        None => last_used.to_string(),
    }
}

/// A size string split into its number and unit, for the popup's fixed slots.
///
/// The tools already format these ("3.5GB"), and reformatting would disagree with
/// what every other view of the same number says.
pub fn size_parts(s: &str) -> (String, String) {
    if s.is_empty() {
        return ("?".into(), String::new());
    }
    let split = s.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    if num.is_empty() {
        (s.to_string(), String::new())
    } else {
        (num.to_string(), unit.trim().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(version: &str) -> boot::Entry {
        boot::Entry { version: version.into(), ..Default::default() }
    }

    /// The Config screen opens on the kernel the machine is running, not on the one
    /// its profile would boot next. Installing a kernel writes its entry at rank 0,
    /// so the two differ on any machine that has taken an update.
    #[test]
    fn the_spinner_starts_on_the_running_kernel() {
        let updated = boot::Profile {
            booted: true,
            entries: vec![entry("7.3.0-new"), entry("7.2.0-running")],
            ..Default::default()
        };
        assert_eq!(kernel_base_of(&updated, "7.2.0-running"), 1);

        // Nothing installed since the boot: the running kernel is also the first.
        let settled = boot::Profile {
            booted: true,
            entries: vec![entry("7.2.0-running"), entry("7.1.0-old")],
            ..Default::default()
        };
        assert_eq!(kernel_base_of(&settled, "7.2.0-running"), 0);

        // Another profile's rows say nothing about this machine's kernel, even when
        // one of them happens to name it. Its own first entry is what it would boot.
        let other = boot::Profile {
            booted: false,
            entries: vec![entry("7.3.0-new"), entry("7.2.0-running")],
            ..Default::default()
        };
        assert_eq!(kernel_base_of(&other, "7.2.0-running"), 0);

        // Booted from an entry that has since been removed, and a kernel that could
        // not be read at all: the first entry either way rather than a panic.
        assert_eq!(kernel_base_of(&updated, "7.0.0-gone"), 0);
        assert_eq!(kernel_base_of(&updated, ""), 0);
    }

    fn on(dev: &str, entry: &str) -> Aim {
        Aim { dev: dev.into(), entry: entry.into() }
    }

    /// A load that loaded nothing has measured nothing.
    ///
    /// The marked profile is usually the running one, which the tool pivots into
    /// rather than kexecs, so `--arm` on it returns at once having put no image in
    /// the kernel. Reading that as "loading is cheap" would follow the cursor on a
    /// kernel where every real load costs 2.4s, which is the one case this whole
    /// measurement exists to avoid.
    #[test]
    fn a_load_that_loaded_nothing_proves_nothing() {
        assert_eq!(cheap_from(false, Duration::from_millis(40)), None);
        assert_eq!(cheap_from(false, Duration::from_secs(3)), None);
        // A real load, timed. Both figures are this board's own: an arm on a kernel
        // with the page table fix and one without, tool included.
        assert_eq!(cheap_from(true, Duration::from_millis(695)), Some(true));
        assert_eq!(cheap_from(true, Duration::from_millis(2749)), Some(false));
        // The threshold itself is a wide gap rather than a close call: the two
        // kernels this tells apart answer 0.70s and 2.77s.
        assert_eq!(cheap_from(true, LOAD_IS_CHEAP), Some(false));
        assert_eq!(cheap_from(true, LOAD_IS_CHEAP - Duration::from_millis(1)), Some(true));
    }

    /// The cursor is followed only where a load is cheap, which is measured rather
    /// than assumed: the same code runs on a kernel where a load costs 2.4s, and
    /// spending that on every row somebody walks past would make the list unusable.
    #[test]
    fn the_cursor_is_followed_only_where_loading_is_cheap() {
        let settled = ARM_SETTLE;
        let next = on("", "900-flipperos-Desktop-7.2.0");

        // Nothing timed yet: load once, because that is how a measurement is got,
        // and it is what the menu did before any of this.
        assert!(worth_arming(None, settled, None, &next));
        // Timed and slow: this kernel gets no more loads on a cursor move.
        assert!(!worth_arming(Some(false), settled, None, &next));
        // Timed and cheap.
        assert!(worth_arming(Some(true), settled, None, &next));
    }

    /// A walk down the list is not a queue of loads: the row has to be the one the
    /// cursor stopped on.
    #[test]
    fn a_row_passed_through_is_not_loaded() {
        let next = on("", "900-flipperos-Desktop-7.2.0");
        assert!(!worth_arming(Some(true), Duration::ZERO, None, &next));
        assert!(!worth_arming(Some(true), ARM_SETTLE - Duration::from_millis(1), None, &next));
        assert!(worth_arming(Some(true), ARM_SETTLE, None, &next));
    }

    /// What was last asked for is not asked for again: the kernel holds one image, so
    /// that syscall would throw away the image it then rebuilds. Coming back to a row
    /// is therefore free, and so is a re-read whose marker has not moved. Asked rather
    /// than held, because a profile the tool pivots into leaves nothing held and would
    /// otherwise be asked for on every tick the cursor sat on it.
    #[test]
    fn what_was_asked_for_is_not_asked_for_again() {
        let here = on("", "900-flipperos-Desktop-7.2.0");
        let elsewhere = on("", "600-flipperos-Minimal-7.2.0");
        // The same entry on another drive is another image, which is why a device is
        // half of the identity: entry ids repeat across filesystems written from one
        // image.
        let on_a_card = on("/dev/mmcblk1p3", "900-flipperos-Desktop-7.2.0");

        assert!(!worth_arming(Some(true), ARM_SETTLE, Some(&here), &here));
        assert!(worth_arming(Some(true), ARM_SETTLE, Some(&here), &elsewhere));
        assert!(worth_arming(Some(true), ARM_SETTLE, Some(&here), &on_a_card));
    }

    /// Changing what an entry boots throws away the image loaded from it.
    ///
    /// The identity is the drive and the entry id, and setting the video out changes
    /// neither: the file it names now boots something else. Without this the menu
    /// would keep an image built before the change and hand over to it, which is the
    /// same boot the change was meant to alter.
    #[test]
    fn a_change_discards_what_was_loaded() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        let aim = on("", "900-flipperos-Desktop-7.2.0");
        menu.asked = Some(aim.clone());
        menu.holding = true;
        menu.cheap = Some(true);
        assert!(menu.holds_an_arm());

        menu.discard_arm();
        assert!(!menu.holds_an_arm(), "an image survived the change");
        assert_eq!(menu.asked, None, "the same entry would not be loaded again");
        // What was learned about the kernel is not forgotten: a load's cost does not
        // change because a setting did.
        assert_eq!(menu.cheap, Some(true));
        // And the row under the cursor is loadable again straight away.
        assert!(worth_arming(menu.cheap, ARM_SETTLE, menu.asked.as_ref(), &aim));
    }

    fn failed(name: &str) -> boot::Profile {
        boot::Profile {
            name: name.into(),
            entries: vec![boot::Entry { tries: Some(0), ..entry("7.3.0") }],
            ..Default::default()
        }
    }

    /// Auto Start on a failed profile says why not instead of moving the digit, which
    /// would leave it sorting last and something else booting by itself.
    #[test]
    fn auto_start_refuses_a_failed_profile() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        menu.profiles = vec![failed("@Desktop")];
        let at = edit_actions(&menu.profiles[0]).iter().position(|a| *a == "Auto Start");
        menu.popup_index = at.expect("Auto Start is offered");

        menu.popup_key(Popup::Edit, FlipperKey::Ok);
        assert!(
            matches!(&menu.popup, Some(Popup::Said(m)) if m == AUTO_START_FAILED),
            "nothing was said"
        );
        assert_eq!(menu.view().popup_message, ["Last boot failed", "Boot it once first"]);
    }

    /// A tool's error is one long line; the popup wraps it inside the widest frame.
    #[test]
    fn a_long_error_wraps_inside_the_popup() {
        use flipper_gfx::theme::metric::{POPUP_MAX_W, POPUP_PAD_H};
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        menu.profiles = vec![failed("@Basic__Basic-clone__")];
        menu.popup = Some(Popup::Said(
            "Refusing to rename the currently booted profile (@Basic__Basic-clone__); \
             boot into another profile first"
                .into(),
        ));
        let view = menu.view();
        assert!(view.popup_message.len() > 1, "{:?}", view.popup_message);
        for line in &view.popup_message {
            assert!(flipper_gfx::font::tw(line) <= POPUP_MAX_W - 12 - 2 * POPUP_PAD_H, "{line}");
        }
        assert!(!view.popup_message.concat().contains(".."), "{:?}", view.popup_message);
    }

    /// A failed row says so, and keeps saying so on a name too long to sit beside it.
    /// What it was last used stays available to whoever has the room to show it.
    #[test]
    fn a_failed_row_is_marked_whatever_its_name() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        let long = "@Desktop__A-Very-Long-Name-For-A-Profile-That-Was-Cloned__";
        menu.profiles = vec![failed("@Desktop"), failed(long)];
        let rows = menu.view().rows;

        assert_eq!(rows[0].status, FAILED);
        assert_eq!(rows[0].label, boot::display_name("@Desktop"));
        assert_eq!(rows[1].status, FAILED);
        assert!(rows[1].label.ends_with(".."), "{}", rows[1].label);
        assert!(status_fits(&rows[1].label, FAILED, false, boot::Medium::Internal));
        assert_eq!(rows[1].last_used, used_ago("", std::time::SystemTime::now()));
    }

    fn config(menu: &mut BootMenu, line: usize) -> Option<Profile> {
        menu.popup = Some(Popup::Config);
        menu.popup_index = line;
        Some(boot::Profile {
            entries: vec![entry("7.3.0-new"), entry("7.2.0-old")],
            ..Default::default()
        })
    }

    /// Moving between Config's lines writes nothing and closes nothing. Saving on
    /// leaving a line swapped the screen for the saving popup, which then closed, so
    /// a person who changed the kernel and pressed Down was thrown out to the list.
    #[test]
    fn config_keeps_its_picks_while_the_cursor_moves() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        let profile = config(&mut menu, CONFIG_KERNEL);
        menu.config_key(FlipperKey::Right, &profile);
        assert_eq!(menu.kernel_pick, Some(1));

        menu.config_key(FlipperKey::Down, &profile);
        assert!(matches!(menu.popup, Some(Popup::Config)), "Down left Config");
        assert_eq!(menu.popup_index, CONFIG_RAM);
        assert_eq!(menu.kernel_pick, Some(1), "the pick was dropped on the way past");

        // Left from all of it is one step less; Swap keeps its own pick.
        menu.config_key(FlipperKey::Left, &profile);
        menu.config_key(FlipperKey::Down, &profile);
        menu.config_key(FlipperKey::Right, &profile);
        assert_eq!((menu.ram_pick, menu.swap_pick), (Some(boot::RAM_ALL - 1), Some(1)));

        // Down from the last line wraps to the first.
        menu.config_key(FlipperKey::Down, &profile);
        assert_eq!(menu.popup_index, 0);

        menu.popup_index = CONFIG_VIDEO;
        menu.config_key(FlipperKey::Right, &profile);
        menu.config_key(FlipperKey::Up, &profile);
        assert!(matches!(menu.popup, Some(Popup::Config)), "Up left Config");
        assert_eq!(menu.video_pick, Some(1));

        // OK on a spinner saves nothing either: that happens on the way out.
        menu.popup_index = CONFIG_KERNEL;
        menu.config_key(FlipperKey::Ok, &profile);
        assert!(matches!(menu.popup, Some(Popup::Config)), "OK left Config");
        assert_eq!((menu.kernel_pick, menu.video_pick), (Some(1), Some(1)));
    }

    /// OK on Config's GPIO line opens the GPIO header page, and Back from it returns to
    /// Config on the same line, with nothing saved yet.
    #[test]
    fn gpio_opens_from_config_and_goes_back_to_it() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        let profile = config(&mut menu, CONFIG_GPIO);
        menu.config_key(FlipperKey::Ok, &profile);
        assert!(matches!(menu.popup, Some(Popup::Gpio)), "OK did not open the GPIO page");
        assert_eq!(menu.popup_index, 0);
        menu.gpio_key(FlipperKey::Right, &profile);
        menu.gpio_key(FlipperKey::Back, &profile);
        assert!(matches!(menu.popup, Some(Popup::Config)), "Back did not return to Config");
        assert_eq!(menu.popup_index, CONFIG_GPIO);
        assert!(menu.gpio_pick.is_some(), "the choice was dropped on the way back");
    }

    /// Right turns a bus on, Left turns it off, OK flips it, and a bus whose pins
    /// another holds stays off and drops the chevron that would turn it on.
    #[test]
    fn gpio_buses_toggle_and_a_clash_stays_off() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        let profile = config(&mut menu, CONFIG_GPIO);
        menu.profiles = profile.clone().into_iter().collect();
        menu.pending = false;
        menu.popup = Some(Popup::Gpio);
        let at = |label: &str| boot::GPIO_HEADER.iter().position(|(_, l, _)| *l == label).unwrap();
        let line = |menu: &BootMenu, i: usize| {
            let view = menu.view();
            let l = &view.popup_lines[i];
            (l.value.clone(), l.at_start, l.at_end)
        };

        menu.popup_index = at("UART6");
        menu.gpio_key(FlipperKey::Right, &profile);
        assert_eq!(line(&menu, at("UART6")), ("ON".into(), false, true));
        menu.popup_index = at("I2C4");
        menu.gpio_key(FlipperKey::Right, &profile);
        assert_eq!(line(&menu, at("I2C4")), ("OFF".into(), true, true), "I2C4 went on over UART6");

        menu.popup_index = at("UART6");
        menu.gpio_key(FlipperKey::Ok, &profile);
        assert_eq!(line(&menu, at("UART6")).0, "OFF", "OK did not flip it");
        menu.popup_index = at("I2C4");
        menu.gpio_key(FlipperKey::Ok, &profile);
        assert_eq!(line(&menu, at("I2C4")).0, "ON", "freed pins stayed taken");

        let view = menu.view();
        assert_eq!(view.popup_title, "GPIO Header");
        assert_eq!(view.popup_scroll_total as usize, boot::GPIO_HEADER.len());
        assert_eq!(view.popup_lines[at("UART6")].text, "UART6 TX A4, RX A6");
        assert_eq!(view.popup_lines[at("PWM2 ch4")].text, "PWM2 ch4 A3");
    }

    /// Config's GPIO line names the buses that are on, with the PWM channels folded
    /// into runs, and says Off when none is.
    #[test]
    fn the_gpio_line_summarises_what_is_on() {
        let on = |labels: &[&str]| -> Vec<bool> {
            boot::GPIO_HEADER.iter().map(|(_, l, _)| labels.contains(l)).collect()
        };
        assert_eq!(gpio_summary(&on(&[])), "Off");
        assert_eq!(gpio_summary(&on(&["UART5", "PWM2 ch5"])), "UART5, PWM2 ch5");
        assert_eq!(gpio_summary(&on(&["PWM2 ch4", "PWM2 ch6"])), "PWM2 ch4, ch6");
        assert_eq!(gpio_summary(&on(&["PWM2 ch4", "PWM2 ch5", "PWM2 ch7"])), "PWM2 ch4-5, ch7");
        let full = ["UART5", "UART6", "I2C3", "PWM2 ch4", "PWM2 ch5", "PWM2 ch6", "PWM2 ch7"];
        assert_eq!(gpio_summary(&on(&full)), "UART5, UART6, I2C3, PWM2 ch4-7");

        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        let profile = config(&mut menu, CONFIG_GPIO);
        menu.profiles = profile.clone().into_iter().collect();
        menu.pending = false;
        assert_eq!(menu.view().popup_lines[CONFIG_GPIO].value, "Off");
        menu.gpio_pick = Some(on(&["I2C4"]));
        let line = &menu.view().popup_lines[CONFIG_GPIO];
        assert_eq!((line.value.as_str(), line.at_start, line.at_end), ("I2C4", true, true));
    }

    /// Rows that do not fit under the band scroll: the GPIO header page shows the
    /// window the cursor is in, and Config, which fits, shows every line unscrolled.
    #[test]
    fn a_popup_too_tall_for_the_panel_scrolls() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        let profile = config(&mut menu, CONFIG_GPIO);
        menu.profiles = profile.clone().into_iter().collect();
        menu.pending = false;

        let view = menu.view();
        assert_eq!((view.popup_scroll_total, view.popup_scroll_offset), (7, 0));
        assert_eq!(view.popup_scroll_visible, 7, "Config no longer fits");

        menu.popup = Some(Popup::Gpio);
        menu.popup_index = 0;
        let view = menu.view();
        let total = boot::GPIO_HEADER.len() as i32;
        assert_eq!((view.popup_scroll_total, view.popup_scroll_visible), (total, 7));
        assert_eq!(view.popup_lines.len(), 7);
        assert!(view.popup_lines[0].selected);

        menu.popup_index = boot::GPIO_HEADER.len() - 1;
        let view = menu.view();
        assert_eq!(view.popup_scroll_offset, total - 7, "the last row is out of the window");
        assert!(view.popup_lines[6].selected);
        assert_eq!(view.popup_lines[6].text, "PWM2 ch7 B3");
    }

    /// The spinners stop at their ends rather than wrapping, and the line at an end
    /// drops the chevron that points past it.
    #[test]
    fn config_spinners_stop_at_their_ends() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        let profile = config(&mut menu, CONFIG_SWAP);
        menu.profiles = profile.clone().into_iter().collect();
        menu.pending = false;
        let swap_line = |menu: &BootMenu| {
            let view = menu.view();
            let l = &view.popup_lines[CONFIG_SWAP];
            (l.value.clone(), l.at_start, l.at_end)
        };

        menu.config_key(FlipperKey::Left, &profile);
        assert_eq!(swap_line(&menu), ("Off".into(), true, false), "Left at the start wrapped");
        for _ in 0..boot::SWAP.len() + 1 {
            menu.config_key(FlipperKey::Right, &profile);
        }
        assert_eq!(swap_line(&menu), ("ZSwap".into(), false, true), "Right at the end wrapped");

        menu.popup_index = CONFIG_RAM;
        menu.config_key(FlipperKey::Right, &profile);
        assert_eq!(menu.ram_pick, Some(boot::RAM_ALL), "8 GB is the most there is");
    }

    /// Back with nothing changed goes up to View, which opened Config. A spinner
    /// turned and turned back is nothing changed: there is nothing to save.
    #[test]
    fn config_with_nothing_changed_goes_back_to_view() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        let profile = config(&mut menu, CONFIG_KERNEL);
        menu.config_key(FlipperKey::Back, &profile);
        assert!(matches!(menu.popup, Some(Popup::View)));

        let profile = config(&mut menu, CONFIG_KERNEL);
        menu.config_key(FlipperKey::Right, &profile);
        menu.config_key(FlipperKey::Left, &profile);
        menu.popup_index = CONFIG_SWAP;
        menu.config_key(FlipperKey::Right, &profile);
        menu.config_key(FlipperKey::Left, &profile);
        menu.config_key(FlipperKey::Back, &profile);
        assert!(matches!(menu.popup, Some(Popup::View)), "a round trip was saved");
        assert_eq!((menu.kernel_pick, menu.video_pick), (None, None));
        assert_eq!((menu.ram_pick, menu.swap_pick), (None, None));
    }

    /// An image is remembered until something unloads it.
    ///
    /// A re-read used to clear the flag that said one was held, which let a menu
    /// close without discarding what it had loaded. A device found with
    /// /sys/kernel/kexec_loaded still 1 from an earlier session is what that leaves.
    #[test]
    fn a_reread_does_not_forget_a_loaded_image() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        // Nothing has been loaded, so there is nothing to discard.
        assert!(!menu.holds_an_arm());

        menu.asked = Some(on("", "900-flipperos-Desktop-7.2.0"));
        menu.holding = true;
        assert!(menu.holds_an_arm());

        // The drives changed and the list is being read again. The kernel still holds
        // the image either way.
        menu.reread();
        assert!(menu.holds_an_arm(), "a re-read forgot an image the kernel is still holding");
    }

    fn bootable(name: &str) -> boot::Profile {
        boot::Profile {
            name: name.into(),
            dev: "/dev/ufs".into(),
            entries: vec![boot::Entry { id: format!("900-{name}"), ..entry("7.3.0") }],
            ..Default::default()
        }
    }

    fn listed(menu: &mut BootMenu, profiles: Vec<boot::Profile>) {
        menu.answer(Answer::Listing(Listing { profiles, first: Some(0), hidden: 0 }));
    }

    /// Opening asks for the list and nothing else, and the list landing asks for the
    /// marked profile's image: the countdown's boot is the one worth having ready.
    #[test]
    fn the_list_is_asked_for_and_its_answer_arms_the_marked_profile() {
        let mut menu = BootMenu::open(4, AutoStart::Countdown, Kernels::Modern, "");
        assert_eq!(menu.take_requests(), [Request::Listing(Kernels::Modern)]);
        assert!(menu.view().loading);

        listed(&mut menu, vec![bootable("@Desktop"), bootable("@Basic")]);
        assert!(!menu.view().loading);
        assert_eq!(menu.take_requests(), [Request::Arm(bootable("@Desktop"))]);
        assert!(menu.holds_an_arm(), "an arm in flight is one to discard on the way out");
        assert!(menu.started.is_some(), "the countdown did not start");
    }

    /// A list read again replaces the one in flight, and an answer nobody is waiting
    /// for any more changes nothing.
    #[test]
    fn an_answer_nobody_waits_for_is_dropped() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        listed(&mut menu, vec![bootable("@Desktop")]);
        menu.take_requests();
        listed(&mut menu, vec![bootable("@Desktop"), bootable("@Basic")]);
        assert_eq!(menu.profiles().len(), 1);
        assert!(menu.take_requests().is_empty());

        menu.answer(Answer::Done(Err("late".into())));
        assert!(!menu.popup_open(), "an action nobody started opened a popup");
    }

    /// A boot of the entry being loaded waits for that load instead of starting
    /// another behind it, and the load's own answer no longer matters.
    #[test]
    fn a_boot_waits_for_the_arm_of_its_own_entry() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        listed(&mut menu, vec![bootable("@Desktop"), bootable("@Basic")]);
        menu.take_requests();

        menu.key(KeyEvent { key: FlipperKey::Ok, down: true });
        assert_eq!(
            menu.take_requests(),
            [Request::Boot { profile: bootable("@Desktop"), wait_arm: true }]
        );
        assert!(!menu.holds_an_arm(), "the image a boot is about to use was to be discarded");
        assert!(!menu.can_leave());

        // Another row: the load in flight is for something else and is not waited for.
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        listed(&mut menu, vec![bootable("@Desktop"), bootable("@Basic")]);
        menu.take_requests();
        menu.key(KeyEvent { key: FlipperKey::Down, down: true });
        menu.key(KeyEvent { key: FlipperKey::Ok, down: true });
        assert_eq!(
            menu.take_requests(),
            [Request::Boot { profile: bootable("@Basic"), wait_arm: false }]
        );

        // Refused: said, and the menu is usable again.
        menu.answer(Answer::Booted(Err("no kernel".into())));
        assert_eq!(menu.view().popup_message, ["no kernel"]);
        assert!(menu.can_leave());
    }

    /// A factory reset that needs a reboot asks for one and says the machine is going
    /// down; a refusal says so and reads the list again.
    #[test]
    fn a_reset_reboots_and_a_refusal_is_said() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        listed(&mut menu, vec![bootable("@Desktop")]);
        menu.take_requests();
        menu.start_action("Factory Reset", &Some(bootable("@Desktop")));
        assert_eq!(
            menu.take_requests(),
            [Request::Act(Action::FactoryReset(bootable("@Desktop")))]
        );
        assert!(!menu.can_leave());

        menu.answer(Answer::Done(Ok(true)));
        assert!(menu.view().going_down);
        assert_eq!(menu.take_requests(), [Request::Reboot, Request::Disarm]);

        menu.answer(Answer::RebootRefused("inhibited".into()));
        assert!(!menu.view().going_down);
        assert_eq!(menu.view().popup_message, ["Reboot refused"]);
        assert_eq!(menu.take_requests(), [Request::Listing(Kernels::Modern)]);
    }

    /// A size is kept by drive and profile, so View asks for it once; one landing
    /// for another profile is kept without being shown.
    #[test]
    fn a_size_is_asked_for_once() {
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        listed(&mut menu, vec![bootable("@Desktop"), bootable("@Basic")]);
        menu.take_requests();
        menu.key(KeyEvent { key: FlipperKey::View, down: true });
        let ask = Request::Space { dev: "/dev/ufs".into(), name: "@Desktop".into() };
        assert_eq!(menu.take_requests(), [ask]);
        assert!(menu.view().size_loading);

        let space =
            Space { unique: "4.2GB".into(), referenced: "4.0GB".into(), total: "8.0GB".into() };
        menu.answer(Answer::Space {
            dev: "/dev/ufs".into(),
            name: "@Basic".into(),
            space: Some(space.clone()),
        });
        assert!(menu.view().size_loading, "another profile's size was shown");
        menu.answer(Answer::Space {
            dev: "/dev/ufs".into(),
            name: "@Desktop".into(),
            space: Some(space),
        });
        assert!(!menu.view().size_loading);

        menu.key(KeyEvent { key: FlipperKey::Back, down: true });
        menu.key(KeyEvent { key: FlipperKey::View, down: true });
        assert!(menu.take_requests().is_empty(), "a measured size was asked for again");
        assert!(!menu.view().size_loading);
    }

    /// A rename asks the keyboard, judges the name as it is typed, and takes the
    /// answer without the caller having to say whose it is.
    #[test]
    fn a_rename_takes_its_answer_back() {
        use crate::keyboard::Asking;
        let mut menu = BootMenu::open(4, AutoStart::Off, Kernels::Modern, "");
        listed(&mut menu, vec![bootable("@Basic__Work__"), bootable("@Basic__Play__")]);
        menu.take_requests();
        menu.key(KeyEvent { key: FlipperKey::Edit, down: true });
        let rename = edit_actions(&menu.profiles[0]).iter().position(|a| *a == "Rename");
        menu.popup_index = rename.expect("Rename is offered");
        assert!(matches!(
            menu.key(KeyEvent { key: FlipperKey::Ok, down: true }),
            Outcome::Rename { name, .. } if name == "@Basic__Work__"
        ));

        assert!(!menu.warning("Play").is_empty(), "a clash with Play was allowed");
        assert!(menu.warning("Rest").is_empty());
        menu.typed(Some("Rest"));
        assert!(matches!(
            menu.take_requests().as_slice(),
            [Request::Act(Action::Rename { from, .. })] if from == "@Basic__Work__"
        ));
        menu.typed(Some("Again"));
        assert!(menu.take_requests().is_empty(), "a rename nobody asked for");
    }

    /// The icon follows the origin's base name, not the profile's own.
    ///
    /// A clone called "[My Games]" carries no hint of what it came from, so keying
    /// off its own name would give every clone the fallback icon.
    #[test]
    fn the_icon_follows_the_origin() {
        assert_eq!(icon_key("@Desktop__My-Games__", "@Desktop_968_stock"), "desktop");
        assert_eq!(icon_key("@Basic", "@Basic_968_stock"), "basic");
        assert_eq!(icon_key("@Desktop-Computer", "@Desktop-Computer_968_stock"), "desktop");
        assert_eq!(icon_key("@TV-Media-Box", "@TV-Media-Box_968_stock"), "media");
        assert_eq!(icon_key("@Router", "@Router_968_stock"), "router");
        // What Basic was called before.
        assert_eq!(icon_key("@Minimal", "@Minimal_968_stock"), "basic");
        assert_eq!(icon_key("@No-Graphics", "@No-Graphics_968_stock"), "basic");
        // No origin at all: fall back to the name.
        assert_eq!(icon_key("@Router", ""), "router");
        assert_eq!(icon_key("@Whatever", ""), "");
    }

    /// The two sentinels, then relative time in singular units.
    #[test]
    fn used_ago_reads_as_a_person_would_say_it() {
        let at = |s: &str| {
            std::time::UNIX_EPOCH
                + std::time::Duration::from_secs(boot::parse_stamp(s).expect("parseable") as u64)
        };
        let now = at("2026-08-20 12:00:00");

        assert_eq!(used_ago("never", now), "");
        assert_eq!(used_ago("", now), "");
        assert_eq!(used_ago("now", now), "Running");
        assert_eq!(used_ago("2026-08-20 11:59:30", now), "Used just now");
        assert_eq!(used_ago("2026-08-20 11:59:00", now), "Used 1 min ago");
        assert_eq!(used_ago("2026-08-20 11:00:00", now), "Used 1 hour ago");
        assert_eq!(used_ago("2026-08-20 09:00:00", now), "Used 3 hours ago");
        assert_eq!(used_ago("2026-08-18 12:00:00", now), "Used 2 days ago");
        assert_eq!(used_ago("2026-06-01 12:00:00", now), "Used 2 months ago");
        // Not a timestamp: shown verbatim rather than turned into a wrong duration.
        assert_eq!(used_ago("yesterday", now), "yesterday");
    }

    /// The Rename field is seeded with the label, obsolete build and all.
    #[test]
    fn rename_is_seeded_with_the_label() {
        assert_eq!(profile_label("@TV-Media-Box__movie-night__"), "movie night");
        assert_eq!(
            profile_label("@Desktop__Desktop-clone__-obsolete-1230"),
            "Desktop clone obsolete 1230"
        );
    }

    /// A factory profile cannot be renamed or deleted, and the booted one cannot be
    /// deleted at all.
    ///
    /// Offering an action the tool refuses is worse than not offering it: the user
    /// presses it, waits, and gets an error that was predictable.
    #[test]
    fn the_actions_offered_depend_on_the_profile() {
        let factory = boot::Profile {
            name: "@Minimal".into(),
            origin: "@Minimal_968_stock".into(),
            ..Default::default()
        };
        assert_eq!(
            edit_actions(&factory),
            ["Clone", "Factory Reset", "Auto Start"],
            "a factory profile's name ties it to its stock"
        );

        let user = boot::Profile {
            name: "@Desktop__My-Games__".into(),
            origin: "@Desktop_968_stock".into(),
            ..Default::default()
        };
        assert_eq!(
            edit_actions(&user),
            ["Rename", "Clone", "Factory Reset", "Delete", "Auto Start"]
        );

        let booted = boot::Profile { booted: true, ..user.clone() };
        assert!(
            !edit_actions(&booted).contains(&"Delete"),
            "delete-profile refuses the running profile"
        );
        assert!(
            !edit_actions(&booted).contains(&"Rename"),
            "rename-profile refuses the running profile"
        );
    }

    /// Rename and Delete are only offered on a profile a user made, which is the one
    /// the list shows in brackets.
    ///
    /// The names are the ones that were wrong on the device: an image whose name does
    /// not match its origin base is still an image, not something to rename or delete.
    #[test]
    fn only_a_user_profile_may_be_renamed_or_deleted() {
        let profile = |name: &str, origin: &str| boot::Profile {
            name: name.into(),
            origin: origin.into(),
            ..Default::default()
        };
        assert_eq!(
            edit_actions(&profile("@Minimal", "@Minimal_968_stock")),
            ["Clone", "Factory Reset", "Auto Start"]
        );
        // An image made outside this menu. No brackets in the list, so no Rename and
        // no Delete either, even though its name differs from the base.
        assert_eq!(
            edit_actions(&profile("@Desktop_Computer", "@Desktop_968_stock")),
            ["Clone", "Factory Reset", "Auto Start"]
        );
        assert_eq!(
            edit_actions(&profile(
                "@TV-Media-Box__TV-Media-Box-clone__",
                "@TV-Media-Box_968_stock"
            )),
            ["Rename", "Clone", "Factory Reset", "Delete", "Auto Start"]
        );
    }

    /// Auto Start is not offered for a card's profile, and everything else still is.
    #[test]
    fn a_cards_profile_cannot_be_marked() {
        let mut p = boot::Profile { name: "@Minimal".into(), ..Default::default() };
        assert!(edit_actions(&p).contains(&"Auto Start"));
        p.medium = boot::Medium::Sd;
        let actions = edit_actions(&p);
        assert!(!actions.contains(&"Auto Start"), "got {actions:?}");
        assert!(actions.contains(&"Clone"), "the rest are unaffected: {actions:?}");
    }
}
