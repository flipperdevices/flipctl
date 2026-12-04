//! `flipctl-term [APP.yaml ...]`: FlipCTL in a terminal.
//!
//! Arrows move, Enter activates, Esc/Backspace go back, F1-F5 (or 1-5) are
//! the soft keys, Ctrl-C quits. Apps given on the command line are
//! installed; ones that ask for capabilities wait for approval here.

use std::sync::mpsc;
use std::time::Duration;

use flipctl_contract::profile::{Edge, KeySpec};
use flipctl_contract::{profiles, Action, AppManifest, FieldKind, Key, SoftkeyRole, Target};
use flipctl_engine::{Engine, Tier};
use flipctl_host::{Event, Host};
use flipctl_layout::{layout, navigate, softkey_action, Nav, UiState};
use ratatui::crossterm::event::{self, Event as TermEvent, KeyCode, KeyEventKind, KeyModifiers};

fn main() -> Result<(), String> {
    let mut engine = Engine::new();
    for path in std::env::args().skip(1) {
        let src = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
        let m = AppManifest::parse(&src).map_err(|e| format!("{path}: {e}"))?;
        engine.register(m, Tier::Installed).map_err(|e| format!("{path}: {e}"))?;
    }
    let (tx, rx) = mpsc::channel();
    let mut host = Host::new(tx);
    let base = profiles::get("terminal").expect("terminal profile");
    let mut ui = UiState::default();
    let mut toast: Option<(String, std::time::Instant)> = None;

    let mut term = ratatui::init();
    let result = (|| -> std::io::Result<()> {
        loop {
            // Results from processes.
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    Event::Line(j, l) => engine.job_line(j, &l),
                    Event::Exit(j, r) => engine.job_exit(j, r),
                    Event::Reply(app, r) => engine.plugin_reply(&app, r),
                }
            }
            if let Some(t) = engine.take_toast() {
                toast = Some((t, std::time::Instant::now()));
            }

            // Fit the profile to the terminal; keys share the bottom row.
            let size = term.size()?;
            let mut profile = base.clone();
            profile.screen.width = size.width as f32;
            profile.screen.height = size.height as f32;
            let n = profile.frame.keys.len() as f32;
            for (i, k) in profile.frame.keys.iter_mut().enumerate() {
                let x0 = (size.width as f32 * i as f32 / n).round();
                let x1 = (size.width as f32 * (i + 1) as f32 / n).round();
                *k = KeySpec { offset: x0, length: x1 - x0, edge: Edge::Bottom, ..k.clone() };
            }
            let mut screen = engine.screen();
            if let Some((t, at)) = &toast {
                if at.elapsed() < Duration::from_secs(2) {
                    screen.title = Some(format!("{}  · {t}", screen.title.unwrap_or_default()));
                }
            }
            let frame = layout(&screen, &profile, &mut ui);
            let buf = flipctl_painter_tui::paint(&frame);
            term.draw(|f| f.buffer_mut().merge(&buf))?;

            if !event::poll(Duration::from_millis(100))? {
                continue;
            }
            let TermEvent::Key(k) = event::read()? else { continue };
            if k.kind != KeyEventKind::Press {
                continue;
            }
            let before = engine.location();
            let nav = match k.code {
                KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => return Ok(()),
                KeyCode::Up => navigate(&frame, &mut ui, Key::Up),
                KeyCode::Down => navigate(&frame, &mut ui, Key::Down),
                KeyCode::Left => navigate(&frame, &mut ui, Key::Left),
                KeyCode::Right => navigate(&frame, &mut ui, Key::Right),
                KeyCode::Enter | KeyCode::Char(' ') => navigate(&frame, &mut ui, Key::Ok),
                KeyCode::Esc | KeyCode::Backspace => navigate(&frame, &mut ui, Key::Back),
                KeyCode::F(n @ 1..=5) => softkey(&screen, n as usize - 1),
                KeyCode::Char(c @ '1'..='5') => softkey(&screen, c as usize - '1' as usize),
                _ => Nav::None,
            };
            let fx = match nav {
                Nav::Back => engine.act(&Action::Back),
                Nav::Activate(Target::Action(a)) => engine.act(&a),
                Nav::Activate(Target::Field { id, field }) if field != FieldKind::Text => {
                    engine.adjust(&id, 1);
                    vec![]
                }
                Nav::Adjust { id, delta } => {
                    engine.adjust(&id, delta);
                    vec![]
                }
                Nav::Surface { id, key } => engine.surface_key(&id, key),
                _ => vec![],
            };
            host.run(fx, |app| engine.app(app).and_then(|a| a.manifest.spec.handler.clone()));
            if engine.location() != before {
                ui = UiState::default();
            }
        }
    })();
    ratatui::restore();
    result.map_err(|e| e.to_string())
}

fn softkey(screen: &flipctl_contract::Screen, i: usize) -> Nav {
    let role = SoftkeyRole::ALL[i];
    match softkey_action(screen, role) {
        Some(a) => Nav::Activate(Target::Action(a)),
        None if role == SoftkeyRole::Escape => Nav::Back,
        None => Nav::None,
    }
}
