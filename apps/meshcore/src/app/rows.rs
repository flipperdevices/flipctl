//! The main page's list: the sections, the rows, and where the selector sits.
//!
//! Favorites, channels and contacts under their own headers, plus a row for a
//! stranger heard on the air. The selector never lands on a header, and a
//! section's header belongs with its first entry: arriving there from below
//! must not scroll the header away.

use super::{App, RowItem, Screen};
use crate::mesh::{self, Cmd, ContactItem, MsgTarget};
use crate::view;

impl App {
    /// Rebuild the rows from the contacts and channels, keeping the selection on
    /// the conversation it was on when that conversation still exists.
    pub fn build_rows(&mut self, keep: Option<MsgTarget>) {
        let mut rows = Vec::new();
        // The right-hand marks: a star for a conversation with something new,
        // a word for a favourite.
        let marks = |target: &MsgTarget, favourite: bool| {
            let mut marks = String::new();
            if self.chats.get(target).is_some_and(|chat| chat.unread) {
                marks.push('*');
            }
            if favourite {
                if !marks.is_empty() {
                    marks.push(' ');
                }
                marks.push_str("fav");
            }
            marks
        };

        let favourites: Vec<&ContactItem> = self.contacts.iter().filter(|c| c.favourite).collect();
        rows.push(RowItem::Header { title: "Favorites", count: favourites.len() });
        for contact in favourites {
            rows.push(RowItem::Entry {
                target: MsgTarget::Contact(contact.key),
                label: contact.name.clone(),
                tag: contact.kind.to_owned(),
                // The section already says "favourite"; a star is enough here.
                status: marks(&MsgTarget::Contact(contact.key), false),
            });
        }

        rows.push(RowItem::Header { title: "Channels", count: self.channels.len() });
        for channel in &self.channels {
            rows.push(RowItem::Entry {
                target: MsgTarget::Channel(channel.index),
                label: channel.name.clone(),
                tag: String::new(),
                status: marks(&MsgTarget::Channel(channel.index), false),
            });
        }

        rows.push(RowItem::Header { title: "Contacts", count: self.contacts.len() });
        for contact in &self.contacts {
            rows.push(RowItem::Entry {
                target: MsgTarget::Contact(contact.key),
                label: contact.name.clone(),
                tag: contact.kind.to_owned(),
                status: marks(&MsgTarget::Contact(contact.key), contact.favourite),
            });
        }

        // A message from a node outside the contact list is still a message: its
        // conversation gets a row of its own under the contacts.
        let mut unknown: Vec<MsgTarget> = self
            .chats
            .keys()
            .filter(|target| matches!(target, MsgTarget::Prefix(_)))
            .cloned()
            .collect();
        unknown.sort_by_key(|target| match target {
            MsgTarget::Prefix(prefix) => *prefix,
            _ => [0; 6],
        });
        for target in unknown {
            rows.push(RowItem::Entry {
                target: target.clone(),
                label: view::chat_heading(self, &target).0,
                tag: "node".to_owned(),
                status: {
                    let mark = marks(&target.clone(), false);
                    if mark.is_empty() {
                        "unknown".to_owned()
                    } else {
                        mark
                    }
                },
            });
        }

        self.rows = rows;
        let entries: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| matches!(row, RowItem::Entry { .. }).then_some(index))
            .collect();
        let kept =
            keep.and_then(|target| self.rows.iter().position(|row| row.target() == Some(&target)));
        self.main_sel = kept.or_else(|| entries.first().copied()).unwrap_or(0);
        self.main_scroll = scroll_for(self.main_sel, self.main_scroll, self.rows.len());
    }

    pub fn selected_target(&self) -> Option<MsgTarget> {
        self.rows.get(self.main_sel).and_then(|row| row.target()).cloned()
    }

    pub(super) fn select_entry(&mut self, step: isize) {
        let entries: Vec<usize> = self
            .rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| matches!(row, RowItem::Entry { .. }).then_some(index))
            .collect();
        if entries.is_empty() {
            return;
        }
        let at = entries.iter().position(|&index| index == self.main_sel).unwrap_or(0) as isize;
        let next = (at + step).rem_euclid(entries.len() as isize) as usize;
        self.main_sel = entries[next];
        self.main_scroll = scroll_for(self.main_sel, self.main_scroll, self.rows.len());
        self.reveal_section();
    }

    pub(super) fn jump_section(&mut self, step: isize) {
        let starts = view::section_starts(self);
        if starts.is_empty() {
            return;
        }
        let current =
            starts.iter().rposition(|&start| start <= self.main_sel).unwrap_or(0) as isize;
        let target = (current + step).rem_euclid(starts.len() as isize) as usize;
        let header = starts[target];
        if let Some((index, _)) = self
            .rows
            .iter()
            .enumerate()
            .skip(header)
            .find(|(_, row)| matches!(row, RowItem::Entry { .. }))
        {
            self.main_sel = index;
            self.main_scroll = scroll_for(index, self.main_scroll, self.rows.len());
            self.reveal_section();
        }
    }

    /// A section's header belongs with its first entry: arriving there from below
    /// must not leave the header one row above the viewport. The selector moves as
    /// far as the entry, and one more row shows what section it is in.
    fn reveal_section(&mut self) {
        let Some(header) = self.rows[..self.main_sel]
            .iter()
            .rposition(|row| matches!(row, RowItem::Header { .. }))
        else {
            return;
        };
        let first_entry = self
            .rows
            .iter()
            .enumerate()
            .skip(header + 1)
            .find(|(_, row)| matches!(row, RowItem::Entry { .. }))
            .map(|(index, _)| index);
        if first_entry == Some(self.main_sel) {
            self.main_scroll = self.main_scroll.min(header);
        }
    }

    pub(super) fn open_selected(&mut self) {
        let Some(target) = self.selected_target() else {
            return;
        };
        // A repeater, room server or sensor has no conversation to read: its
        // page is the Info card.
        let has_chat = match &target {
            MsgTarget::Contact(key) => self
                .contacts
                .iter()
                .find(|contact| &contact.key == key)
                .map(|contact| contact.kind == "chat")
                .unwrap_or(true),
            _ => true,
        };
        if has_chat {
            self.open_chat(target);
        } else {
            self.open_info();
        }
    }

    /// The Info page: the conversation's own details, its `meshcore://` card as
    /// a QR and the favourite toggle. A contact's card is built here, in the
    /// phone app's own format; a channel's link comes from the firmware, which
    /// holds its secret. A stranger heard by prefix has no full key, so its
    /// card carries no QR.
    pub(super) fn open_info(&mut self) {
        let Some(target) = self.selected_target() else {
            return;
        };
        self.info = Some(target.clone());
        self.info_uri.clear();
        self.screen = Screen::Info;
        match target {
            MsgTarget::Contact(key) => {
                if let Some(contact) = self.contacts.iter().find(|contact| contact.key == key) {
                    self.info_uri = mesh::contact_card(contact);
                }
            }
            MsgTarget::Channel(index) => self.link.send(Cmd::ExportChannel { index }),
            // A prefix heard on the air is not a full key: there is no card to
            // render and nothing to share.
            MsgTarget::Prefix(_) => {}
        }
    }

    pub(super) fn toggle_favourite(&mut self) {
        let Some(MsgTarget::Contact(key)) = self.info.clone() else {
            return;
        };
        let favourite = self
            .contacts
            .iter()
            .find(|contact| contact.key == key)
            .map(|contact| !contact.favourite)
            .unwrap_or(true);
        self.link.send(Cmd::SetFavourite { key, favourite });
    }

    pub fn open_chat(&mut self, target: MsgTarget) {
        self.chat = Some(target.clone());
        self.chats.entry(target.clone()).or_default().unread = false;
        // The main page's row still carries the star until it is rebuilt.
        self.build_rows(Some(target));
        self.screen = Screen::Chat;
        self.kb = None;
    }
}

/// The first visible row, moved only as far as keeps `selected` on screen.
pub(super) fn scroll_for(selected: usize, scroll: usize, total: usize) -> usize {
    let moved = if selected < scroll {
        selected
    } else if selected >= scroll + view::VISIBLE_ROWS {
        selected + 1 - view::VISIBLE_ROWS
    } else {
        scroll
    };
    moved.min(total.saturating_sub(view::VISIBLE_ROWS))
}
