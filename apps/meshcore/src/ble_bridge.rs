//! The MeshCore BLE companion, emulated on the Flipper's radio for a phone.
//!
//! The radio is on USB; the phone speaks the companion protocol over the Nordic
//! UART service. This module puts that service on BlueZ's GATT server, advertises
//! it, and copies packets between the phone and the serial port. Each side frames
//! them differently, and that translation is the whole job:
//!
//! ```text
//! USB serial:  '<' len_lo len_hi payload     Flipper -> radio
//!              '>' len_lo len_hi payload     radio -> Flipper
//! BLE:         payload only, one notification per packet
//! ```
//!
//! The USB radio is otherwise busy: the app's own MeshCore client has to be off
//! the port while the bridge runs, which is why starting one stops the other.
//!
//! BlueZ is driven over D-Bus the way `usb-keyboard-touchpad` does it: the objects
//! are served on a blocking zbus connection (its server thread handles the GATT
//! calls) and `bt-hid` is claimed for as long as the bridge runs, which unblocks,
//! powers and makes the radio pairable through flipctl.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serialport::SerialPort;
use zbus::interface;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue};
use zbus::Connection;

/// Where this module's objects live on the bus.
const ROOT: &str = "/flipctl/meshcore";
const ADAPTER: &str = "/org/bluez/hci0";

/// The Nordic UART service the MeshCore companion protocol runs over.
const SERVICE_UUID: &str = "6e400001-b5a3-f393-e0a9-e50e24dcca9e";
/// Phone to radio.
const RX_UUID: &str = "6e400002-b5a3-f393-e0a9-e50e24dcca9e";
/// Radio to phone.
const TX_UUID: &str = "6e400003-b5a3-f393-e0a9-e50e24dcca9e";

/// A BLE write is one protocol packet; the firmware's own BLE interface treats it
/// the same way. The serial side allows 176 bytes of payload.
const MAX_PACKET: usize = 176;
/// A length that cannot be a packet is treated as lost sync, not waited for.
const MAX_SERIAL_LEN: usize = 4096;

fn path(rest: &str) -> OwnedObjectPath {
    OwnedObjectPath::try_from(format!("{ROOT}/{rest}")).expect("a valid object path")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Starting,
    /// Registered and advertising; no phone subscribed yet.
    Advertising,
    /// A phone is subscribed to the TX characteristic.
    Connected,
    Failed(String),
    Stopped,
}

