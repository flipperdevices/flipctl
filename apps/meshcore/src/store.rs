//! The conversation history on disk, one log per module.
//!
//! The panel closes an app by killing it, so a message is appended the moment
//! it lands rather than written on exit. One JSON object per line; a torn last
//! line from a kill mid-write is skipped on the next load. The format was
//! picked over SQLite because the app has no C dependencies in its cross image
//! and a conversation is small: a few thousand short lines read back in one go.
//!
//! A send's outcome is appended when it is known, as a line of its own that
//! marks the message it belongs to: the log is append-only, and rewriting it on
//! every ack would put a whole conversation on the line for one word. The file
//! is rewritten only when it has outgrown the window the page keeps.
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
use crate::mesh::{ChannelItem, MsgTarget};

/// One line of the log. The target is a string so the file outlives the type:
/// `contact:<64 hex>`, `channel:<index>:<8 hex>` or `prefix:<12 hex>`. A status
/// line names the message it closes as the text and clock it was appended with.
#[derive(Serialize, Deserialize)]
struct Record {
    /// `msg` for a message, `status` for the outcome of one already logged.
    #[serde(default = "message_op")]
    op: String,
    target: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    mine: bool,
    #[serde(default)]
    at: u32,
    /// Absent from logs written before the send states existed.
    #[serde(default)]
    status: Option<SendStatus>,
}

