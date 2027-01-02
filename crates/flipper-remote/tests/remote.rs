//! The browser view's wire protocol, exercised over a real socket.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use flipper_gfx::pixel::{Gray8, Rect};
use flipper_gfx::platform::{Frame, FrameSink, InputSource};
use flipper_gfx::{FlipperKey, PANEL_H, PANEL_W};
use flipper_remote::RemoteView;

fn view() -> RemoteView {
    RemoteView::bind(
        "127.0.0.1:0",
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../flipper-ui/assets/remote"),
    )
    .expect("bind")
}

fn request(addr: std::net::SocketAddr, request: &str) -> (String, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).expect("connect");
    stream.write_all(request.as_bytes()).expect("write");
    let mut reader = BufReader::new(stream);

    let mut status = String::new();
    reader.read_line(&mut status).expect("status line");
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).expect("header");
        if line.trim_end().is_empty() {
            break;
        }
    }
    let mut body = Vec::new();
    reader.read_to_end(&mut body).expect("body");
    (status, body)
}

#[test]
fn serves_the_page_and_the_device_photo() {
    let view = view();
    let addr = view.addr();

    let (status, body) = request(addr, "GET / HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(status.contains("200"), "page status: {status}");
    let page = String::from_utf8_lossy(&body);
    assert!(page.contains("<canvas id=\"panel\""), "page has the panel canvas");
    // The hitmap's wire names must be names the device actually accepts.
    for key in FlipperKey::ALL {
        assert!(
            page.contains(&format!("'{}'", key.name())),
            "the page has no zone or keybinding for {}",
            key.name()
        );
    }

    let (status, body) = request(addr, "GET /device.png HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(status.contains("200"), "photo status: {status}");
    assert_eq!(&body[1..4], b"PNG", "device.png is a PNG");
}

/// With nobody watching, a commit must do no work. That is what lets the view be
/// compiled into flipctl without being a tax when unused.
#[test]
fn commits_are_free_while_unwatched() {
    let mut view = view();
    assert_eq!(view.viewers(), 0);

    let pixels = vec![Gray8::WHITE; usize::from(PANEL_W) * usize::from(PANEL_H)];
    view.commit(Frame::new(&pixels, PANEL_W, PANEL_H), Rect::new(0, 0, PANEL_W, PANEL_H))
        .expect("commit");
    assert_eq!(view.viewers(), 0);
}

/// A viewer gets a whole frame, header first, as soon as one is available.
///
/// Whole frames rather than damaged regions: a single shared damage accumulator
/// is drained by whichever viewer reads first, so a second viewer or a reconnect
/// would get a partial screen. 36 KB at 30fps is affordable; a wrong screen is
/// not.
#[test]
fn streams_whole_frames_with_a_header() {
    let mut view = view();
    let addr = view.addr();

    let mut pixels = vec![Gray8::WHITE; usize::from(PANEL_W) * usize::from(PANEL_H)];
    pixels[0] = Gray8::BLACK;

    // Damage accumulated while unwatched.
    view.commit(Frame::new(&pixels, PANEL_W, PANEL_H), Rect::new(0, 0, 10, 10))
        .expect("unwatched commit");

    let mut stream = TcpStream::connect(addr).expect("connect");
    stream.write_all(b"GET /stream HTTP/1.1\r\nHost: x\r\n\r\n").expect("write");
    stream.set_read_timeout(Some(Duration::from_secs(10))).expect("timeout");
    let mut reader = BufReader::new(stream);

    let mut status = String::new();
    reader.read_line(&mut status).expect("status");
    assert!(status.contains("200"), "stream status: {status}");
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).expect("header");
        if line.trim_end().is_empty() {
            break;
        }
    }

    // Wait for the server to register the viewer before committing.
    for _ in 0..100 {
        if view.viewers() > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(view.viewers(), 1, "the stream must register as a viewer");

    view.commit(Frame::new(&pixels, PANEL_W, PANEL_H), Rect::new(20, 20, 8, 4))
        .expect("watched commit");

    // One chunk: hex length, CRLF, body, CRLF. A zero-area chunk is the heartbeat.
    let (size, body) = loop {
        let mut size_line = String::new();
        reader.read_line(&mut size_line).expect("chunk size");
        let size = usize::from_str_radix(size_line.trim_end(), 16).expect("hex chunk size");
        let mut body = vec![0; size];
        reader.read_exact(&mut body).expect("chunk body");
        let mut crlf = [0; 2];
        reader.read_exact(&mut crlf).expect("chunk end");
        if body[4..8] != [0; 4] {
            break (size, body);
        }
    };

    let x = u16::from_le_bytes([body[0], body[1]]);
    let y = u16::from_le_bytes([body[2], body[3]]);
    let w = u16::from_le_bytes([body[4], body[5]]);
    let h = u16::from_le_bytes([body[6], body[7]]);

    assert_eq!((x, y), (0, 0), "whole frames always start at the origin");
    assert_eq!((w, h), (PANEL_W, PANEL_H), "a whole frame, not a sub-region");
    assert_eq!(size, 8 + usize::from(w) * usize::from(h), "header plus w*h bytes");
    assert_eq!(body[8], Gray8::BLACK.0, "the black pixel at (0,0) came through");
}

/// A POST becomes a key event on the same queue the buttons feed.
#[test]
fn input_posts_become_key_events() {
    let mut view = view();
    let addr = view.addr();

    for (key, down) in [(FlipperKey::View, true), (FlipperKey::Run, false)] {
        let body = format!("{{\"key\":\"{}\",\"down\":{down}}}", key.name());
        let mut stream = TcpStream::connect(addr).expect("connect");
        write!(
            stream,
            "POST /input HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .expect("write");
        drop(stream);

        let mut got = None;
        for _ in 0..100 {
            if let Some(event) = view.poll() {
                got = Some(event);
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let event = got.expect("the POST should have produced an event");
        assert_eq!(event.key, key);
        assert_eq!(event.down, down);
    }

    // An unknown key name is ignored rather than crashing the connection.
    let body = "{\"key\":\"del\",\"down\":true}";
    let mut stream = TcpStream::connect(addr).expect("connect");
    write!(
        stream,
        "POST /input HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .expect("write");
    drop(stream);
    std::thread::sleep(Duration::from_millis(100));
    assert!(view.poll().is_none(), "there is no Del key");
}

/// The loop sleeps until the page sends something, and sleeps again once it has looked.
#[test]
fn a_key_wakes_the_loop() {
    let mut view = view();
    let fd = view.fd().expect("an eventfd");
    let slept = |most: Duration| {
        let t = std::time::Instant::now();
        flipper_sys::wake::wait(&[fd], Some(most));
        t.elapsed() >= most
    };
    assert!(slept(Duration::from_millis(20)), "nothing sent yet");
    post(view.addr(), "/input", "{\"key\":\"ok\",\"down\":true}");
    assert!(!slept(Duration::from_secs(5)), "a key ends the wait");
    view.woken();
    assert!(slept(Duration::from_millis(20)), "looked at, so there is nothing to wake for");
    assert!(view.poll().is_some(), "and the key is still there to take");
}

/// A press that sat in the browser's queue while the link was down is stamped
/// with the device time it was made at, and arrives too late to be acted on. Its
/// release goes with it, and the next press is taken as usual.
#[test]
fn a_late_press_is_dropped_with_its_release() {
    let mut view = view();
    let addr = view.addr();
    let send = |body: &str| {
        let mut stream = TcpStream::connect(addr).expect("connect");
        write!(
            stream,
            "POST /input HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .expect("write");
        let mut answer = String::new();
        stream.read_to_string(&mut answer).expect("answer");
    };

    // Five seconds before the device's clock started, wrapped as the page wraps it.
    let late = u32::MAX - 5000;
    send(&format!("{{\"key\":\"down\",\"down\":true,\"t\":{late}}}"));
    send("{\"key\":\"down\",\"down\":false}");
    send("{\"key\":\"up\",\"down\":true}");

    let mut got = None;
    for _ in 0..100 {
        if let Some(event) = view.poll() {
            got = Some(event);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let event = got.expect("the fresh press should have arrived");
    assert_eq!(
        (event.key, event.down),
        (FlipperKey::Up, true),
        "the late press and its release are gone"
    );
    assert!(view.poll().is_none(), "nothing else came through");
}

/// The case a shared damage accumulator got wrong: a viewer that connects after
/// another has already drained it must still receive a complete screen.
#[test]
fn a_second_viewer_also_gets_a_whole_frame() {
    let mut view = view();
    let addr = view.addr();

    let mut pixels = vec![Gray8::WHITE; usize::from(PANEL_W) * usize::from(PANEL_H)];
    pixels[0] = Gray8::BLACK;

    let mut first_frames = Vec::new();
    for round in 0..2 {
        let mut stream = TcpStream::connect(addr).expect("connect");
        stream.write_all(b"GET /stream HTTP/1.1\r\nHost: x\r\n\r\n").expect("write");
        stream.set_read_timeout(Some(Duration::from_secs(10))).expect("timeout");
        let mut reader = BufReader::new(stream);

        let mut line = String::new();
        reader.read_line(&mut line).expect("status");
        loop {
            let mut header = String::new();
            reader.read_line(&mut header).expect("header");
            if header.trim_end().is_empty() {
                break;
            }
        }

        for _ in 0..100 {
            if view.viewers() > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        view.commit(Frame::new(&pixels, PANEL_W, PANEL_H), Rect::new(0, 0, PANEL_W, PANEL_H))
            .expect("commit");

        // Skip any keepalive and take the first real frame.
        let (w, h) = loop {
            let mut size_line = String::new();
            reader.read_line(&mut size_line).expect("chunk size");
            let size = usize::from_str_radix(size_line.trim_end(), 16).expect("hex");
            let mut body = vec![0; size];
            reader.read_exact(&mut body).expect("body");
            let mut crlf = [0; 2];
            reader.read_exact(&mut crlf).expect("chunk crlf");
            let w = u16::from_le_bytes([body[4], body[5]]);
            let h = u16::from_le_bytes([body[6], body[7]]);
            if w != 0 && h != 0 {
                break (w, h);
            }
        };
        first_frames.push((round, w, h));
        drop(reader);
        for _ in 0..100 {
            if view.viewers() == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    assert_eq!(
        first_frames,
        vec![(0, PANEL_W, PANEL_H), (1, PANEL_W, PANEL_H)],
        "both viewers must receive a complete screen"
    );
}

fn post(addr: std::net::SocketAddr, path: &str, body: &str) -> String {
    let (status, reply) = request(
        addr,
        &format!("POST {path} HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}", body.len()),
    );
    assert!(status.contains("200"), "{path} status: {status}");
    String::from_utf8_lossy(&reply).into_owned()
}

/// The System Update page, its idle run, and the requests it may not make.
#[test]
fn the_update_page_starts_nothing_it_was_not_offered() {
    let view = view();
    let addr = view.addr();

    let (status, body) = request(addr, "GET /update HTTP/1.1\r\nHost: x\r\n\r\n");
    assert!(status.contains("200"), "page status: {status}");
    assert!(String::from_utf8_lossy(&body).contains("Update Flipper OS"));

    let (_, body) = request(addr, "GET /update/job.json HTTP/1.1\r\nHost: x\r\n\r\n");
    let job = String::from_utf8_lossy(&body);
    assert!(job.contains("\"kind\":\"\"") && job.contains("\"running\":false"), "{job}");

    // Nothing was read, so nothing can be started, and a reinstall names nothing
    // the server offered.
    let said = post(addr, "/update/run", r#"{"build":"1235"}"#);
    assert!(said.contains("\"ok\":false"), "{said}");
    let said = post(addr, "/update/rollback", "{}");
    assert!(said.contains("\"ok\":false"), "{said}");
    let said = post(addr, "/update/reinstall", r#"{"url":"http://example.invalid/x.itb"}"#);
    assert!(said.contains("\"ok\":false"), "{said}");
}

#[test]
fn the_update_page_hands_debug_mode_to_the_loop() {
    let view = view();
    let addr = view.addr();
    assert_eq!(view.take_debug(), None);
    let said = post(addr, "/update/debug", r#"{"on":"true"}"#);
    assert!(said.contains("\"ok\":true"), "{said}");
    assert_eq!(view.take_debug(), Some(true));
    assert_eq!(view.take_debug(), None, "taking it clears it");
}

/// A page's socket, handshake done.
fn socket(addr: std::net::SocketAddr) -> BufReader<TcpStream> {
    let mut stream = TcpStream::connect(addr).expect("connect");
    stream
        .write_all(
            b"GET /ws HTTP/1.1\r\nHost: x\r\nOrigin: http://x\r\nUpgrade: websocket\r\n\
              Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
              Sec-WebSocket-Version: 13\r\n\r\n",
        )
        .expect("write");
    stream.set_read_timeout(Some(Duration::from_secs(10))).expect("timeout");
    let mut reader = BufReader::new(stream);
    let mut status = String::new();
    reader.read_line(&mut status).expect("status");
    assert!(status.contains("101"), "upgrade status: {status}");
    let mut accept = String::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).expect("header");
        if line.trim_end().is_empty() {
            break;
        }
        accept.push_str(&line);
    }
    assert!(accept.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="), "accept key: {accept}");
    reader
}

/// The next server message: its opcode and payload.
fn message(reader: &mut BufReader<TcpStream>) -> (u8, Vec<u8>) {
    let mut head = [0; 2];
    reader.read_exact(&mut head).expect("frame head");
    let len = match head[1] {
        126 => {
            let mut n = [0; 2];
            reader.read_exact(&mut n).expect("length");
            usize::from(u16::from_be_bytes(n))
        }
        n => usize::from(n),
    };
    let mut body = vec![0; len];
    reader.read_exact(&mut body).expect("frame body");
    (head[0] & 0x0f, body)
}

fn send_text(reader: &mut BufReader<TcpStream>, text: &str) {
    let mask = [9, 8, 7, 6];
    let mut frame = vec![0x81, 0x80 | text.len() as u8];
    frame.extend_from_slice(&mask);
    frame.extend(text.bytes().enumerate().map(|(i, b)| b ^ mask[i % 4]));
    reader.get_mut().write_all(&frame).expect("send");
}

/// The #38 case: more pages open than a browser has connections per host, and a
/// press on any of them still arrives at once, on the socket the frames use.
#[test]
fn a_socket_carries_frames_and_keys_with_many_pages_open() {
    let mut view = view();
    let addr = view.addr();
    let mut pages: Vec<_> = (0..8).map(|_| socket(addr)).collect();
    for _ in 0..100 {
        if view.viewers() == 8 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(view.viewers(), 8, "every socket is a viewer");

    let pixels = vec![Gray8::BLACK; usize::from(PANEL_W) * usize::from(PANEL_H)];
    view.commit(Frame::new(&pixels, PANEL_W, PANEL_H), Rect::new(0, 0, PANEL_W, PANEL_H))
        .expect("commit");
    let last = pages.last_mut().expect("a page");
    let (opcode, heartbeat) = message(last);
    assert_eq!((opcode, heartbeat.len()), (2, 8), "the clock comes first, as a binary message");
    let (opcode, frame) = message(last);
    assert_eq!(opcode, 2, "frames are binary messages");
    assert_eq!(frame.len(), 8 + pixels.len(), "header plus w*h bytes");

    send_text(last, r#"{"key":"down","down":true}"#);
    send_text(last, r#"{"key":"down","down":false}"#);
    let mut got = Vec::new();
    for _ in 0..100 {
        while let Some(event) = view.poll() {
            got.push((event.key, event.down));
        }
        if got.len() == 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(got, vec![(FlipperKey::Down, true), (FlipperKey::Down, false)]);

    drop(pages);
    for _ in 0..200 {
        if view.viewers() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(view.viewers(), 0, "a closed socket stops being a viewer");
}

/// Another site's page may not open the socket: it would see the panel and press
/// its keys.
#[test]
fn a_socket_from_another_origin_is_refused() {
    let view = view();
    let (status, _) = request(
        view.addr(),
        "GET /ws HTTP/1.1\r\nHost: x\r\nOrigin: http://evil\r\nUpgrade: websocket\r\n\
         Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
    );
    assert!(status.contains("403"), "status: {status}");
}