impl State {
    pub fn label(&self) -> &str {
        match self {
            Self::Starting => "starting",
            Self::Advertising => "advertising",
            Self::Connected => "connected",
            Self::Failed(_) => "failed",
            Self::Stopped => "stopped",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Status {
    pub state: State,
    /// The BLE name being advertised.
    pub name: String,
    pub port: String,
    /// What the phone's stack negotiated, once a write has carried it.
    pub mtu: Option<u16>,
    /// The passkey the phone is being asked to confirm or enter, while pairing.
    pub pin: Option<u32>,
    /// Packets copied, and bytes over the serial wire.
    pub from_phone: u64,
    pub to_phone: u64,
    pub bytes_up: u64,
    pub bytes_down: u64,
    pub error: String,
}

impl Status {
    fn new(name: &str, port: &str) -> Self {
        Self {
            state: State::Starting,
            name: name.to_owned(),
            port: port.to_owned(),
            mtu: None,
            pin: None,
            from_phone: 0,
            to_phone: 0,
            bytes_up: 0,
            bytes_down: 0,
            error: String::new(),
        }
    }
}

/// One GATT service: the Nordic UART.
struct Service;

#[interface(name = "org.bluez.GattService1")]
impl Service {
    #[zbus(property, name = "UUID")]
    fn uuid(&self) -> String {
        SERVICE_UUID.into()
    }

    #[zbus(property)]
    fn primary(&self) -> bool {
        true
    }
}

/// The phone's write characteristic: every packet goes to the serial side.
struct Rx {
    service: OwnedObjectPath,
    to_serial: Sender<Vec<u8>>,
    status: Arc<Mutex<Status>>,
    value: Vec<u8>,
}

#[interface(name = "org.bluez.GattCharacteristic1")]
impl Rx {
    #[zbus(property, name = "UUID")]
    fn uuid(&self) -> String {
        RX_UUID.into()
    }

    #[zbus(property)]
    fn service(&self) -> OwnedObjectPath {
        self.service.clone()
    }

    #[zbus(property)]
    fn flags(&self) -> Vec<String> {
        vec!["encrypt-authenticated-write".into(), "write-without-response".into()]
    }

    #[zbus(property)]
    fn value(&self) -> Vec<u8> {
        self.value.clone()
    }

    fn read_value(&self, _options: HashMap<String, OwnedValue>) -> Vec<u8> {
        self.value.clone()
    }

    fn write_value(&mut self, value: Vec<u8>, options: HashMap<String, OwnedValue>) {
        if value.is_empty() || value.len() > MAX_PACKET {
            self.fail(format!("the phone wrote {} bytes, not a packet", value.len()));
            return;
        }
        self.value = value.clone();
        let mut status = self.status.lock().unwrap();
        status.from_phone += 1;
        status.bytes_up += value.len() as u64 + 3;
        // BlueZ passes the negotiated MTU in the write's options; the first write
        // is where the phone's stack says what it asked for.
        if status.mtu.is_none() {
            let mtu = options.get("mtu").and_then(|value| u16::try_from(value.clone()).ok());
            if let Some(mtu) = mtu {
                status.mtu = Some(mtu);
            }
        }
        drop(status);
        let _ = self.to_serial.send(value);
    }
}

impl Rx {
    fn fail(&self, why: String) {
        let mut status = self.status.lock().unwrap();
        status.state = State::Failed(why.clone());
        status.error = why;
    }
}

/// The radio's notify characteristic: one frame per notification.
struct Tx {
    service: OwnedObjectPath,
    status: Arc<Mutex<Status>>,
    value: Vec<u8>,
    notifying: bool,
}

#[interface(name = "org.bluez.GattCharacteristic1")]
impl Tx {
    #[zbus(property, name = "UUID")]
    fn uuid(&self) -> String {
        TX_UUID.into()
    }

    #[zbus(property)]
    fn service(&self) -> OwnedObjectPath {
        self.service.clone()
    }

    #[zbus(property)]
    fn flags(&self) -> Vec<String> {
        vec!["encrypt-authenticated-read".into(), "notify".into()]
    }

    #[zbus(property)]
    fn value(&self) -> Vec<u8> {
        self.value.clone()
    }

    fn read_value(&self, _options: HashMap<String, OwnedValue>) -> Vec<u8> {
        self.value.clone()
    }

    #[zbus(property)]
    fn notifying(&self) -> bool {
        self.notifying
    }

    fn start_notify(&mut self) {
        self.notifying = true;
        let mut status = self.status.lock().unwrap();
        status.state = State::Connected;
        // A phone that subscribed has paired (or never needed to); the code is
        // stale from here on.
        status.pin = None;
    }

    fn stop_notify(&mut self) {
        self.notifying = false;
        let mut status = self.status.lock().unwrap();
        if matches!(status.state, State::Connected) {
            // The phone went away, but the advertisement stays registered and
            // BlueZ advertises again for the next one.
            status.state = State::Advertising;
        }
    }
}

/// The advertisement a scan sees: the NUS and the name the firmware would use.
/// BlueZ keeps a 128-bit service UUID in extended advertising; the phone's
/// MeshCore app scans for exactly this UUID.
struct Advertisement {
    name: String,
}

#[interface(name = "org.bluez.LEAdvertisement1")]
impl Advertisement {
    #[zbus(property, name = "Type")]
    fn kind(&self) -> String {
        "peripheral".into()
    }

    #[zbus(property, name = "ServiceUUIDs")]
    fn service_uuids(&self) -> Vec<String> {
        vec![SERVICE_UUID.into()]
    }

    #[zbus(property)]
    fn local_name(&self) -> String {
        self.name.clone()
    }

    #[zbus(property)]
    fn discoverable(&self) -> bool {
        true
    }

    fn release(&self) {}
}

/// The phone asks for the PIN this side displays; bonding is authenticated so
/// the NUS characteristics, marked encrypt-authenticated like the firmware's,
/// can be read and written. BlueZ's peripheral passkey is generated by the
/// kernel per pairing - a fixed 123456 needs a kernel change, not an agent.
struct Agent {
    status: Arc<Mutex<Status>>,
}

impl Agent {
    fn remember_pin(&self, pin: u32) {
        eprintln!("[meshcore] BLE pairing PIN {pin:06}");
        self.status.lock().unwrap().pin = Some(pin);
    }

    fn forget_pin(&self) {
        self.status.lock().unwrap().pin = None;
    }
}

#[interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {
        self.forget_pin();
    }

    fn request_pin_code(&self, _device: OwnedObjectPath) -> String {
        // The companion firmware's default, which the MeshCore app offers for a
        // device with no screen.
        "123456".into()
    }

    fn display_pin_code(&self, _device: OwnedObjectPath, _pincode: String) {}

    fn request_passkey(&self, _device: OwnedObjectPath) -> u32 {
        123456
    }

    fn display_passkey(&self, _device: OwnedObjectPath, passkey: u32, _entered: u16) {
        self.remember_pin(passkey);
    }

    fn request_confirmation(&self, _device: OwnedObjectPath, passkey: u32) {
        self.remember_pin(passkey);
    }

    fn request_authorization(&self, _device: OwnedObjectPath) {}

    fn authorize_service(&self, _device: OwnedObjectPath, _uuid: String) {}

    fn cancel(&self) {
        self.forget_pin();
    }
}

/// The bridge as the page holds it: a status to read and a thread pair to stop.
pub struct Bridge {
    status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
    done: Receiver<()>,
    running: usize,
    threads: Vec<JoinHandle<()>>,
}

impl Bridge {
    /// Take the port and start advertising. Opening the port is synchronous, so a
    /// busy or missing device is an error the caller can show; the radio work and
    /// the registration happen on the threads and arrive in the status.
    pub fn start(port_path: &str, name: &str) -> Result<Self, String> {
        let port = serialport::new(port_path, 115_200)
            .timeout(Duration::from_millis(20))
            .open()
            .map_err(|err| format!("{port_path}: {err}"))?;

        let status = Arc::new(Mutex::new(Status::new(name, port_path)));
        let stop = Arc::new(AtomicBool::new(false));
        let (done_tx, done) = channel();
        let (to_serial, from_phone) = channel::<Vec<u8>>();
        let (to_phone, from_serial) = channel::<Vec<u8>>();

        let serial_thread = {
            let status = Arc::clone(&status);
            let stop = Arc::clone(&stop);
            let done_tx = done_tx.clone();
            thread::Builder::new()
                .name("meshcore-serial".into())
                .spawn(move || {
                    serial_loop(port, from_phone, to_phone, status, stop);
                    let _ = done_tx.send(());
                })
                .map_err(|err| format!("no serial thread: {err}"))?
        };

        let gatt_thread = {
            let status = Arc::clone(&status);
            let stop = Arc::clone(&stop);
            let name = name.to_owned();
            thread::Builder::new()
                .name("meshcore-ble".into())
                .spawn(move || {
                    gatt_loop(name, to_serial, from_serial, status, stop);
                    let _ = done_tx.send(());
                })
                .map_err(|err| format!("no BLE thread: {err}"))?
        };

        Ok(Self { status, stop, done, running: 2, threads: vec![serial_thread, gatt_thread] })
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }

