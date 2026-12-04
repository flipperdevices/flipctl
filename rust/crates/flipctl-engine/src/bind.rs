//! Turns a screen with bindings and `{templates}` into a concrete screen.
//!
//! Sources: `records` (JSON lines from the app's latest job), `lines` (raw
//! output as `{line}` records), `last` (the last record); prefix with a
//! command name (`scan.records`) to read that command's latest job.
//! Templates read `form.<id>`, `job.state`, `job.count`, `last.<field>`,
//! the same per command (`scan.state`), and inside list bindings, the
//! record's own fields.

use std::collections::BTreeMap;

use flipctl_contract::{Action, Binding, Data, ListItem, Node, Record, Screen};
use serde_json::Value;

/// One command's latest output.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    pub records: &'a [Record],
    pub lines: &'a [String],
    /// `idle`, `running`, `done`, `failed` or `cancelled`.
    pub state: &'a str,
}

impl Source<'static> {
    pub const IDLE: Self = Source { records: &[], lines: &[], state: "idle" };
}

/// What a screen can read.
pub struct Ctx<'a> {
    pub form: &'a BTreeMap<String, String>,
    /// The app's most recent job (`records`, `job.state`, `last.x`).
    pub latest: Source<'a>,
    /// Each command's latest job (`scan.records`, `scan.state`).
    pub commands: BTreeMap<String, Source<'a>>,
}

