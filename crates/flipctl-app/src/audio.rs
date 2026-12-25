//! The audio device selectors, kept up to date from the sound server.
//!
//! `Audio` holds an output selector and an input selector, the two rows an app
//! draws with `AudioOutput` and `AudioInput` from `@flipctl/audio.slint`. A thread
//! is parked on the sound server and lists its sinks and sources again whenever one
//! comes, goes or changes, a plug in the jack included; the app calls `poll` once a
//! turn and moves its stream when it says the choice changed. Nothing is polled.
//!
//! The server is spoken to over the PulseAudio socket flipctl links into an app's
//! runtime directory when its manifest says `audio`, with the pure-Rust `pulseaudio`
//! crate, so nothing has to be installed on the device.

use std::ffi::CString;
use std::io::{self, BufReader};
use std::os::unix::net::UnixStream;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use pulseaudio::protocol::{self, Command, CommandReply, SubscriptionMask};

pub use flipper_vmodel::audio::*;

/// How long the events have to stop for before the devices are listed again: one
/// card coming up is a burst of them, and it is answered with one listing.
const SETTLE: Duration = Duration::from_millis(250);

/// The sink flipctl pinned the app to, or the codec's speaker when run by hand.
pub fn pinned() -> String {
    std::env::var("PULSE_SINK").unwrap_or_else(|_| PINNED.to_string())
}

/// What the sound server lists, as `(name, description)` pairs.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Listed {
    pub sinks: Vec<(String, String)>,
    pub sources: Vec<(String, String)>,
}

/// Which of the two choices a new listing changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    pub output: bool,
    pub input: bool,
}

/// The two selectors and the listings that feed them.
pub struct Audio {
    pub output: Selector,
    pub input: Selector,
    pinned: String,
    listings: Option<Receiver<Listed>>,
}

impl Audio {
    /// Start watching the sound server. Both selectors are empty until it answers,
    /// which happens off the thread that draws.
    pub fn watch() -> Self {
        Self { listings: Some(watch()), ..Self::idle() }
    }

    /// Selectors that nothing feeds but `apply`: for an app's tests, which owe
    /// nothing to the machine's sound server.
    pub fn idle() -> Self {
        Self {
            output: Selector::default(),
            input: Selector::default(),
            pinned: pinned(),
            listings: None,
        }
    }

    /// Take the newest listing, if there is one.
    pub fn poll(&mut self) -> Changed {
        match self.listings.as_ref().and_then(|rx| rx.try_iter().last()) {
            Some(listed) => self.apply(&listed),
            None => Changed::default(),
        }
    }

    /// A listing, as `poll` takes it.
    pub fn apply(&mut self, listed: &Listed) -> Changed {
        Changed {
            output: self.output.update(outputs(&listed.sinks, &self.pinned)),
            input: self.input.update(inputs(&listed.sources, &listed.sinks, &self.pinned)),
        }
    }

    /// The sink the app plays on: the chosen output, or the pinned sink until the
    /// outputs are known. Always named, never left to the server's default, which
    /// is often a display.
    pub fn sink(&self) -> String {
        self.output.current().map_or_else(|| self.pinned.clone(), |d| d.name.clone())
    }

    /// The source the app records from, once the inputs are known.
    pub fn source(&self) -> Option<String> {
        self.input.current().map(|d| d.name.clone())
    }
}

/// Every listing from now on, for as long as the receiver is kept.
fn watch() -> Receiver<Listed> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("audio devices".into())
        .spawn(move || {
            let _ = run(&tx);
        })
        .expect("spawn audio devices");
    rx
}

fn run(tx: &Sender<Listed>) -> io::Result<()> {
    let mut lister = Conn::open()?;
    let mut last = lister.listed()?;
    if tx.send(last.clone()).is_err() {
        return Ok(());
    }

    // A second connection for the events, since the lister's replies would arrive
    // between them on one.
    let mut events = Conn::open()?;
    events.act(&Command::Subscribe(SubscriptionMask::SINK | SubscriptionMask::SOURCE))?;
    let (heard, wait) = mpsc::channel();
    std::thread::Builder::new()
        .name("audio events".into())
        .spawn(move || {
            while let Ok((_, msg)) =
                protocol::read_command_message(&mut events.sock, events.version)
            {
                if matches!(msg, Command::SubscribeEvent(_)) && heard.send(()).is_err() {
                    return;
                }
            }
        })
        .expect("spawn audio events");

    while wait.recv().is_ok() {
        while wait.recv_timeout(SETTLE).is_ok() {}
        let now = lister.listed()?;
        if now != last {
            if tx.send(now.clone()).is_err() {
                break;
            }
            last = now;
        }
    }
    Ok(())
}

