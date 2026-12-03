//! The FlipCTL engine: apps, navigation, jobs and data binding.
//!
//! It does no I/O. Frontends feed it [`Action`]s and field edits; it answers
//! with [`Effect`]s (start a command, ask a plugin for a screen) that the
//! host carries out: the daemon with real processes, the browser showroom
//! with simulators. Results come back through [`Engine::job_line`],
//! [`Engine::job_exit`] and [`Engine::plugin_reply`].

pub mod bind;
pub mod sim;

use std::collections::BTreeMap;

use flipctl_contract::protocol::{CallParams, InputParams, Render, Reply, State};
use flipctl_contract::{
    Action, AppManifest, Key, List, ListItem, Node, Parse, Record, Screen, Softkey, Softkeys, Stack, Text, TextSize, Tone,
};
use serde::Serialize;

pub use bind::Ctx;

/// Where an app came from, which decides who may change it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    /// Ships with the device.
    System,
    /// Installed by the owner.
    Installed,
    /// Made on the fly (by an agent); goes away on restart.
    Ephemeral,
}

pub struct App {
    pub manifest: AppManifest,
    pub tier: Tier,
}

pub type JobId = u64;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Done,
    Failed(String),
    Cancelled,
}

pub struct Job {
    pub id: JobId,
    pub app: String,
    pub command: String,
    pub parse: Parse,
    pub state: JobState,
    pub lines: Vec<String>,
    pub records: Vec<Record>,
}

const MAX_LINES: usize = 400;

/// Work for the host.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// Start `exec args...` (no shell) and report each output line.
    Spawn { job: JobId, app: String, exec: String, args: Vec<String>, timeout_secs: u32 },
    Kill { job: JobId },
    /// Send a level 1 request to the app's handler process.
    Plugin { app: String, request: PluginRequest },
}

#[derive(Clone, Debug, PartialEq)]
pub enum PluginRequest {
    Render(Render),
    Call(CallParams),
    Input(InputParams),
}

#[derive(Clone, Debug)]
struct View {
    app: String,
    screen: String,
    /// A screen a plugin sent (level 1); replaces the manifest's.
    dynamic: Option<Screen>,
}

pub struct Pending {
    pub manifest: AppManifest,
    pub tier: Tier,
}

pub const HOME: &str = "home";

#[derive(Default)]
pub struct Engine {
    apps: BTreeMap<String, App>,
    jobs: BTreeMap<JobId, Job>,
    latest: BTreeMap<String, JobId>,
    next_job: JobId,
    stack: Vec<View>,
    forms: BTreeMap<String, BTreeMap<String, String>>,
    pending: Vec<Pending>,
    toast: Option<String>,
    /// Bumped on every change, so frontends know when to redraw.
    pub revision: u64,
}

impl Engine {
    pub fn new() -> Self {
        Self { stack: vec![View { app: HOME.into(), screen: "main".into(), dynamic: None }], ..Default::default() }
    }

    fn touch(&mut self) {
        self.revision += 1;
    }

    // ---- registry -------------------------------------------------------

    /// Adds or replaces an app. Apps that are not system apps and ask for
    /// capabilities wait for the owner to allow them on the device.
    pub fn register(&mut self, manifest: AppManifest, tier: Tier) -> Result<bool, String> {
        manifest.validate().map_err(|e| e.to_string())?;
        let id = manifest.metadata.id.to_string();
        if id == HOME {
            return Err("\"home\" is reserved".into());
        }
        if let Some(old) = self.apps.get(&id) {
            if old.tier == Tier::System && tier != Tier::System {
                return Err(format!("{id} is a system app"));
            }
        }
        self.touch();
        let granted = self.apps.get(&id).map(|a| a.manifest.spec.capabilities.covers(&manifest.spec.capabilities)).unwrap_or(false);
        if tier == Tier::System || manifest.spec.capabilities.is_empty() || granted {
            self.apps.insert(id, App { manifest, tier });
            Ok(true)
        } else {
            self.pending.retain(|p| p.manifest.metadata.id != manifest.metadata.id);
            self.pending.push(Pending { manifest, tier });
            Ok(false)
        }
    }

    pub fn remove(&mut self, id: &str) -> Result<(), String> {
        match self.apps.get(id) {
            None => return Err(format!("no app {id}")),
            Some(a) if a.tier == Tier::System => return Err(format!("{id} is a system app")),
            _ => {}
        }
        self.apps.remove(id);
        self.stack.retain(|v| v.app != id);
        self.touch();
        Ok(())
    }