    /// Stop both threads and wait for the port to be given back, so the MeshCore
    /// client can open it again. A thread that does not finish in time is left
    /// running rather than hanging the page.
    pub fn stop(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + Duration::from_secs(3);
        while self.running > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if self.done.recv_timeout(left).is_err() {
                break;
            }
            self.running -= 1;
        }
        if self.running == 0 {
            for thread in self.threads.drain(..) {
                let _ = thread.join();
            }
        }
        self.status.lock().unwrap().state = State::Stopped;
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        // Best effort: a dropped page must not leave the radio claimed.
        self.shutdown();
    }
}

fn serial_loop(
    mut port: Box<dyn SerialPort>,
    from_phone: Receiver<Vec<u8>>,
    to_phone: Sender<Vec<u8>>,
    status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
) {
    let mut reader = FrameReader::default();
    let mut buf = [0u8; 1024];
    while !stop.load(Ordering::SeqCst) {
        // Phone packets go out framed, as the companion firmware's USB CDC
        // interface expects them.
        while let Ok(payload) = from_phone.try_recv() {
            let frame = serial_frame(&payload);
            if let Err(err) = port.write_all(&frame) {
                fail(&status, format!("serial write: {err}"));
                stop.store(true, Ordering::SeqCst);
                return;
            }
            let _ = port.flush();
        }

        match port.read(&mut buf) {
            Ok(0) => {}
            Ok(n) => {
                status.lock().unwrap().bytes_down += n as u64;
                for frame in reader.push(&buf[..n]) {
                    status.lock().unwrap().to_phone += 1;
                    if to_phone.send(frame).is_err() {
                        println!("[meshcore] BLE bridge: phone side closed");
                        return;
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::TimedOut => {}
            Err(err) => {
                fail(&status, format!("serial read: {err}"));
                stop.store(true, Ordering::SeqCst);
                return;
            }
        }
    }
}

fn gatt_loop(
    name: String,
    to_serial: Sender<Vec<u8>>,
    from_serial: Receiver<Vec<u8>>,
    status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
) {
    // The claim keeps the radio powered and pairable, and gives it back when this
    // thread ends (or the process closes the socket).
    let _claim = match flipctl_app::claim("bt-le") {
        Ok(claim) => claim,
        Err(err) => {
            fail(&status, format!("Bluetooth: {err}"));
            stop.store(true, Ordering::SeqCst);
            return;
        }
    };
    let claimed = Instant::now();
    let conn = match zbus::block_on(serve(&name, to_serial, &status)) {
        Ok(conn) => conn,
        Err(err) => {
            fail(&status, format!("D-Bus: {err}"));
            stop.store(true, Ordering::SeqCst);
            return;
        }
    };
    if let Err(err) = zbus::block_on(register(&conn, &name)) {
        zbus::block_on(unregister(&conn));
        fail(&status, format!("BlueZ: {err}"));
        stop.store(true, Ordering::SeqCst);
        return;
    }
    println!("[meshcore] BLE bridge: registered in {} ms", claimed.elapsed().as_millis());
    // BlueZ's advertisement carries the 128-bit NUS on the public address;
    // the GATT server's ATT socket is bound to that same address, so the MTU
    // exchange and the discovery answer.
    {
        let mut status = status.lock().unwrap();
        status.state = State::Advertising;
        status.error.clear();
    }

    let mut last_default = Instant::now();
    let mut last_poll = Instant::now();
    while !stop.load(Ordering::SeqCst) {
        // The phone's link is the truth for the page's status, and the serial
        // side can keep the loop busy: poll on every pass, not only when it idles.
        // BlueZ does not call StopNotify when the phone drops the link.
        if last_poll.elapsed() >= Duration::from_millis(500) {
            match zbus::block_on(connected_devices(&conn)) {
                Ok(count) => {
                    let mut status = status.lock().unwrap();
                    if count == 0 {
                        if matches!(status.state, State::Connected) {
                            status.state = State::Advertising;
                        }
                    } else if matches!(status.state, State::Advertising | State::Starting) {
                        // A phone that has bonded reconnects without a fresh
                        // StartNotify; the link is up, and the page's status
                        // is about the link.
                        status.state = State::Connected;
                        status.pin = None;
                    }
                }
                Err(err) => println!("[meshcore] BLE bridge: device poll: {err}"),
            }
            last_poll = Instant::now();
        }
        match from_serial.recv_timeout(Duration::from_millis(20)) {
            Ok(frame) => {
                if let Err(err) = zbus::block_on(notify(&conn, &frame)) {
                    fail(&status, format!("notify: {err}"));
                    stop.store(true, Ordering::SeqCst);
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if last_default.elapsed() >= Duration::from_secs(2) {
                    if let Err(err) = zbus::block_on(request_default_agent(&conn)) {
                        println!("[meshcore] BLE bridge: default agent: {err}");
                    }
                    last_default = Instant::now();
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                println!("[meshcore] BLE bridge: serial side closed");
                break;
            }
        }
    }
    zbus::block_on(unregister(&conn));
    if stop.load(Ordering::SeqCst) {
        let mut status = status.lock().unwrap();
        if !matches!(status.state, State::Failed(_)) {
            status.state = State::Stopped;
        }
    }
}

fn fail(status: &Arc<Mutex<Status>>, why: String) {
    // flipctl forwards the app's stdout to the journal, not its stderr; an
    // eprintln! here made every bridge failure invisible in the field.
    println!("[meshcore] BLE bridge: {why}");
    let mut status = status.lock().unwrap();
    status.state = State::Failed(why.clone());
    status.error = why;
}

/// Put the service, its characteristics, the advertisement and the agent on the
/// bus. zbus runs the connection's executor on a thread of its own, so GATT calls
/// are handled while the bridge copies bytes.
async fn serve(
    name: &str,
    to_serial: Sender<Vec<u8>>,
    status: &Arc<Mutex<Status>>,
) -> zbus::Result<Connection> {
    let service = path("service");
    let rx = path("service/rx");
    let tx = path("service/tx");
    zbus::connection::Builder::system()?
        .serve_at(ROOT, zbus::fdo::ObjectManager)?
        .serve_at(service.clone(), Service)?
        .serve_at(
            rx.clone(),
            Rx {
                service: service.clone(),
                to_serial,
                status: Arc::clone(status),
                value: Vec::new(),
            },
        )?
        .serve_at(
            tx.clone(),
            Tx {
                service: service.clone(),
                status: Arc::clone(status),
                value: Vec::new(),
                notifying: false,
            },
        )?
        .serve_at(path("adv"), Advertisement { name: name.to_owned() })?
        .serve_at(path("agent"), Agent { status: Arc::clone(status) })?
        .build()
        .await
}

/// Make this application's agent the one BlueZ asks for pairing codes. The
/// desktop's Blueman applet registers an agent of its own and takes the default
/// back whenever the adapter changes; a bridge that was not the current default
/// had its pairing prompts sent to a hidden desktop dialog, so every central
/// timed out and reported a wrong PIN. Re-asserting the default keeps the silent
/// Just Works path in use.
async fn request_default_agent(conn: &Connection) -> zbus::Result<()> {
    let agent = ObjectPath::try_from(path("agent"))?;
    let agents =
        zbus::Proxy::new(conn, "org.bluez", "/org/bluez", "org.bluez.AgentManager1").await?;
    agents.call_method("RequestDefaultAgent", &(&agent,)).await?;
    Ok(())
}

/// Register the agent, the GATT application and the advertisement with BlueZ. The
/// claim has already powered the radio and made it pairable.
async fn register(conn: &Connection, name: &str) -> zbus::Result<()> {
    let none: HashMap<&str, zbus::zvariant::Value> = HashMap::new();
    let adapter =
        zbus::Proxy::new(conn, "org.bluez", ADAPTER, "org.freedesktop.DBus.Properties").await?;
    // The alias is what a host that ignores the advertisement's local name reads.
    // The claim notes the old one and puts it back when the bridge ends.
    adapter
        .call_method("Set", &("org.bluez.Adapter1", "Alias", zbus::zvariant::Value::from(name)))
        .await?;
    // The claim has already made the adapter pairable; setting it again here
    // would be a second property change while the advertisement is going up.
    let agent = ObjectPath::try_from(path("agent"))?;
    let agents =
        zbus::Proxy::new(conn, "org.bluez", "/org/bluez", "org.bluez.AgentManager1").await?;
    // DisplayOnly: the phone asks for the PIN the bridge page shows. BlueZ's
    // passkey is generated by the kernel for this role; the firmware's fixed
    // 123456 would need a kernel change, not an agent capability.
    agents.call_method("RegisterAgent", &(&agent, "DisplayOnly")).await?;
    request_default_agent(conn).await?;

    let gatt = zbus::Proxy::new(conn, "org.bluez", ADAPTER, "org.bluez.GattManager1").await?;
    // A run that was killed rather than stopped can leave its application and
    // advertisement registered under the same paths; a second registration then
    // fails with AlreadyExists. Take ours down first, ignoring their absence.
    let root = ObjectPath::try_from(ROOT)?;
    let _ = gatt.call_method("UnregisterApplication", &(root,)).await;
    gatt.call_method("RegisterApplication", &(ObjectPath::try_from(ROOT)?, &none)).await?;

    let adverts =
        zbus::Proxy::new(conn, "org.bluez", ADAPTER, "org.bluez.LEAdvertisingManager1").await?;
    let _ = adverts.call_method("UnregisterAdvertisement", &(ObjectPath::from(path("adv")),)).await;
    adverts.call_method("RegisterAdvertisement", &(ObjectPath::from(path("adv")), &none)).await?;
    Ok(())
}

async fn unregister(conn: &Connection) {
    let app = OwnedObjectPath::try_from(ROOT).expect("a valid object path");
    let calls = [
        (ADAPTER, "org.bluez.LEAdvertisingManager1", "UnregisterAdvertisement", path("adv")),
        (ADAPTER, "org.bluez.GattManager1", "UnregisterApplication", app),
        ("/org/bluez", "org.bluez.AgentManager1", "UnregisterAgent", path("agent")),
    ];
    for (at, interface, method, arg) in calls {
        if let Ok(proxy) = zbus::Proxy::new(conn, "org.bluez", at, interface).await {
            let _ = proxy.call_method(method, &(ObjectPath::from(arg),)).await;
        }
    }
}

/// BlueZ's GATT server does not call `StopNotify` when a phone drops the link,
/// so the status would stay "connected" forever. The adapter's device objects
/// are the truth: no `Connected` property set means the phone is gone.
async fn connected_devices(conn: &Connection) -> zbus::Result<usize> {
    let manager =
        zbus::Proxy::new(conn, "org.bluez", "/", "org.freedesktop.DBus.ObjectManager").await?;
    let reply = manager.call_method("GetManagedObjects", &()).await?;
    let objects: HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>> =
        reply.body().deserialize()?;
    Ok(objects
        .values()
        .filter_map(|interfaces| interfaces.get("org.bluez.Device1"))
        .filter(|properties| {
            properties
                .get("Connected")
                .and_then(|value| bool::try_from(value.clone()).ok())
                .unwrap_or(false)
        })
        .count())
}

/// One frame as a notification, if a phone subscribed. The GATT server takes the
/// value in one piece: MeshCore's BLE transport is one packet per notification,
/// and the phone's parser expects exactly that.
async fn notify(conn: &Connection, frame: &[u8]) -> zbus::Result<()> {
    let iface = conn.object_server().interface::<_, Tx>(path("service/tx")).await?;
    let notifying = {
        let mut tx = iface.get_mut().await;
        tx.value = frame.to_vec();
        tx.notifying
    };
    if notifying {
        iface.get().await.value_changed(iface.signal_emitter()).await?;
    }
    Ok(())
}

/// The serial side's frame reader: '>' then a little-endian length, then that many
/// bytes. Bytes before a header are the tail of something else and are dropped.
#[derive(Default)]
struct FrameReader {
    buf: Vec<u8>,
}

impl FrameReader {
    fn push(&mut self, bytes: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(bytes);
        let mut out = Vec::new();
        loop {
            let Some(start) = self.buf.iter().position(|&byte| byte == b'>') else {
                self.buf.clear();
                break;
            };
            if start > 0 {
                self.buf.drain(..start);
            }
            if self.buf.len() < 3 {
                break;
            }
            let len = usize::from(u16::from_le_bytes([self.buf[1], self.buf[2]]));
            if len == 0 || len > MAX_SERIAL_LEN {
                self.buf.remove(0);
                continue;
            }
            if self.buf.len() < 3 + len {
                break;
            }
            let frame = self.buf[3..3 + len].to_vec();
            self.buf.drain(..3 + len);
            out.push(frame);
        }
        out
    }
}

/// A packet as the USB radio's serial interface frames it.
fn serial_frame(payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(payload.len() + 3);
    frame.push(b'<');
    frame.push((payload.len() & 0xff) as u8);
    frame.push((payload.len() >> 8) as u8);
    frame.extend_from_slice(payload);
    frame
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_split_across_reads_is_put_back_together() {
        let mut reader = FrameReader::default();
        assert!(reader.push(&[b'>', 3]).is_empty());
        assert!(reader.push(&[0]).is_empty());
        assert_eq!(reader.push(&[1, 2, 3]), vec![vec![1, 2, 3]]);
    }

    #[test]
    fn two_frames_in_one_read_come_out_in_order() {
        let mut reader = FrameReader::default();
        let frames = reader.push(&[b'>', 1, 0, 0xaa, b'>', 2, 0, 0xbb, 0xcc]);
        assert_eq!(frames, vec![vec![0xaa], vec![0xbb, 0xcc]]);
    }

    #[test]
    fn noise_before_a_header_is_dropped() {
        let mut reader = FrameReader::default();
        assert_eq!(reader.push(&[9, 8, b'>', 1, 0, 0x42]), vec![vec![0x42]]);
    }

    #[test]
    fn a_bogus_length_is_not_waited_for() {
        let mut reader = FrameReader::default();
        assert!(reader.push(&[b'>', 0xff, 0xff]).is_empty());
        assert_eq!(reader.push(&[b'>', 1, 0, 7]), vec![vec![7]]);
    }

    #[test]
    fn a_packet_is_framed_for_the_radio() {
        assert_eq!(serial_frame(&[1, 2, 3]), vec![b'<', 3, 0, 1, 2, 3]);
        let long = vec![0u8; MAX_PACKET];
        assert_eq!(serial_frame(&long)[..3], [b'<', MAX_PACKET as u8, 0]);
    }

    #[test]
    fn the_uuids_are_the_firmware_s() {
        assert_eq!(SERVICE_UUID, "6e400001-b5a3-f393-e0a9-e50e24dcca9e");
        assert_eq!(RX_UUID, "6e400002-b5a3-f393-e0a9-e50e24dcca9e");
        assert_eq!(TX_UUID, "6e400003-b5a3-f393-e0a9-e50e24dcca9e");
    }

    #[test]
    fn the_characteristics_carry_the_firmware_properties() {
        let status = Arc::new(Mutex::new(Status::new("n", "p")));
        let (to_serial, _from_phone) = channel();
        let rx = Rx {
            service: path("service"),
            to_serial,
            status: Arc::clone(&status),
            value: Vec::new(),
        };
        let flags = rx.flags();
        assert!(flags.contains(&"encrypt-authenticated-write".to_owned()), "{flags:?}");
        assert!(flags.contains(&"write-without-response".to_owned()), "{flags:?}");
        let tx = Tx {
            service: path("service"),
            status: Arc::clone(&status),
            value: Vec::new(),
            notifying: false,
        };
        let flags = tx.flags();
        assert!(flags.contains(&"encrypt-authenticated-read".to_owned()), "{flags:?}");
        assert!(flags.contains(&"notify".to_owned()), "{flags:?}");
    }

    #[test]
    fn a_pairing_passkey_lands_on_the_page() {
        let status = Arc::new(Mutex::new(Status::new("n", "p")));
        let agent = Agent { status: Arc::clone(&status) };
        agent.display_passkey(
            OwnedObjectPath::try_from("/org/bluez/agent").expect("a path"),
            654321,
            0,
        );
        assert_eq!(status.lock().unwrap().pin, Some(654321));
    }
}
