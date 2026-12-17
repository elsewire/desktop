//! Secret drafts, scroll positions and send actions stay separate from cloud state.
use super::*;
use egui::{ScrollArea, TextEdit};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Pane {
    pub visible: bool,
    pub history: chat::History,
    peer: Option<u64>,
    card: String,
    verified: bool,
    drafts: HashMap<u64, String>,
}

pub(super) fn prefers_private(view: &View, peer: u64) -> bool {
    (view.secret.enabled || view.secret.peers.contains(&peer))
        && !view.messages.iter().any(|message| message.peer == peer)
}

fn draft_id(peer: u64) -> Id {
    Id::new(("secret-draft", peer))
}

impl Pane {
    pub fn open(&mut self, peer: Option<u64>) {
        self.visible = true;
        self.peer = peer;
        self.card.clear();
        self.verified = false;
    }

    pub fn receive(&mut self, ctx: &Context, view: &View, pending: Option<&Pending>) {
        if let Some(peer) = view.selected
            && prefers_private(view, peer)
        {
            self.open(Some(peer));
        }
        if view.queued
            && let Some(Pending::SecretSend(peer, text)) = pending
            && self.drafts.get(peer) == Some(text)
        {
            self.drafts.remove(peer);
            ctx.data_mut(|data| data.remove::<egui::text_edit::TextEditState>(draft_id(*peer)));
        }
        if self.peer.is_some_and(|id| view.secret.peers.contains(&id)) {
            self.card.clear();
            self.verified = false;
        }
    }
}

impl App {
    pub(super) fn private_chat(&mut self, ctx: &Context) {
        let ready = self.ready();
        egui::TopBottomPanel::top("private-header").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(ready, egui::Button::new("Back to cloud"))
                    .clicked()
                {
                    self.private.open(None);
                    self.private.visible = false;
                    ctx.request_repaint();
                }
                ui.colored_label(LIME, "Secret Chats");
                if !self.view.secret.card.is_empty() && ui.button("Copy my public card").clicked() {
                    ctx.copy_text(self.view.secret.card.clone());
                }
            });
        });
        let Some(peer) = self
            .private
            .peer
            .and_then(|id| self.view.peers.iter().find(|p| p.id == id))
        else {
            egui::CentralPanel::default().show(ctx, |ui| self.private_contacts(ui));
            return;
        };
        let id = peer.id;
        let username = peer.username.clone();
        let paired = self.view.secret.peers.contains(&id);
        egui::TopBottomPanel::top("private-contact").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(ready, egui::Button::new("Contacts"))
                    .clicked()
                {
                    self.private.open(None);
                    ctx.request_repaint();
                }
                ui.heading(format!("@{username} · ID {id}"));
                ui.label(if paired {
                    "Verified device · End-to-end encrypted"
                } else {
                    "Not paired"
                });
            });
        });
        if !paired {
            egui::CentralPanel::default().show(ctx, |ui| {
                ScrollArea::vertical().id_salt(("pair", id)).show(ui, |ui| {
                    self.pair_form(ui, id, &username);
                });
            });
            return;
        }
        egui::TopBottomPanel::bottom("private-composer").show(ctx, |ui| {
            let ready = self.ready();
            let text = self.private.drafts.entry(id).or_default();
            if let Some(text) =
                chat::draft_editor(ui, draft_id(id), text, ready, "Encrypted message")
            {
                self.submit(ctx, Action::SecretSend { peer: id, text });
            }
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            let ready = self.ready();
            let scroll_id = Id::new(("secret-history", id));
            if let Some(key) =
                self.private
                    .history
                    .show(ui, id, scroll_id, &self.view.secret.messages, ready)
            {
                self.submit(ctx, Action::SecretRetry(key));
            }
        });
    }

    fn private_contacts(&mut self, ui: &mut Ui) {
        ui.heading("Choose a device");
        ui.label("Use Find in the cloud list to look up a username, then open Secret Chats for that contact.");
        if self.view.secret.card.is_empty() {
            self.create_card(ui);
        }
        ScrollArea::vertical()
            .id_salt("private-contacts")
            .show(ui, |ui| {
                for peer in self.view.peers.iter() {
                    let label = if self.view.secret.peers.contains(&peer.id) {
                        "Paired"
                    } else {
                        "Pair device"
                    };
                    if ui
                        .button(format!("@{}  ·  {label}", peer.username))
                        .clicked()
                    {
                        self.private.open(Some(peer.id));
                    }
                }
            });
    }

    fn create_card(&mut self, ui: &mut Ui) {
        if ui
            .add_enabled(self.ready(), primary("Create my device card"))
            .clicked()
        {
            self.submit(ui.ctx(), Action::InitCard);
        }
    }

    fn pair_form(&mut self, ui: &mut Ui, id: u64, username: &str) {
        ui.set_max_width(580.);
        ui.add_space(16.);
        ui.heading("Pair these two devices");
        ui.label("Exchange public cards in person or over an independently authenticated channel. Never trust a card received only through this server.");
        ui.label("Signing out, expiry or losing this device removes access. Lock instead to keep local history. This preview has no forward secrecy.");
        if self.view.secret.card.is_empty() {
            self.create_card(ui);
            return;
        }
        ui.label("Your public card");
        ui.add(
            egui::Label::new(&self.view.secret.card)
                .selectable(true)
                .wrap(),
        );
        ui.separator();
        ui.label(format!("Public card from @{username} · ID {id}"));
        let field = TextEdit::multiline(&mut self.private.card)
            .id(Id::new(("card", id)))
            .desired_rows(3)
            .char_limit(4096)
            .desired_width(f32::INFINITY);
        if ui.add(field).changed() {
            self.private.verified = false;
        }
        let card = self.private.card.trim();
        if !card.is_empty() {
            ui.label("Check the full card before confirming. Replacing a paired device requires signing out.");
            ui.add(egui::Label::new(card).wrap());
        }
        ui.checkbox(
            &mut self.private.verified,
            format!("I checked this exact card directly with @{username}."),
        );
        let enabled = self.ready() && self.private.verified && !card.is_empty();
        if ui
            .add_enabled(enabled, primary("Pair this device"))
            .clicked()
        {
            self.submit(
                ui.ctx(),
                Action::Pair {
                    peer: id,
                    card: card.to_owned(),
                },
            );
        }
    }
}