    pub fn apps(&self) -> impl Iterator<Item = &App> {
        self.apps.values()
    }

    pub fn app(&self, id: &str) -> Option<&App> {
        self.apps.get(id)
    }

    pub fn pending(&self) -> &[Pending] {
        &self.pending
    }

    // ---- state ----------------------------------------------------------

    /// Identifies the screen being shown; changes when navigation does.
    pub fn location(&self) -> String {
        let v = self.stack.last().unwrap();
        format!("{}/{}/{}/{}", self.stack.len(), v.app, v.screen, self.pending.len())
    }

    pub fn current_app(&self) -> &str {
        &self.stack.last().unwrap().app
    }

    pub fn job(&self, id: JobId) -> Option<&Job> {
        self.jobs.get(&id)
    }

    pub fn latest_job(&self, app: &str) -> Option<&Job> {
        self.latest.get(app).and_then(|j| self.jobs.get(j))
    }

    /// Takes the pending toast, if any.
    pub fn take_toast(&mut self) -> Option<String> {
        self.toast.take()
    }

    pub fn form(&self, app: &str) -> BTreeMap<String, String> {
        self.forms.get(app).cloned().unwrap_or_default()
    }

    fn state(&self, app: &str) -> State {
        let records = self.latest_job(app).map(|j| j.records.iter().rev().take(50).rev().cloned().collect()).unwrap_or_default();
        State { form: self.form(app), records }
    }

    /// The screen to show now, with bindings resolved.
    pub fn screen(&self) -> Screen {
        if let Some(p) = self.pending.first() {
            return approval_screen(p);
        }
        let v = self.stack.last().unwrap();
        if v.app == HOME {
            return self.launcher();
        }
        let Some(app) = self.apps.get(&v.app) else { return message("Missing app", &v.app) };
        let base = match &v.dynamic {
            Some(s) => s.clone(),
            None => match app.manifest.spec.screens.get(&v.screen) {
                Some(s) => s.clone(),
                None if app.manifest.spec.handler.is_some() => message(&app.manifest.metadata.title, "Loading..."),
                None => message("Missing screen", &v.screen),
            },
        };
        let form = self.form_with_defaults(&v.app, &base);
        let job = self.latest_job(&v.app);
        let empty: Vec<Record> = Vec::new();
        let no_lines: Vec<String> = Vec::new();
        let ctx = Ctx {
            form: &form,
            records: job.map(|j| &j.records).unwrap_or(&empty),
            lines: job.map(|j| &j.lines).unwrap_or(&no_lines),
            job_state: match job.map(|j| &j.state) {
                None => "idle",
                Some(JobState::Running) => "running",
                Some(JobState::Done) => "done",
                Some(JobState::Failed(_)) => "failed",
                Some(JobState::Cancelled) => "cancelled",
            },
        };
        ctx.resolve(&base)
    }

    fn form_with_defaults(&self, app: &str, screen: &Screen) -> BTreeMap<String, String> {
        let mut form = BTreeMap::new();
        screen.body.walk(&mut |n| match n {
            Node::Input(i) => {
                form.insert(i.id.clone(), i.value.clone().unwrap_or_default());
            }
            Node::Toggle(t) => {
                form.insert(t.id.clone(), t.value.to_string());
            }
            Node::Select(s) => {
                form.insert(s.id.clone(), s.value.clone().or_else(|| s.options.first().cloned()).unwrap_or_default());
            }
            _ => {}
        });
        if let Some(f) = self.forms.get(app) {
            form.extend(f.clone());
        }
        form
    }

    fn launcher(&self) -> Screen {
        let mut apps: Vec<&App> = self.apps.values().collect();
        apps.sort_by_key(|a| (a.manifest.metadata.category.clone(), a.manifest.metadata.title.clone()));
        let items: Vec<ListItem> = apps
            .iter()
            .map(|a| ListItem {
                label: a.manifest.metadata.title.clone(),
                detail: match a.tier {
                    Tier::Ephemeral => Some("agent".into()),
                    _ => Some(a.manifest.metadata.category.clone()).filter(|c| !c.is_empty()),
                },
                action: Some(Action::Open(a.manifest.metadata.id.to_string())),
            })
            .collect();
        Screen {
            title: Some("FlipCTL".into()),
            softkeys: Softkeys::default(),
            body: Node::List(List { items: flipctl_contract::Data::Value(items), empty: Some("No apps yet".into()), style: Default::default() }),
        }
    }

