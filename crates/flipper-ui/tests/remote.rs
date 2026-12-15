//! The browser view's wire protocol, exercised over a real socket.
//!
//! Only built with `--features remote`.

#![cfg(feature = "remote")]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use flipper_ui::pixel::{Gray8, Rect};
use flipper_ui::platform::{Frame, FrameSink, InputSource};
use flipper_ui::remote::RemoteView;
use flipper_ui::{FlipperKey, PANEL_H, PANEL_W};

fn view() -> RemoteView {
    RemoteView::bind(
        "127.0.0.1:0",
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/remote"),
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

/// Files serves its embedded assets without requiring a storage root or write header.
#[test]
fn serves_file_storage_page_and_assets() {
    let view = view();
    let addr = view.addr();
    for (path, expected) in [
        ("/files", "href=\"/files/style.css\""),
        ("/files.html", "src=\"/files/app.js\""),
        ("/files?preview=1", "File actions"),
        ("/files/style.css?v=1", ":root"),
        ("/files/app.js?v=1", "use strict"),
    ] {
        let (status, body) = request(addr, &format!("GET {path} HTTP/1.1\r\nHost: x\r\n\r\n"));
        assert!(status.contains("200"), "{path}: {status}");
        assert!(String::from_utf8_lossy(&body).contains(expected), "{path}: missing {expected}");
    }
}

/// File mutations and transfers use the real HTTP parser, descriptor traversal and
/// filesystem. A subprocess owns a temporary HOME: the test neither writes to
/// the runner's home nor changes the environment of parallel HTTP tests.
#[test]
fn file_storage_round_trip_and_interruption() {
    use std::fs;
    use std::net::Shutdown;
    use std::path::PathBuf;
    let relative = format!(
        "flipctl-files-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
    );
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    if std::env::var_os("FLIPCTL_FILES_TEST_CHILD").is_none() {
        let home = Cleanup(std::env::temp_dir().join(&relative));
        fs::create_dir(&home.0).unwrap();
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "file_storage_round_trip_and_interruption", "--nocapture"])
            .env("HOME", &home.0)
            .env("FLIPCTL_FILES_TEST_CHILD", "1")
            .status().unwrap();
        assert!(status.success(), "file storage subprocess failed: {status}");
        return;
    }
    let sandbox = Cleanup(PathBuf::from(std::env::var_os("HOME").unwrap()).join(&relative));
    fs::create_dir(&sandbox.0).unwrap();
    let remote = view();
    let addr = remote.addr();
    let get = |route: &str| request(addr, &format!("GET {route} HTTP/1.1\r\nHost: test\r\n\r\n"));
    let post = |route: &str, body: &str| {
        request(addr, &format!("POST {route} HTTP/1.1\r\nHost: test\r\nX-Flipctl-Files: 1\r\nContent-Length: {}\r\n\r\n{body}", body.len()))
    };
    let query = format!("root=home&path={relative}");
    use std::os::unix::fs::PermissionsExt;
    let mask = fs::read_to_string("/proc/self/status").unwrap().lines()
        .find_map(|line| line.strip_prefix("Umask:").map(|value| u32::from_str_radix(value.trim(), 8).unwrap())).unwrap();
    let apps = PathBuf::from(std::env::var_os("HOME").unwrap()).join("Apps/Tools");
    fs::create_dir_all(&apps).unwrap();
    let (status, _) = post("/files/upload?root=home&path=Apps/Tools&name=Test.AppImage", "bundle");
    assert!(status.contains("200"));
    assert_eq!(fs::metadata(apps.join("Test.AppImage")).unwrap().permissions().mode() & 0o777, 0o777 & !mask);
    fs::set_permissions(apps.join("Test.AppImage"), fs::Permissions::from_mode(0o600)).unwrap();
    let (_, body) = get("/files/upload-check?root=home&path=Apps/Tools&name=Test.AppImage");
    let previous: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let replace_app = format!("/files/upload?root=home&path=Apps/Tools&name=Test.AppImage&replace={}", previous["version"].as_str().unwrap());
    assert!(post(&replace_app, "new bundle").0.contains("200"));
    assert_eq!(fs::metadata(apps.join("Test.AppImage")).unwrap().permissions().mode() & 0o777, 0o600 | (0o100 & !mask));
    let payload: String = (0..128).map(char::from).cycle().take(262_144).collect();
    let (status, _) = post(&format!("/files/upload?{query}&name=hello%20world.txt"), &payload);
    assert!(status.contains("200"), "{status}");
    let (status, data) = get(&format!("/files/download?{query}&name=hello%20world.txt"));
    assert!(status.contains("200"));
    assert_eq!(data, payload.as_bytes());
    assert_eq!(fs::metadata(sandbox.0.join("hello world.txt")).unwrap().permissions().mode() & 0o777, 0o666 & !mask);
    assert!(post(&format!("/files/upload?{query}&name=ordinary.AppImage"), "bundle").0.contains("200"));
    assert_eq!(fs::metadata(sandbox.0.join("ordinary.AppImage")).unwrap().permissions().mode() & 0o777, 0o666 & !mask);
    fs::set_permissions(sandbox.0.join("hello world.txt"), fs::Permissions::from_mode(0o751)).unwrap();
    assert!(post(&format!("/files/upload?{query}&name=hello%20world.txt"), "overwrite")
        .0
        .contains("409"));
    assert_eq!(fs::read(sandbox.0.join("hello world.txt")).unwrap(), payload.as_bytes());
    let check = format!("/files/upload-check?{query}&name=replace.bin");
    let (status, body) = get(&check);
    assert!(status.contains("200"));
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["exists"], false);
    assert!(post(&format!("/files/upload?{query}&name=replace.bin"), "original").0.contains("200"));
    fs::set_permissions(sandbox.0.join("replace.bin"), fs::Permissions::from_mode(0o751)).unwrap();
    let (_, body) = get(&check);
    let existing: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(existing["exists"], true);
    assert_eq!(existing["size"], 8);
    let replace = format!("/files/upload?{query}&name=replace.bin&replace={}", existing["version"].as_str().unwrap());
    let (status, _) = request(addr, &format!("POST {replace} HTTP/1.1\r\nHost: test\r\nContent-Length: 3\r\n\r\nnew"));
    assert!(status.contains("403"));
    assert_eq!(fs::read(sandbox.0.join("replace.bin")).unwrap(), b"original");
    assert!(post(&replace, "replacement").0.contains("200"));
    assert_eq!(fs::read(sandbox.0.join("replace.bin")).unwrap(), b"replacement");
    assert_eq!(fs::metadata(sandbox.0.join("replace.bin")).unwrap().permissions().mode() & 0o777, 0o751);
    let (status, body) = post(&replace, "stale confirmation");
    assert!(status.contains("409"));
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap()["upload_conflict"], true);
    assert_eq!(fs::read(sandbox.0.join("replace.bin")).unwrap(), b"replacement");
    let (_, body) = get(&check);
    let current: serde_json::Value = serde_json::from_slice(&body).unwrap();
    let replacement = format!("/files/upload?{query}&name=replace.bin&replace={}", current["version"].as_str().unwrap());
    let mut partial = TcpStream::connect(addr).unwrap();
    partial.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(partial, "POST {replacement} HTTP/1.1\r\nHost: test\r\nX-Flipctl-Files: 1\r\nContent-Length: 1000000\r\n\r\npartial").unwrap();
    partial.shutdown(Shutdown::Write).unwrap();
    let mut response = String::new();
    partial.read_to_string(&mut response).unwrap();
    assert!(response.contains("500"));
    assert_eq!(fs::read(sandbox.0.join("replace.bin")).unwrap(), b"replacement");
    assert!(post(&format!("/files/mkdir?{query}&name=copies"), "").0.contains("200"));
    assert!(get(&format!("/files/upload-check?{query}&name=copies")).0.contains("409"));
    let copy = format!("/files/copy?{query}&name=hello%20world.txt&dest_root=home&dest_path={relative}/copies&new_name=copy.txt");
    assert!(post(&copy, "").0.contains("200"));
    assert_eq!(fs::read(sandbox.0.join("copies/copy.txt")).unwrap(), payload.as_bytes());
    assert_eq!(fs::metadata(sandbox.0.join("copies/copy.txt")).unwrap().permissions().mode() & 0o777, 0o751);
    let stale = ".flipctl-transfer-stale-test";
    fs::create_dir(sandbox.0.join(stale)).unwrap();
    fs::write(sandbox.0.join(stale).join("partial"), b"partial").unwrap();
    let (status, body) = get(&format!("/files/list?{query}"));
    assert!(status.contains("200"));
    let listed: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert!(listed["entries"].as_array().unwrap().iter().any(|entry| entry["name"] == stale && entry["temporary"] == true && entry["active"] == false));
    assert!(post(&format!("/files/delete?{query}&name={stale}&recursive=1"), "").0.contains("200"));
    assert!(!sandbox.0.join(stale).exists());
    let (status, body) = post(&copy, "");
    assert!(status.contains("409"));
    assert!(String::from_utf8_lossy(&body).contains("already exists in the destination folder"));
    assert_eq!(fs::read(sandbox.0.join("copies/copy.txt")).unwrap(), payload.as_bytes());
    let missing_dest = format!("/files/copy?{query}&name=hello%20world.txt&dest_root=home&dest_path={relative}/missing&new_name=copy.txt");
    let (status, body) = post(&missing_dest, "");
    assert!(status.contains("404"));
    assert!(String::from_utf8_lossy(&body).contains("destination folder is no longer available"));
    assert!(!sandbox.0.join("missing").exists());
    let missing_source = format!("/files/copy?{query}&name=missing.txt&dest_root=home&dest_path={relative}/copies&new_name=missing.txt");
    let (status, body) = post(&missing_source, "");
    assert!(status.contains("404"));
    assert!(String::from_utf8_lossy(&body).contains("source is no longer available"));
    assert!(!sandbox.0.join("copies/missing.txt").exists());
    fs::create_dir_all(sandbox.0.join("tree/inner/empty")).unwrap();
    fs::write(sandbox.0.join("tree/.hidden"), b"hidden").unwrap();
    fs::write(sandbox.0.join("tree/inner/data.bin"), payload.as_bytes()).unwrap();
    let tree_copy = format!("/files/copy?{query}&name=tree&dest_root=home&dest_path={relative}/copies&new_name=tree-copy");
    let (status, body) = post(&tree_copy, "");
    assert!(status.contains("200"), "{}", String::from_utf8_lossy(&body));
    let result: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(result["files"], 2);
    assert_eq!(result["folders"], 3);
    assert!(sandbox.0.join("copies/tree-copy/inner/empty").is_dir());
    let (status, data) = get(&format!("/files/download?root=home&path={relative}/copies/tree-copy/inner&name=data.bin"));
    assert!(status.contains("200"));
    assert_eq!(data, payload.as_bytes());
    assert_eq!(fs::read(sandbox.0.join("copies/tree-copy/.hidden")).unwrap(), b"hidden");
    assert!(post(&tree_copy, "").0.contains("409"));
    let inside = format!("/files/copy?{query}&name=tree&dest_root=home&dest_path={relative}/tree/inner&new_name=recursive");
    let (status, body) = post(&inside, "");
    assert!(status.contains("400"));
    assert!(String::from_utf8_lossy(&body).contains("cannot be copied into itself"));
    assert!(!sandbox.0.join("tree/inner/recursive").exists());
    let streamed = format!("/files/copy?{query}&name=tree&dest_root=home&dest_path={relative}/copies&new_name=streamed&progress=1");
    let (status, body) = post(&streamed, "");
    assert!(status.contains("200"));
    let decode_events = |body: &[u8]| {
        let mut input = BufReader::new(body);
        let mut events: Vec<serde_json::Value> = vec![];
        loop {
            let mut size = String::new();
            input.read_line(&mut size).unwrap();
            let length = usize::from_str_radix(size.trim(), 16).unwrap();
            if length == 0 { break; }
            let mut chunk = vec![0; length];
            input.read_exact(&mut chunk).unwrap();
            events.push(serde_json::from_slice(&chunk).unwrap());
            let mut newline = [0; 2]; input.read_exact(&mut newline).unwrap(); assert_eq!(&newline, b"\r\n");
        }
        events
    };
    let events = decode_events(&body);
    assert_eq!(events[0]["phase"], "preparing");
    assert!(events.iter().any(|event| event["phase"] == "copying"));
    assert!(events.iter().any(|event| event["phase"] == "publishing"));
    let done = events.last().unwrap();
    assert_eq!(done["type"], "done");
    assert_eq!(done["result"]["files"], 2);
    assert_eq!(done["result"]["folders"], 3);
    assert_eq!(fs::read(sandbox.0.join("copies/streamed/inner/data.bin")).unwrap(), payload.as_bytes());
    let (status, body) = post(&streamed, "");
    assert!(status.contains("200"));
    assert_eq!(decode_events(&body).last().unwrap()["type"], "error");
    let (status, _) = request(addr, &format!("POST {streamed} HTTP/1.1\r\nHost: test\r\nContent-Length: 0\r\n\r\n"));
    assert!(status.contains("403"));
    assert!(post(
        &format!("/files/rename?{query}&name=hello%20world.txt&new_name=renamed.txt"),
        ""
    )
    .0
    .contains("200"));
    assert!(post(&format!("/files/delete?{query}&name=copies"), "").0.contains("409")); // Nonempty folder requires explicit recursive confirmation.
    let (status, _) = request(addr, &format!("POST /files/delete?{query}&name=renamed.txt HTTP/1.1\r\nHost: test\r\nContent-Length: 0\r\n\r\n"));
    assert!(status.contains("403"));
    assert!(sandbox.0.join("renamed.txt").exists());
    assert!(get("/files/list?root=home&path=%2E%2E").0.contains("400"));
    assert!(post(&format!("/files/upload?{query}&name=empty.txt"), "").0.contains("200"));
    assert_eq!(fs::metadata(sandbox.0.join("empty.txt")).unwrap().len(), 0);
    let mut socket = TcpStream::connect(addr).unwrap();
    socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(socket,"POST /files/upload?{query}&name=interrupted.txt HTTP/1.1\r\nHost: test\r\nX-Flipctl-Files: 1\r\nContent-Length: 1000000\r\n\r\npartial").unwrap();
    socket.shutdown(Shutdown::Write).unwrap();
    let mut response = String::new();
    socket.read_to_string(&mut response).unwrap();
    assert!(response.contains("500"));
    assert!(!sandbox.0.join("interrupted.txt").exists());
    assert!(!fs::read_dir(&sandbox.0).unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".flipctl-transfer-")));
    assert!(post(&format!("/files/delete?{query}&name=renamed.txt"), "").0.contains("200"));
    let (status, body) = post(&format!("/files/delete?{query}&name=copies"), "");
    assert!(status.contains("409"));
    assert!(String::from_utf8_lossy(&body).contains("Confirm recursive deletion"));
    assert!(sandbox.0.join("copies/streamed/inner/data.bin").exists());
    let recursive_delete = format!("/files/delete?{query}&name=copies&recursive=1");
    let (status, _) = request(addr, &format!("POST {recursive_delete} HTTP/1.1\r\nHost: test\r\nContent-Length: 0\r\n\r\n"));
    assert!(status.contains("403"));
    assert!(sandbox.0.join("copies").exists());
    let streamed_delete = format!("/files/delete?root=home&path={relative}/copies&name=streamed&recursive=1&progress=1");
    let (status, body) = post(&streamed_delete, "");
    assert!(status.contains("200"));
    let events = decode_events(&body);
    assert_eq!(events[0]["phase"], "preparing");
    assert!(events.iter().any(|value| value["phase"] == "deleting" && value["current_kind"] == "file"));
    let saving = events.iter().find(|value| value["phase"] == "saving").unwrap();
    assert_eq!(saving["files"], 2);
    assert_eq!(saving["folders"], 3);
    assert_eq!(events.last().unwrap()["type"], "done");
    assert_eq!(events.last().unwrap()["result"]["files"], 2);
    assert_eq!(events.last().unwrap()["result"]["folders"], 3);
    assert!(!sandbox.0.join("copies/streamed").exists());
    assert!(sandbox.0.join("tree/inner/data.bin").exists());
    assert!(post(&recursive_delete, "").0.contains("200"));
    assert!(!sandbox.0.join("copies").exists());
    assert!(sandbox.0.join("tree/inner/data.bin").exists());
}