/// One authenticated connection to the sound server.
struct Conn {
    sock: BufReader<UnixStream>,
    version: u16,
    seq: u32,
}

impl Conn {
    fn open() -> io::Result<Self> {
        let path = pulseaudio::socket_path_from_env()
            .ok_or_else(|| io::Error::other("no sound server"))?;
        let mut conn = Self {
            sock: BufReader::new(UnixStream::connect(path)?),
            version: protocol::MAX_VERSION,
            seq: 0,
        };
        let cookie = pulseaudio::cookie_path_from_env()
            .and_then(|p| std::fs::read(p).ok())
            .unwrap_or_default();
        let auth: protocol::AuthReply = conn.ask(&Command::Auth(protocol::AuthParams {
            version: protocol::MAX_VERSION,
            supports_shm: false,
            supports_memfd: false,
            cookie,
        }))?;
        conn.version = conn.version.min(auth.version);
        let mut props = protocol::Props::new();
        props.set(
            protocol::Prop::ApplicationName,
            CString::new("flipctl audio devices").unwrap_or_default(),
        );
        let _: protocol::SetClientNameReply = conn.ask(&Command::SetClientName(props))?;
        Ok(conn)
    }

    fn send(&mut self, command: &Command) -> io::Result<()> {
        self.seq += 1;
        protocol::write_command_message(self.sock.get_mut(), self.seq, command, self.version)
            .map_err(err)
    }

    fn ask<R: CommandReply>(&mut self, command: &Command) -> io::Result<R> {
        self.send(command)?;
        let (_, reply) =
            protocol::read_reply_message::<R>(&mut self.sock, self.version).map_err(err)?;
        Ok(reply)
    }

    fn act(&mut self, command: &Command) -> io::Result<()> {
        self.send(command)?;
        protocol::read_ack_message(&mut self.sock).map(drop).map_err(err)
    }

    fn listed(&mut self) -> io::Result<Listed> {
        let sinks: protocol::SinkInfoList = self.ask(&Command::GetSinkInfoList)?;
        let sources: protocol::SourceInfoList = self.ask(&Command::GetSourceInfoList)?;
        let pair = |name: &std::ffi::CStr, description: Option<&std::ffi::CStr>| {
            let name = name.to_string_lossy().into_owned();
            let description =
                description.map_or_else(|| name.clone(), |d| d.to_string_lossy().into_owned());
            (name, description)
        };
        Ok(Listed {
            sinks: sinks.iter().map(|s| pair(&s.name, s.description.as_deref())).collect(),
            sources: sources.iter().map(|s| pair(&s.name, s.description.as_deref())).collect(),
        })
    }
}

fn err(e: protocol::ProtocolError) -> io::Error {
    match e {
        protocol::ProtocolError::Io(e) => e,
        e => io::Error::other(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(list: &[&str]) -> Vec<(String, String)> {
        list.iter().map(|n| (n.to_string(), n.to_string())).collect()
    }

    /// A plug moves both choices at once: the output to the headphones, and the
    /// input list gains the headset; pulling it moves them back.
    #[test]
    fn a_listing_feeds_both_selectors() {
        let mut audio = Audio { pinned: PINNED.into(), ..Audio::idle() };
        assert_eq!(audio.sink(), PINNED, "the pinned sink until the server answers");
        let empty = Listed {
            sinks: pairs(&[PINNED]),
            sources: pairs(&["alsa_input.platform-sound.HiFi__Mic__source"]),
        };
        assert_eq!(audio.apply(&empty), Changed { output: true, input: true });
        assert_eq!(audio.apply(&empty), Changed::default());

        let plugged = Listed {
            sinks: pairs(&["alsa_output.platform-sound.HiFi__Headphones__sink"]),
            sources: pairs(&[
                "alsa_input.platform-sound.HiFi__Mic__source",
                "alsa_input.platform-sound.HiFi__Headset__source",
            ]),
        };
        assert_eq!(audio.apply(&plugged), Changed { output: true, input: false });
        assert_eq!(audio.sink(), "alsa_output.platform-sound.HiFi__Headphones__sink");
        assert_eq!(audio.input.devices().len(), 2);
    }
}
