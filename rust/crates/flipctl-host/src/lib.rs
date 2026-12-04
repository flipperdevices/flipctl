//! Carries out engine effects with real processes.
//!
//! Commands run without a shell; each output line becomes an [`Event`].
//! Plugins are long-lived handler processes speaking `flipctl-plugin/1`
//! (JSON-RPC 2.0, one message per line) on stdin/stdout.
//!
//! The host only produces events; the caller owns the engine and the loop.
//! (The daemon will add sandboxing and timeouts here.)

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use flipctl_contract::protocol::{Initialize, Reply, PROTOCOL_VERSION};
use flipctl_contract::Handler;
use flipctl_engine::sim::Sim;
use flipctl_engine::{Effect, JobId, PluginRequest};
use serde_json::{json, Value};

/// Something that happened in a child process.
#[derive(Debug)]
pub enum Event {
    Line(JobId, String),
    Exit(JobId, Result<(), String>),
    Reply(String, Reply),
}

struct Plugin {
    stdin: ChildStdin,
    child: Child,
    next_id: u64,
}

pub struct Host {
    tx: Sender<Event>,
    jobs: BTreeMap<JobId, Arc<Mutex<Option<Child>>>>,
    plugins: BTreeMap<String, Plugin>,
}

impl Host {
    pub fn new(tx: Sender<Event>) -> Self {
        Self { tx, jobs: BTreeMap::new(), plugins: BTreeMap::new() }
    }

    /// Carries out effects. `handler` looks up an app's plugin process.
    pub fn run(&mut self, effects: Vec<Effect>, handler: impl Fn(&str) -> Option<Handler>) {
        for e in effects {
            match e {
                Effect::Spawn { job, exec, args, env, .. } => self.spawn(job, &exec, &args, &env),
                Effect::Kill { job } => {
                    if let Some(c) = self.jobs.remove(&job) {
                        if let Some(mut child) = c.lock().unwrap().take() {
                            let _ = child.kill();
                            let _ = child.wait();
                        }
                    }
                }
                Effect::Plugin { app, request } => {
                    let Some(h) = handler(&app) else { continue };
                    if let Err(err) = self.request(&app, &h, request) {
                        let _ = self.tx.send(Event::Reply(app, Reply { screen: None, toast: Some(err) }));
                    }
                }
            }
        }
    }

    fn spawn(&mut self, job: JobId, exec: &str, args: &[String], env: &[(String, String)]) {
        let child = Command::new(exec).args(args).envs(env.iter().map(|(k, v)| (k, v))).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(_) if exec == "flipctl-sim" => return self.simulate(job, args),
            Err(e) => {
                let _ = self.tx.send(Event::Exit(job, Err(format!("{exec}: {e}"))));
                return;
            }
        };
        let out = child.stdout.take().unwrap();
        let slot = Arc::new(Mutex::new(Some(child)));
        self.jobs.insert(job, slot.clone());
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(Event::Line(job, line)).is_err() {
                    return;
                }
            }
            let status = slot.lock().unwrap().take().map(|mut c| c.wait());
            let result = match status {
                Some(Ok(s)) if s.success() => Ok(()),
                Some(Ok(s)) => Err(format!("exited with {s}")),
                Some(Err(e)) => Err(e.to_string()),
                None => Ok(()), // killed
            };
            let _ = tx.send(Event::Exit(job, result));
        });
    }

    /// Runs the built-in simulator when `flipctl-sim` is not installed.
    fn simulate(&mut self, job: JobId, args: &[String]) {
        let Some(mut sim) = Sim::new(args, job.wrapping_mul(2654435761) ^ 0x5eed) else {
            let _ = self.tx.send(Event::Exit(job, Err("unknown simulation".into())));
            return;
        };
        let alive = Arc::new(Mutex::new(None::<Child>));
        self.jobs.insert(job, alive.clone());
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let dt = std::time::Duration::from_millis(sim.interval_ms() as u64);
            while let Some(lines) = sim.step() {
                std::thread::sleep(dt);
                if Arc::strong_count(&alive) == 1 {
                    return; // killed: the host dropped its handle
                }
                for l in lines {
                    let _ = tx.send(Event::Line(job, l));
                }
            }
            let _ = tx.send(Event::Exit(job, Ok(())));
        });
    }

    fn plugin(&mut self, app: &str, h: &Handler) -> Result<&mut Plugin, String> {
        if !self.plugins.contains_key(app) {
            let mut child = Command::new(&h.exec)
                .args(&h.args)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("{}: {e}", h.exec))?;
            let stdin = child.stdin.take().unwrap();
            let out = child.stdout.take().unwrap();
            let tx = self.tx.clone();
            let name = app.to_string();
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
                    let reply = if let Some(r) = msg.get("result") {
                        serde_json::from_value::<Reply>(r.clone()).ok()
                    } else if msg.get("method").and_then(Value::as_str) == Some("update") {
                        msg.get("params").cloned().and_then(|p| serde_json::from_value::<Reply>(p).ok())
                    } else {
                        msg.get("error").map(|e| Reply { screen: None, toast: Some(e.get("message").and_then(Value::as_str).unwrap_or("plugin error").to_string()) })
                    };
                    if let Some(r) = reply {
                        if tx.send(Event::Reply(name.clone(), r)).is_err() {
                            return;
                        }
                    }
                }
            });
            let mut p = Plugin { stdin, child, next_id: 0 };
            let init = Initialize { protocol: PROTOCOL_VERSION.into(), app: app.into() };
            send(&mut p, "initialize", serde_json::to_value(init).unwrap())?;
            self.plugins.insert(app.to_string(), p);
        }
        Ok(self.plugins.get_mut(app).unwrap())
    }

    fn request(&mut self, app: &str, h: &Handler, req: PluginRequest) -> Result<(), String> {
        let (method, params) = match req {
            PluginRequest::Render(r) => ("render", serde_json::to_value(r)),
            PluginRequest::Call(c) => ("call", serde_json::to_value(c)),
            PluginRequest::Input(i) => ("input", serde_json::to_value(i)),
        };
        let p = self.plugin(app, h)?;
        send(p, method, params.map_err(|e| e.to_string())?)
    }
}

fn send(p: &mut Plugin, method: &str, params: Value) -> Result<(), String> {
    p.next_id += 1;
    let msg = json!({"jsonrpc": "2.0", "id": p.next_id, "method": method, "params": params});
    writeln!(p.stdin, "{msg}").and_then(|_| p.stdin.flush()).map_err(|e| format!("plugin: {e}"))
}

impl Drop for Host {
    fn drop(&mut self) {
        for (_, c) in std::mem::take(&mut self.jobs) {
            if let Some(mut child) = c.lock().unwrap().take() {
                let _ = child.kill();
            }
        }
        for (_, mut p) in std::mem::take(&mut self.plugins) {
            let _ = p.child.kill();
        }
    }
}
