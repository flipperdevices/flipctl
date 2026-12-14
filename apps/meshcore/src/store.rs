//! The conversation history on disk, one log per module.
//!
//! The panel closes an app by killing it, so a message is appended the moment
//! it lands rather than written on exit. One JSON object per line; a torn last
//! line from a kill mid-write is skipped on the next load. The format was
//! picked over SQLite because the app has no C dependencies in its cross image
//! and a conversation is small: a few thousand short lines read back in one go.
//!
//! The log is keyed by the module's own public key: another radio has its own
//! contacts, its own channels, and therefore its own conversations.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use meshcore::hex::{decode, encode};
use meshcore::PublicKey;

use crate::app::{ChatData, Message, SendStatus, HISTORY_LIMIT};
use crate::mesh::MsgTarget;

/// One line of the log. The target is a string so the file outlives the type:
/// `contact:<64 hex>`, `channel:<index>` or `prefix:<12 hex>`.
#[derive(Serialize, Deserialize)]
struct Record {
    target: String,
    text: String,
    mine: bool,
    at: u32,
    /// Absent from logs written before the send states existed.
    #[serde(default)]
    status: Option<SendStatus>,
}

/// Where the logs live for this run: `MESHCORE_CHATS` names a directory
/// outright, which is what tests and a desk run use.
pub fn dir() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os("MESHCORE_CHATS") {
        return Some(PathBuf::from(named));
    }
    // A test that drives `key()` must not write into the person's history.
    if cfg!(test) {
        return None;
    }
    let base = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| {
        std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
    })?;
    Some(base.join("meshcore/chats"))
}

/// One module's conversations, as its log holds them.
pub fn load(key: &PublicKey) -> HashMap<MsgTarget, ChatData> {
    let Some(dir) = dir() else {
        return HashMap::new();
    };
    load_from(&dir, key)
}

/// Append one message to the module's log. A failure is logged and otherwise
/// ignored: losing a log line is not worth stopping the conversation over.
pub fn append(key: &PublicKey, target: &MsgTarget, message: &Message) {
    let Some(dir) = dir() else {
        return;
    };
    append_at(&dir, key, target, message);
}

fn load_from(dir: &Path, key: &PublicKey) -> HashMap<MsgTarget, ChatData> {
    let mut chats: HashMap<MsgTarget, ChatData> = HashMap::new();
    let Ok(text) = std::fs::read_to_string(log_path(dir, key)) else {
        return chats;
    };
    for line in text.lines() {
        let Ok(record) = serde_json::from_str::<Record>(line) else {
            // A kill mid-write leaves a torn tail; the rest of the log is whole.
            continue;
        };
        let Some(target) = parse_target(&record.target) else {
            continue;
        };
        let chat = chats.entry(target).or_default();
        let mut message =
            Message { text: record.text, mine: record.mine, at: record.at, status: record.status };
        if message.mine {
            // A log line still calling a send "sending" died with the process
            // that was sending it; one from before the states existed was
            // delivered long ago.
            message.status = Some(match message.status {
                Some(SendStatus::Sending) => SendStatus::Failed,
                Some(status) => status,
                None => SendStatus::Delivered,
            });
        }
        chat.messages.push(message);
        // An old file can outgrow the page's own cap; keep the newest slice.
        let len = chat.messages.len();
        if len > HISTORY_LIMIT {
            chat.messages.drain(..len - HISTORY_LIMIT);
        }
    }
    chats
}

fn append_at(dir: &Path, key: &PublicKey, target: &MsgTarget, message: &Message) {
    let path = log_path(dir, key);
    if let Some(parent) = path.parent() {
        if let Err(err) = std::fs::create_dir_all(parent) {
            eprintln!("[meshcore] cannot create {}: {err}", parent.display());
            return;
        }
    }
    let record = Record {
        target: target_name(target),
        text: message.text.clone(),
        mine: message.mine,
        at: message.at,
        status: message.status,
    };
    let Ok(mut line) = serde_json::to_string(&record) else {
        return;
    };
    line.push('\n');
    match std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        Ok(mut file) => {
            if let Err(err) = file.write_all(line.as_bytes()) {
                eprintln!("[meshcore] cannot write {}: {err}", path.display());
            }
        }
        Err(err) => eprintln!("[meshcore] cannot open {}: {err}", path.display()),
    }
}