fn message_op() -> String {
    "msg".to_owned()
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

/// One module's conversations, as its log holds them. The channels say which
/// tag each slot carried when the lines were written: a slot that has been
/// refilled is a different channel, and its predecessor's lines are dropped.
pub fn load(key: &PublicKey, channels: &[ChannelItem]) -> HashMap<MsgTarget, ChatData> {
    let Some(dir) = dir() else {
        return HashMap::new();
    };
    load_from(&dir, key, channels)
}

/// Append one message to the module's log. A failure is logged and otherwise
/// ignored: losing a log line is not worth stopping the conversation over.
pub fn append(key: &PublicKey, channels: &[ChannelItem], target: &MsgTarget, message: &Message) {
    let record = Record {
        op: message_op(),
        target: target_name(target, channels),
        text: message.text.clone(),
        mine: message.mine,
        at: message.at,
        status: message.status,
    };
    write(key, &record);
}

/// Append the outcome of a send that was already logged: `delivered` or
/// `failed`, matched on load by the clock and text the message went out with.
pub fn update(
    key: &PublicKey,
    channels: &[ChannelItem],
    target: &MsgTarget,
    at: u32,
    text: &str,
    status: SendStatus,
) {
    let record = Record {
        op: "status".to_owned(),
        target: target_name(target, channels),
        text: text.to_owned(),
        mine: true,
        at,
        status: Some(status),
    };
    write(key, &record);
}

fn write(key: &PublicKey, record: &Record) {
    let Some(dir) = dir() else {
        return;
    };
    let path = log_path(&dir, key);
    if let Some(parent) = path.parent() {
        if let Err(err) = std::fs::create_dir_all(parent) {
            eprintln!("[meshcore] cannot create {}: {err}", parent.display());
            return;
        }
    }
    let Ok(mut line) = serde_json::to_string(record) else {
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

fn load_from(
    dir: &Path,
    key: &PublicKey,
    channels: &[ChannelItem],
) -> HashMap<MsgTarget, ChatData> {
    let mut chats: HashMap<MsgTarget, ChatData> = HashMap::new();
    let path = log_path(dir, key);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return chats;
    };
    for line in text.lines() {
        let Ok(record) = serde_json::from_str::<Record>(line) else {
            // A kill mid-write leaves a torn tail; the rest of the log is whole.
            continue;
        };
        let Some(target) = parse_target(&record.target, channels) else {
            continue;
        };
        if record.op != message_op() {
            let Some(status) = record.status else {
                continue;
            };
            if let Some(chat) = chats.get_mut(&target) {
                // The oldest send still waiting is the one this line closes:
                // a status is written in the order its message went out.
                if let Some(message) = chat.messages.iter_mut().find(|message| {
                    message.mine
                        && message.text == record.text
                        && message.at == record.at
                        && message.status == Some(SendStatus::Sending)
                }) {
                    message.status = Some(status);
                }
            }
            continue;
        }
        let chat = chats.entry(target).or_default();
        chat.messages.push(Message {
            text: record.text,
            mine: record.mine,
            at: record.at,
            status: record.status,
        });
    }
    let mut trimmed = false;
    for chat in chats.values_mut() {
        for message in chat.messages.iter_mut() {
            if message.mine {
                // A line still calling a send "sending" died with the process
                // that was sending it; one from before the states existed was
                // delivered long ago.
                message.status = Some(match message.status {
                    Some(SendStatus::Sending) => SendStatus::Failed,
                    Some(status) => status,
                    None => SendStatus::Delivered,
                });
            }
        }
        let len = chat.messages.len();
        if len > HISTORY_LIMIT {
            chat.messages.drain(..len - HISTORY_LIMIT);
            trimmed = true;
        }
    }
    // The log only ever appends, so a file that has outgrown the window is
    // rewritten with that window: the file must not grow without end.
    if trimmed {
        rewrite(&path, &chats, channels);
    }
    chats
}

fn rewrite(path: &Path, chats: &HashMap<MsgTarget, ChatData>, channels: &[ChannelItem]) {
    let mut text = String::new();
    for (target, chat) in chats {
        for message in &chat.messages {
            let record = Record {
                op: message_op(),
                target: target_name(target, channels),
                text: message.text.clone(),
                mine: message.mine,
                at: message.at,
                status: message.status,
            };
            match serde_json::to_string(&record) {
                Ok(line) => {
                    text.push_str(&line);
                    text.push('\n');
                }
                Err(err) => eprintln!("[meshcore] cannot serialise a log line: {err}"),
            }
        }
    }
    let tmp = path.with_extension("jsonl.tmp");
    match std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, path)) {
        Ok(()) => {}
        Err(err) => {
            eprintln!("[meshcore] cannot rewrite {}: {err}", path.display());
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

/// The module's own file: the key's hex, so two radios never share a history.
fn log_path(dir: &Path, key: &PublicKey) -> PathBuf {
    dir.join(format!("{}.jsonl", encode(key.as_bytes())))
}

fn target_name(target: &MsgTarget, channels: &[ChannelItem]) -> String {
    match target {
        MsgTarget::Contact(key) => format!("contact:{}", encode(key.as_bytes())),
        MsgTarget::Prefix(prefix) => format!("prefix:{}", encode(prefix)),
        MsgTarget::Channel(index) => {
            let tag = channels
                .iter()
                .find(|channel| channel.index == *index)
                .map_or([0; 4], |channel| channel.tag);
            format!("channel:{index}:{}", encode(tag))
        }
    }
}

fn parse_target(name: &str, channels: &[ChannelItem]) -> Option<MsgTarget> {
    let mut parts = name.split(':');
    match parts.next()? {
        "channel" => {
            let index: u8 = parts.next()?.parse().ok()?;
            // Lines from before the tag carry the slot alone; a tag that does
            // not match the channel in that slot now is another channel's.
            if let Some(tag) = parts.next() {
                let tag: [u8; 4] = decode(tag)?.try_into().ok()?;
                let current = channels.iter().find(|channel| channel.index == index)?;
                if current.tag != tag {
                    return None;
                }
            }
            Some(MsgTarget::Channel(index))
        }
        "contact" => Some(MsgTarget::Contact(PublicKey::from_slice(&decode(parts.next()?)?)?)),
        "prefix" => Some(MsgTarget::Prefix(decode(parts.next()?)?.try_into().ok()?)),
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

    fn channel(index: u8, tag: u8) -> ChannelItem {
        ChannelItem { index, name: format!("channel {index}"), tag: [tag; 4] }
    }

    /// A line written straight to this directory, as the round-trip tests want.
    fn append_at(
        dir: &Path,
        key: &PublicKey,
        channels: &[ChannelItem],
        target: &MsgTarget,
        message: &Message,
    ) {
        let path = log_path(dir, key);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let record = Record {
            op: message_op(),
            target: target_name(target, channels),
            text: message.text.clone(),
            mine: message.mine,
            at: message.at,
            status: message.status,
        };
        let mut line = serde_json::to_string(&record).unwrap();
        line.push('\n');
        let mut file = std::fs::OpenOptions::new().create(true).append(true).open(&path).unwrap();
        file.write_all(line.as_bytes()).unwrap();
    }

    #[test]
    fn a_log_comes_back_keyed_by_module_and_target() {
        let dir = scratch("roundtrip");
        let key = PublicKey::new([7; 32]);
        let other = PublicKey::new([9; 32]);
        let channels = vec![channel(2, 1)];
        let channel_target = MsgTarget::Channel(2);
        let contact = MsgTarget::Contact(PublicKey::new([3; 32]));
        append_at(
            &dir,
            &key,
            &channels,
            &channel_target,
            &Message { text: "hello".to_owned(), mine: false, at: 1_700_000_000, status: None },
        );
        append_at(
            &dir,
            &key,
            &channels,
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
            &channels,
            &channel_target,
            &Message { text: "elsewhere".to_owned(), mine: false, at: 1, status: None },
        );

        let chats = load_from(&dir, &key, &channels);
        assert_eq!(chats.len(), 2);
        assert_eq!(chats[&channel_target].messages[0].text, "hello");
        assert!(!chats[&channel_target].messages[0].mine);
        assert_eq!(chats[&contact].messages[0].text, "direct");
        assert!(chats[&contact].messages[0].mine);
        assert_eq!(
            load_from(&dir, &other, &channels)[&channel_target].messages[0].text,
            "elsewhere"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_sends_outcome_comes_back_from_the_log() {
        let dir = scratch("outcome");
        let key = PublicKey::new([7; 32]);
        let channels = vec![channel(0, 1)];
        let target = MsgTarget::Channel(0);
        let path = log_path(&dir, &key);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            &path,
            concat!(
                r#"{"target":"channel:0:01010101","text":"lost","mine":true,"at":10,"status":"sending"}"#,
                "\n",
                r#"{"target":"channel:0:01010101","text":"kept","mine":true,"at":11,"status":"sending"}"#,
                "\n",
                r#"{"op":"status","target":"channel:0:01010101","text":"lost","mine":true,"at":10,"status":"failed"}"#,
                "\n",
                r#"{"op":"status","target":"channel:0:01010101","text":"kept","mine":true,"at":11,"status":"delivered"}"#,
                "\n"
            ),
        )
        .unwrap();
        let chats = load_from(&dir, &key, &channels);
        let messages = &chats[&target].messages;
        assert_eq!(messages[0].status, Some(SendStatus::Failed), "the failure was logged");
        assert_eq!(messages[1].status, Some(SendStatus::Delivered), "the ack was logged");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_log_from_before_the_send_states_still_reads() {
        let dir = scratch("old-format");
        let key = PublicKey::new([7; 32]);
        let channels = vec![channel(0, 1)];
        let channel_target = MsgTarget::Channel(0);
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
        let chats = load_from(&dir, &key, &channels);
        let messages = &chats[&channel_target].messages;
        assert_eq!(messages[0].status, Some(SendStatus::Delivered));
        assert_eq!(messages[1].status, None);
        // A line still "sending" died with the process that was sending it.
        assert_eq!(messages[2].status, Some(SendStatus::Failed));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refilled_slot_keeps_its_old_history_out() {
        let dir = scratch("refill");
        let key = PublicKey::new([7; 32]);
        let target = MsgTarget::Channel(3);
        let tag_one = vec![channel(3, 1)];
        append_at(
            &dir,
            &key,
            &tag_one,
            &target,
            &Message { text: "first channel".to_owned(), mine: false, at: 1, status: None },
        );
        // The slot is refilled with another channel: the tag moved.
        let tag_two = vec![channel(3, 2)];
        assert!(load_from(&dir, &key, &tag_two).is_empty(), "another channel's history");
        append_at(
            &dir,
            &key,
            &tag_two,
            &target,
            &Message { text: "second channel".to_owned(), mine: false, at: 2, status: None },
        );
        let chats = load_from(&dir, &key, &tag_two);
        assert_eq!(chats[&target].messages.len(), 1);
        assert_eq!(chats[&target].messages[0].text, "second channel");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_log_that_outgrew_the_window_is_rewritten() {
        let dir = scratch("rewrite");
        let key = PublicKey::new([7; 32]);
        let channels = vec![channel(0, 1)];
        let target = MsgTarget::Channel(0);
        let path = log_path(&dir, &key);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut text = String::new();
        for at in 0..(HISTORY_LIMIT as u32 + 2) {
            text.push_str(&format!(
                "{{\"target\":\"channel:0:01010101\",\"text\":\"m{at}\",\"mine\":false,\"at\":{at}}}\n"
            ));
        }
        std::fs::write(&path, text).unwrap();
        let chats = load_from(&dir, &key, &channels);
        assert_eq!(chats[&target].messages.len(), HISTORY_LIMIT);
        // The file now holds the window, not everything it ever did.
        let lines = std::fs::read_to_string(&path).unwrap().lines().count();
        assert_eq!(lines, HISTORY_LIMIT);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_torn_last_line_is_skipped() {
        let dir = scratch("torn");
        let key = PublicKey::new([7; 32]);
        let channels = vec![channel(0, 1)];
        append_at(
            &dir,
            &key,
            &channels,
            &MsgTarget::Channel(0),
            &Message { text: "whole".to_owned(), mine: false, at: 2, status: None },
        );
        // A kill mid-write leaves a line without its closing brace.
        let path = log_path(&dir, &key);
        let mut text = std::fs::read_to_string(&path).unwrap();
        text.push_str("{\"target\":\"channel:0:01010101\",\"text\":\"tor");
        std::fs::write(&path, text).unwrap();

        let chats = load_from(&dir, &key, &channels);
        assert_eq!(chats[&MsgTarget::Channel(0)].messages.len(), 1);
        assert_eq!(chats[&MsgTarget::Channel(0)].messages[0].text, "whole");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