    // ---- input ----------------------------------------------------------

    /// Performs an action from the current screen.
    pub fn act(&mut self, action: &Action) -> Vec<Effect> {
        self.touch();
        let app = self.current_app().to_string();
        match action {
            Action::Back => {
                if self.stack.len() > 1 {
                    self.stack.pop();
                }
                vec![]
            }
            Action::Home => {
                self.stack.truncate(1);
                vec![]
            }
            Action::Go(screen) => {
                self.stack.push(View { app: app.clone(), screen: screen.clone(), dynamic: None });
                self.render_effect(&app, screen)
            }
            Action::Open(id) => {
                let Some(a) = self.apps.get(id) else {
                    self.toast = Some(format!("No app {id}"));
                    return vec![];
                };
                let entry = a.manifest.spec.entry.clone();
                self.stack.push(View { app: id.clone(), screen: entry.clone(), dynamic: None });
                self.render_effect(id, &entry)
            }
            Action::Run(cmd) => self.run(&app, cmd),
            Action::Cancel => self.cancel(&app),
            Action::Call(c) => {
                if self.apps.get(&app).and_then(|a| a.manifest.spec.handler.as_ref()).is_none() {
                    return vec![];
                }
                let state = self.state(&app);
                vec![Effect::Plugin { app, request: PluginRequest::Call(CallParams { method: c.method().into(), params: c.params(), state }) }]
            }
            Action::Confirm(id) | Action::Reject(id) => {
                if let Some(i) = self.pending.iter().position(|p| p.manifest.metadata.id.as_str() == id) {
                    let p = self.pending.remove(i);
                    if matches!(action, Action::Confirm(_)) {
                        self.toast = Some(format!("Allowed {}", p.manifest.metadata.title));
                        self.apps.insert(id.clone(), App { manifest: p.manifest, tier: p.tier });
                    } else {
                        self.toast = Some(format!("Denied {}", p.manifest.metadata.title));
                    }
                }
                vec![]
            }
        }
    }

    fn render_effect(&self, app: &str, screen: &str) -> Vec<Effect> {
        match self.apps.get(app) {
            Some(a) if a.manifest.spec.handler.is_some() && !a.manifest.spec.screens.contains_key(screen) => {
                vec![Effect::Plugin { app: app.into(), request: PluginRequest::Render(Render { screen: screen.into(), state: self.state(app) }) }]
            }
            _ => vec![],
        }
    }

    fn run(&mut self, app: &str, cmd: &str) -> Vec<Effect> {
        let Some(c) = self.apps.get(app).and_then(|a| a.manifest.spec.commands.get(cmd)).cloned() else { return vec![] };
        let mut fx = self.cancel(app);
        let screen = self.screen();
        let form = self.form_with_defaults(app, &screen);
        let ctx = Ctx { form: &form, records: &[], lines: &[], job_state: "idle" };
        let args = c.args.iter().map(|a| ctx.template(a, None)).collect();
        self.next_job += 1;
        let id = self.next_job;
        self.jobs.insert(id, Job { id, app: app.into(), command: cmd.into(), parse: c.parse, state: JobState::Running, lines: vec![], records: vec![] });
        if let Some(old) = self.latest.insert(app.into(), id) {
            self.jobs.remove(&old);
        }
        fx.push(Effect::Spawn { job: id, app: app.into(), exec: c.exec, args, timeout_secs: c.timeout_secs });
        fx
    }

    fn cancel(&mut self, app: &str) -> Vec<Effect> {
        match self.latest.get(app).and_then(|j| self.jobs.get_mut(j)) {
            Some(j) if j.state == JobState::Running => {
                j.state = JobState::Cancelled;
                vec![Effect::Kill { job: j.id }]
            }
            _ => vec![],
        }
    }

    /// Sets a form field on the current screen.
    pub fn set_field(&mut self, id: &str, value: String) {
        let app = self.current_app().to_string();
        self.forms.entry(app).or_default().insert(id.into(), value);
        self.touch();
    }