/// The module's own file: the key's hex, so two radios never share a history.
fn log_path(dir: &Path, key: &PublicKey) -> PathBuf {
    dir.join(format!("{}.jsonl", encode(key.as_bytes())))
}

fn target_name(target: &MsgTarget) -> String {
    match target {
        MsgTarget::Contact(key) => format!("contact:{}", encode(key.as_bytes())),
        MsgTarget::Prefix(prefix) => format!("prefix:{}", encode(prefix)),
        MsgTarget::Channel(index) => format!("channel:{index}"),
    }
}

fn parse_target(name: &str) -> Option<MsgTarget> {
    let (kind, value) = name.split_once(':')?;
    match kind {
        "channel" => Some(MsgTarget::Channel(value.parse().ok()?)),
        "contact" => Some(MsgTarget::Contact(PublicKey::from_slice(&decode(value)?)?)),
        "prefix" => Some(MsgTarget::Prefix(decode(value)?.try_into().ok()?)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("meshcore-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_log_comes_back_keyed_by_module_and_target() {
        let dir = scratch("roundtrip");
        let key = PublicKey::new([7; 32]);
        let other = PublicKey::new([9; 32]);
        let channel = MsgTarget::Channel(2);
        let contact = MsgTarget::Contact(PublicKey::new([3; 32]));
        append_at(
            &dir,
            &key,
            &channel,
            &Message { text: "hello".to_owned(), mine: false, at: 1_700_000_000, status: None },
        );
        append_at(
            &dir,
            &key,
            &contact,
            &Message {
                text: "direct".to_owned(),
                mine: true,
                at: 1_700_000_060,
                status: Some(SendStatus::Delivered),
            },
        );
        // Another module's log is a different file.
        append_at(
            &dir,
            &other,
            &channel,
            &Message { text: "elsewhere".to_owned(), mine: false, at: 1, status: None },
        );

        let chats = load_from(&dir, &key);
        assert_eq!(chats.len(), 2);
        assert_eq!(chats[&channel].messages[0].text, "hello");
        assert!(!chats[&channel].messages[0].mine);
        assert_eq!(chats[&contact].messages[0].text, "direct");
        assert!(chats[&contact].messages[0].mine);
        assert_eq!(load_from(&dir, &other)[&channel].messages[0].text, "elsewhere");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_log_from_before_the_send_states_still_reads() {
        let dir = scratch("old-format");
        let key = PublicKey::new([7; 32]);
        let channel = MsgTarget::Channel(0);
        let path = log_path(&dir, &key);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        // Lines as the log wrote them before the states existed: no status at
        // all. Ours were delivered long ago; theirs carry no mark.
        std::fs::write(
            &path,
            concat!(
                r#"{"target":"channel:0","text":"old one","mine":true,"at":3}"#,
                "\n",
                r#"{"target":"channel:0","text":"old two","mine":false,"at":4}"#,
                "\n",
                r#"{"target":"channel:0","text":"cut off","mine":true,"at":5,"status":"sending"}"#,
                "\n"
            ),
        )
        .unwrap();
        let chats = load_from(&dir, &key);
        let messages = &chats[&channel].messages;
        assert_eq!(messages[0].status, Some(SendStatus::Delivered));
        assert_eq!(messages[1].status, None);
        // A line still "sending" died with the process that was sending it.
        assert_eq!(messages[2].status, Some(SendStatus::Failed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_torn_last_line_is_skipped() {
        let dir = scratch("torn");
        let key = PublicKey::new([7; 32]);
        append_at(
            &dir,
            &key,
            &MsgTarget::Channel(0),
            &Message { text: "whole".to_owned(), mine: false, at: 2, status: None },
        );
        // A kill mid-write leaves a line without its closing brace.
        let path = log_path(&dir, &key);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("{\"target\":\"channel:0\",\"text\":\"tor");
        std::fs::write(&path, text).unwrap();

        let chats = load_from(&dir, &key);
        assert_eq!(chats[&MsgTarget::Channel(0)].messages.len(), 1);
        assert_eq!(chats[&MsgTarget::Channel(0)].messages[0].text, "whole");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
