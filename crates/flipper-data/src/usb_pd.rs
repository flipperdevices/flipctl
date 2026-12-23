//! The USB-C port's power delivery: the capability sets it can offer, and which
//! one is in effect.

use std::path::PathBuf;

/// Above this a set outruns the battery's cooling: 18W is what the device tree
/// derates every voltage to so that the pack runs empty before it gets too hot.
pub const SUSTAINED_MW: u32 = 18_000;

/// One fixed supply a set offers.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Pdo {
    pub mv: u32,
    pub ma: u32,
}

impl Pdo {
    pub fn mw(self) -> u32 {
        self.mv * self.ma / 1000
    }
}

/// One capability set: its name in sysfs and the fixed supplies it offers as a
/// source. Variable supplies are left out, since the fixed ones already reach
/// the same voltages at the same or higher current.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Set {
    pub name: String,
    pub pdos: Vec<Pdo>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Role {
    Source,
    Sink,
}

/// What is plugged in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Partner {
    /// It negotiated a PD contract. Without one it only ever sees 5V, whatever
    /// set is selected, so there is nothing to ask about.
    pub pd: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub path: PathBuf,
    pub sets: Vec<Set>,
    /// Index into `sets`.
    pub selected: usize,
    pub role: Role,
    pub partner: Option<Partner>,
}

impl Port {
    /// Whether to ask which set to offer: a PD partner the Flipper is powering.
    pub fn worth_asking(&self) -> bool {
        self.role == Role::Source && self.partner.as_ref().is_some_and(|p| p.pd)
    }

    /// The Flipper is powering whatever is plugged in.
    pub fn powering(&self) -> bool {
        self.role == Role::Source && self.partner.is_some()
    }
}

/// An answer to `usb_power::choice`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pick {
    Charge,
    /// Give power, offering the set of this name.
    Out(String),
}

impl Set {
    /// The supply that delivers the most power, and the highest voltage of those:
    /// what the set is good for, in one entry.
    pub fn best(&self) -> Option<Pdo> {
        self.pdos.iter().copied().max_by_key(|p| (p.mw(), p.mv))
    }

    /// Nothing above 5V.
    pub fn five_volt_only(&self) -> bool {
        self.pdos.iter().all(|p| p.mv <= 5000)
    }
}