    /// Steps a number, toggle or select field by `delta` (from Left/Right).
    pub fn adjust(&mut self, id: &str, delta: i32) {
        let screen = self.screen();
        let mut next = None;
        screen.body.walk(&mut |n| match n {
            Node::Input(i) if i.id == id => {
                let step = i.step.unwrap_or(1.0);
                let cur: f64 = i.value.as_deref().unwrap_or("0").parse().unwrap_or(0.0);
                let mut v = cur + step * delta as f64;
                if let Some(m) = i.min {
                    v = v.max(m);
                }
                if let Some(m) = i.max {
                    v = v.min(m);
                }
                let decimals = format!("{step}").split('.').nth(1).map(|d| d.len()).unwrap_or(0);
                next = Some(format!("{v:.decimals$}"));
            }
            Node::Toggle(t) if t.id == id => next = Some((!t.value).to_string()),
            Node::Select(s) if s.id == id && !s.options.is_empty() => {
                let cur = s.value.as_ref().and_then(|v| s.options.iter().position(|o| o == v)).unwrap_or(0) as i32;
                let n = s.options.len() as i32;
                next = Some(s.options[(cur + delta).rem_euclid(n) as usize].clone());
            }
            _ => {}
        });
        if let Some(v) = next {
            self.set_field(id, v);
        }
    }

    /// A key for a focused surface (level 2).
    pub fn surface_key(&mut self, surface: &str, key: Key) -> Vec<Effect> {
        let app = self.current_app().to_string();
        vec![Effect::Plugin { app, request: PluginRequest::Input(InputParams { surface: surface.into(), key }) }]
    }

    // ---- results from the host -------------------------------------------

    pub fn job_line(&mut self, job: JobId, line: &str) {
        let Some(j) = self.jobs.get_mut(&job) else { return };
        if j.state != JobState::Running {
            return;
        }
        j.lines.push(line.to_string());
        if j.lines.len() > MAX_LINES {
            j.lines.remove(0);
        }
        if j.parse == Parse::Jsonl {
            if let Ok(serde_json::Value::Object(o)) = serde_json::from_str(line) {
                j.records.push(o);
                if j.records.len() > MAX_LINES {
                    j.records.remove(0);
                }
            }
        }
        self.revision += 1;
    }

    pub fn job_exit(&mut self, job: JobId, result: Result<(), String>) {
        let Some(j) = self.jobs.get_mut(&job) else { return };
        if j.state == JobState::Running {
            j.state = match result {
                Ok(()) => JobState::Done,
                Err(e) => JobState::Failed(e),
            };
            self.revision += 1;
        }
    }

    /// A plugin answered `render` or `call`, or pushed an update.
    pub fn plugin_reply(&mut self, app: &str, reply: Reply) {
        if let Some(t) = reply.toast {
            self.toast = Some(t);
        }
        if let Some(s) = reply.screen {
            if let Some(v) = self.stack.iter_mut().rev().find(|v| v.app == app) {
                v.dynamic = Some(s);
            }
        }
        self.touch();
    }
}

fn message(title: &str, text: &str) -> Screen {
    Screen {
        title: Some(title.into()),
        softkeys: Softkeys::default(),
        body: Node::Text(Text { text: text.into(), size: TextSize::Normal, tone: Tone::Dim, align: Default::default(), style: Default::default() }),
    }
}

fn approval_screen(p: &Pending) -> Screen {
    let m = &p.manifest.metadata;
    let mut lines = vec![Node::Text(Text { text: m.title.clone(), size: TextSize::Large, tone: Tone::Normal, align: Default::default(), style: Default::default() })];
    if let Some(o) = &m.owner {
        lines.push(Node::Text(Text { text: format!("from {}", o.agent), size: TextSize::Small, tone: Tone::Dim, align: Default::default(), style: Default::default() }));
    }
    lines.push(Node::Text(Text {
        text: format!("wants: {}", p.manifest.spec.capabilities.names().join(", ")),
        size: TextSize::Normal,
        tone: Tone::Danger,
        align: Default::default(),
        style: Default::default(),
    }));
    let id = m.id.to_string();
    Screen {
        title: Some("Allow app?".into()),
        softkeys: Softkeys {
            escape: Some(Softkey { label: "Deny".into(), action: Action::Reject(id.clone()), disabled: false }),
            run: Some(Softkey { label: "Allow".into(), action: Action::Confirm(id), disabled: false }),
            ..Default::default()
        },
        body: Node::Stack(Stack { gap: 2, children: lines, ..Default::default() }),
    }
}