impl Ctx<'_> {
    fn lookup(&self, key: &str, rec: Option<&Record>) -> Option<String> {
        if let Some(r) = rec {
            if let Some(v) = r.get(key) {
                return Some(cell(v));
            }
        }
        if let Some(id) = key.strip_prefix("form.") {
            return self.form.get(id).cloned();
        }
        let (src, rest) = match key.split_once('.') {
            Some(("job", rest)) => (self.latest, rest),
            Some((cmd, rest)) if self.commands.contains_key(cmd) => (self.commands[cmd], rest),
            _ => (self.latest, key),
        };
        if let Some(f) = rest.strip_prefix("last.") {
            return src.records.last().and_then(|r| r.get(f)).map(cell);
        }
        match rest {
            "state" => Some(src.state.to_string()),
            "count" => Some(src.records.len().to_string()),
            _ => None,
        }
    }

    /// Replaces `{key}` with its value; unknown keys become empty.
    pub fn template(&self, s: &str, rec: Option<&Record>) -> String {
        if !s.contains('{') {
            return s.to_string();
        }
        let mut out = String::new();
        let mut rest = s;
        while let Some(i) = rest.find('{') {
            out.push_str(&rest[..i]);
            match rest[i..].find('}') {
                Some(j) => {
                    let key = rest[i + 1..i + j].trim();
                    out.push_str(&self.lookup(key, rec).unwrap_or_default());
                    rest = &rest[i + j + 1..];
                }
                None => {
                    out.push_str(&rest[i..]);
                    rest = "";
                }
            }
        }
        out + rest
    }

    fn action(&self, a: &Action, rec: Option<&Record>) -> Action {
        let mut v = serde_json::to_value(a).unwrap_or(Value::Null);
        template_strings(&mut v, &|s| self.template(s, rec));
        serde_json::from_value(v).unwrap_or_else(|_| a.clone())
    }

    /// The records a binding selects, after filtering, de-duplicating,
    /// sorting and limiting.
    pub fn select(&self, b: &Binding) -> Vec<Record> {
        let (src, what) = match b.bind.split_once('.') {
            Some(("job", w)) => (self.latest, w),
            Some((cmd, w)) => (self.commands.get(cmd).copied().unwrap_or(Source::IDLE), w),
            None => (self.latest, b.bind.as_str()),
        };
        let mut recs: Vec<Record> = match what {
            "lines" => src
                .lines
                .iter()
                .map(|l| {
                    let mut r = Record::new();
                    r.insert("line".into(), Value::String(l.clone()));
                    r
                })
                .collect(),
            "last" => src.records.last().cloned().into_iter().collect(),
            _ => src.records.to_vec(),
        };
        if !b.filter.is_empty() {
            recs.retain(|r| b.filter.iter().all(|(k, want)| r.get(k).map(cell).as_deref() == Some(self.template(want, None).as_str())));
        }
        if let Some(key) = &b.latest_by {
            // Keep the last record per key, in order of first appearance.
            let mut order: Vec<String> = Vec::new();
            let mut last: BTreeMap<String, Record> = BTreeMap::new();
            for r in recs {
                let k = r.get(key).map(cell).unwrap_or_default();
                if !last.contains_key(&k) {
                    order.push(k.clone());
                }
                last.insert(k, r);
            }
            recs = order.into_iter().filter_map(|k| last.remove(&k)).collect();
        }
        if let Some(key) = &b.sort {
            recs.sort_by(|a, b| compare(a.get(key), b.get(key)));
            if b.desc {
                recs.reverse();
            }
            if let Some(n) = b.limit {
                recs.truncate(n);
            }
        } else if let Some(n) = b.limit {
            let skip = recs.len().saturating_sub(n);
            recs.drain(..skip);
        }
        recs
    }

    fn number(&self, b: &Binding) -> Option<f64> {
        let recs = self.select(b);
        let r = recs.last()?;
        let v = match &b.field {
            Some(f) => r.get(f)?,
            None => r.values().next()?,
        };
        num(v)
    }

    fn series(&self, b: &Binding) -> Vec<f64> {
        let f = b.field.clone().unwrap_or_default();
        self.select(b).iter().filter_map(|r| r.get(&f).and_then(num)).collect()
    }

    fn items(&self, b: &Binding) -> Vec<ListItem> {
        self.select(b)
            .iter()
            .map(|r| ListItem {
                label: match (&b.label, &b.field) {
                    (Some(t), _) => self.template(t, Some(r)),
                    (None, Some(f)) => r.get(f).map(cell).unwrap_or_default(),
                    (None, None) => r.values().next().map(cell).unwrap_or_default(),
                },
                detail: b.detail.as_ref().map(|t| self.template(t, Some(r))),
                icon: b.icon.as_ref().map(|t| self.template(t, Some(r))),
                action: b.action.as_ref().map(|a| self.action(a, Some(r))),
                toggle: b.toggle.as_ref().map(|t| truthy(&self.template(t, Some(r)))),
            })
            .collect()
    }

    /// Resolves every binding and template in `screen`.
    pub fn resolve(&self, screen: &Screen) -> Screen {
        let mut s = screen.clone();
        s.title = s.title.map(|t| self.template(&t, None));
        for role in flipctl_contract::SoftkeyRole::ALL {
            if let Some(k) = s.softkeys.get_mut(role) {
                k.label = self.template(&k.label, None);
                k.action = self.action(&k.action, None);
            }
        }
        s.body.walk_mut(&mut |n| self.resolve_node(n));
        s
    }

    fn resolve_node(&self, n: &mut Node) {
        match n {
            Node::Text(t) => t.text = self.template(&t.text, None),
            Node::Button(b) => {
                b.label = self.template(&b.label, None);
                b.action = self.action(&b.action, None);
            }
            Node::List(l) => {
                let items = match &l.items {
                    Data::Bind(b) => self.items(b),
                    Data::Value(v) => v
                        .iter()
                        .map(|i| ListItem {
                            label: self.template(&i.label, None),
                            detail: i.detail.as_ref().map(|d| self.template(d, None)),
                            icon: i.icon.clone(),
                            action: i.action.as_ref().map(|a| self.action(a, None)),
                            toggle: i.toggle,
                        })
                        .collect(),
                };
                l.items = Data::Value(items);
                l.empty = l.empty.as_ref().map(|e| self.template(e, None));
            }
            Node::Input(i) => {
                if let Some(v) = self.form.get(&i.id) {
                    i.value = Some(v.clone());
                }
            }
            Node::Toggle(t) => {
                if let Some(v) = self.form.get(&t.id) {
                    t.value = v == "true";
                }
            }
            Node::Select(s) => {
                if let Some(v) = self.form.get(&s.id) {
                    s.value = Some(v.clone());
                }
            }
            Node::Table(t) => {
                if let Data::Bind(b) = &t.rows {
                    t.rows = Data::Value(self.select(b));
                }
            }
            Node::Progress(p) => {
                p.label = p.label.as_ref().map(|l| self.template(l, None));
                if let Some(Data::Bind(b)) = &p.value {
                    p.value = self.number(b).map(Data::Value);
                }
            }
            Node::Gauge(g) => {
                g.label = self.template(&g.label, None);
                if let Data::Bind(b) = &g.value {
                    g.value = Data::Value(self.number(b).unwrap_or(f64::NAN));
                }
            }
            Node::Chart(c) => {
                c.label = c.label.as_ref().map(|l| self.template(l, None));
                if let Data::Bind(b) = &c.values {
                    c.values = Data::Value(self.series(b));
                }
            }
            _ => {}
        }
    }
}

/// A JSON value as display text.
pub fn cell(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.is_finite() => format!("{}", (f * 100.0).round() / 100.0),
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

fn truthy(s: &str) -> bool {
    matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes" | "on")
}

fn num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(*b as u8 as f64),
        _ => None,
    }
}

fn compare(a: Option<&Value>, b: Option<&Value>) -> std::cmp::Ordering {
    match (a.and_then(num), b.and_then(num)) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        _ => a.map(cell).cmp(&b.map(cell)),
    }
}

fn template_strings(v: &mut Value, f: &impl Fn(&str) -> String) {
    match v {
        Value::String(s) => *s = f(s),
        Value::Array(a) => a.iter_mut().for_each(|x| template_strings(x, f)),
        Value::Object(o) => o.values_mut().for_each(|x| template_strings(x, f)),
        _ => {}
    }
}
