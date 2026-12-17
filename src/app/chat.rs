use super::*;
use crate::model::{Message, Peer};
use egui::{Align, Frame, Label, Layout, ScrollArea, TextEdit, TopBottomPanel, vec2};
use std::collections::HashMap;

const PAGE: usize = 100;
const LIMIT: usize = 4096;

#[derive(Default)]
pub(super) struct Inbox {
    lookup: String,
    selected: Option<u64>,
    drafts: HashMap<u64, String>,
    pub(super) history: History,
}

#[derive(Default)]
pub(super) struct History {
    messages: HashMap<u64, Vec<usize>>,
    earlier: HashMap<u64, usize>,
}

fn composer_id(peer: u64) -> Id {
    Id::new(("draft", peer))
}

impl Inbox {
    fn open(&mut self, ctx: &Context, peer: u64) {
        self.selected = Some(peer);
        ctx.memory_mut(|m| m.request_focus(composer_id(peer)));
        ctx.request_repaint();
    }

    pub(super) fn update(&mut self, ctx: &Context, view: &mut View, pending: Option<Pending>) {
        let exists = |id| view.peers.iter().any(|peer| peer.id == id);
        self.selected = self.selected.filter(|&id| exists(id));
        if let Some(id) = view.selected.take().filter(|&id| exists(id)) {
            self.lookup.clear();
            self.open(ctx, id);
        } else if matches!(pending, Some(Pending::Lookup)) {
            ctx.memory_mut(|m| m.request_focus(Id::new("lookup")));
        }
        if view.queued
            && let Some(Pending::Send(id, text)) = pending
            && self.drafts.get(&id) == Some(&text)
        {
            self.drafts.remove(&id);
            ctx.data_mut(|d| d.remove::<egui::text_edit::TextEditState>(composer_id(id)));
        }
    }
}

fn panel(fill: Color32) -> Frame {
    Frame::new()
        .fill(fill)
        .inner_margin(egui::Margin::symmetric(16, 12))
}

fn name(peer: &Peer) -> &str {
    if peer.display_name.trim().is_empty() {
        &peer.username
    } else {
        &peer.display_name
    }
}

fn avatar(ui: &mut Ui, peer: &Peer) {
    let (rect, _) = ui.allocate_exact_size(vec2(38., 38.), egui::Sense::hover());
    let colors = [
        Color32::from_rgb(201, 188, 255),
        LIME,
        Color32::from_rgb(147, 220, 218),
        Color32::from_rgb(255, 195, 153),
    ];
    ui.painter()
        .circle_filled(rect.center(), 19., colors[peer.id as usize % colors.len()]);
    let initial = name(peer)
        .trim()
        .chars()
        .next()
        .unwrap_or('?')
        .to_uppercase();
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        initial,
        egui::FontId::proportional(19.),
        INK,
    );
}

fn identity(ui: &mut Ui, peer: &Peer, detail: String) {
    avatar(ui, peer);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = 2.;
        ui.add(Label::new(RichText::new(name(peer)).strong().size(16.)).truncate());
        ui.add(Label::new(RichText::new(detail).color(MUTED).size(13.)).truncate());
    });
}

fn draft_error(text: &str) -> Option<&'static str> {
    if text.len() > LIMIT {
        Some("Message exceeds 4096 bytes")
    } else if text.contains('\0') {
        Some("Remove null characters")
    } else if !text.is_empty() && text.trim().is_empty() {
        Some("Type more than spaces")
    } else {
        None
    }
}

impl App {
    pub(super) fn chat(&mut self, ctx: &Context) {
        let wide = ctx.content_rect().width() >= 760.;
        if !self.confirm_logout {
            if !self.private.visible && shortcut(ctx, Key::K) {
                if !wide {
                    self.inbox.selected = None;
                }
                ctx.memory_mut(|m| m.request_focus(Id::new("lookup")));
            }
            if shortcut(ctx, Key::R) {
                self.submit(ctx, Action::Poll);
            }
        }
        TopBottomPanel::top("account")
            .frame(panel(PANEL))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    self.brand(ui);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add_enabled(self.ready(), egui::Button::new("Sign out…"))
                            .clicked()
                        {
                            self.confirm_logout = true;
                        }
                        if ui.button("Lock").on_hover_text("Ctrl+L").clicked() {
                            self.submit(ctx, Action::Lock);
                        }
                        let label = if self.ready() {
                            "Refresh"
                        } else {
                            "Working…"
                        };
                        if ui
                            .add_enabled(self.ready(), egui::Button::new(label))
                            .on_hover_text("Ctrl+R")
                            .clicked()
                        {
                            self.submit(ctx, Action::Poll);
                        }
                    });
                });
                ui.add(
                    Label::new(RichText::new(&self.view.me).color(MUTED).size(14.))
                        .truncate()
                        .selectable(true),
                )
                .on_hover_text(&self.view.me);
                ui.horizontal_wrapped(|ui| {
                    if !self.private.visible
                        && ui
                            .add_enabled(self.ready(), egui::Button::new("Secret Chats"))
                            .clicked()
                    {
                        self.private.open(self.inbox.selected);
                    }
                    let mut enabled = self.view.secret.enabled;
                    if ui
                        .add_enabled(
                            self.ready(),
                            egui::Checkbox::new(&mut enabled, "Start new chats as secret"),
                        )
                        .changed()
                    {
                        self.submit(ctx, Action::PreferSecret(enabled));
                    }
                });
                feedback(ui, &self.view);
            });

        if self.private.visible {
            self.private_chat(ctx);
            return;
        }
        if wide {
            egui::SidePanel::left("inbox")
                .frame(panel(PANEL))
                .resizable(false)
                .default_width(306.)
                .show(ctx, |ui| self.conversations(ui));
        } else if self.inbox.selected.is_none() {
            egui::CentralPanel::default()
                .frame(panel(PANEL))
                .show(ctx, |ui| self.conversations(ui));
            return;
        }

        if let Some(peer) = self.inbox.selected {
            TopBottomPanel::top("peer")
                .frame(panel(INK))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        if !wide && ui.button("Back").clicked() {
                            self.inbox.selected = None;
                            ctx.request_repaint();
                        }
                        if let Some(p) = self.view.peers.iter().find(|p| p.id == peer) {
                            identity(
                                ui,
                                p,
                                format!("@{}   ·   Cloud   ·   ID {}", p.username, p.id),
                            );
                        }
                    });
                });
            TopBottomPanel::bottom("composer")
                .frame(panel(PANEL))
                .show(ctx, |ui| self.compose(ui, peer));
            egui::CentralPanel::default()
                .frame(panel(INK))
                .show(ctx, |ui| self.history(ui, peer));
        } else {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.add_space((ui.available_height() * 0.4 - 40.).max(0.));
                ui.vertical_centered(|ui| {
                    ui.add(egui::Image::new((self.logo.id(), vec2(60., 60.))).corner_radius(15));
                    ui.add_space(8.);
                    ui.heading("Start a conversation");
                    ui.colored_label(MUTED, "Find a username or choose a chat.");
                    ui.add_space(6.);
                    if ui.button("Find someone   Ctrl+K").clicked() {
                        ctx.memory_mut(|m| m.request_focus(Id::new("lookup")));
                    }
                });
            });
        }
    }

    fn conversations(&mut self, ui: &mut Ui) {
        ui.heading("Messages");
        ui.horizontal(|ui| {
            let input = ui.add(
                TextEdit::singleline(&mut self.inbox.lookup)
                    .id(Id::new("lookup"))
                    .hint_text("@username    Ctrl+K")
                    .margin(9)
                    .desired_width(ui.available_width() - 88.),
            );
            let handle = self.inbox.lookup.trim().trim_start_matches('@');
            let submit = ui
                .add_enabled(self.ready() && !handle.is_empty(), primary("Find"))
                .clicked()
                || (input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)));
            if submit && !handle.is_empty() {
                self.submit(ui.ctx(), Action::Lookup(handle.to_owned()));
            }
        });
        ui.add_space(8.);
        ScrollArea::vertical()
            .id_salt("conversations")
            .show(ui, |ui| {
                if self.view.peers.is_empty() {
                    ui.colored_label(MUTED, "Look up a username to start a chat.");
                }
                for peer in self.view.peers.iter() {
                    let latest = self
                        .inbox
                        .history
                        .messages
                        .get(&peer.id)
                        .and_then(|list| list.last())
                        .map(|&i| &self.view.messages[i]);
                    let preview = match latest {
                        Some(m) if !m.text.is_empty() => {
                            let prefix = if m.outgoing { "You · " } else { "" };
                            format!("{prefix}{}", m.text.lines().next().unwrap_or_default())
                        }
                        _ => format!("@{}", peer.username),
                    };
                    let (rect, response) = ui
                        .allocate_exact_size(vec2(ui.available_width(), 60.), egui::Sense::click());
                    let selected = Some(peer.id) == self.inbox.selected;
                    if selected || response.hovered() || response.has_focus() {
                        ui.painter().rect_filled(
                            rect,
                            10.,
                            if selected {
                                Color32::from_rgb(49, 55, 33)
                            } else {
                                EDGE
                            },
                        );
                    }
                    if response.has_focus() {
                        ui.painter()
                            .rect_stroke(rect, 10., (1., LIME), egui::StrokeKind::Inside);
                    }
                    let mut row = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(rect.shrink(8.))
                            .layout(Layout::left_to_right(Align::Center)),
                    );
                    identity(&mut row, peer, preview);
                    if response
                        .on_hover_text(format!("@{}   ·   ID {}", peer.username, peer.id))
                        .clicked()
                    {
                        if private::prefers_private(&self.view, peer.id) {
                            self.private.open(Some(peer.id));
                        } else {
                            self.inbox.open(ui.ctx(), peer.id);
                        }
                    }
                }
            });
    }

    fn compose(&mut self, ui: &mut Ui, peer: u64) {
        let ready = self.ready();
        let text = self.inbox.drafts.entry(peer).or_default();
        let id = composer_id(peer);
        if let Some(text) = draft_editor(ui, id, text, ready, "Write a message") {
            self.submit(ui.ctx(), Action::Send { peer, text });
        }
    }

    fn history(&mut self, ui: &mut Ui, peer: u64) {
        let ready = self.ready();
        let scroll_id = Id::new(("messages", peer));
        if let Some(id) = self
            .inbox
            .history
            .show(ui, peer, scroll_id, &self.view.messages, ready)
        {
            self.submit(ui.ctx(), Action::Retry(id));
        }
    }
}

pub(super) fn draft_editor(
    ui: &mut Ui,
    id: Id,
    text: &mut String,
    ready: bool,
    hint: &str,
) -> Option<String> {
    let mut send = false;
    ui.horizontal(|ui| {
        let input_width = ui.available_width() - 100.;
        let input = ScrollArea::vertical()
            .id_salt(id)
            .max_height(122.)
            .max_width(input_width)
            .show(ui, |ui| {
                ui.add(
                    TextEdit::multiline(text)
                        .id(id)
                        .hint_text(hint)
                        .desired_width(f32::INFINITY)
                        .desired_rows(1)
                        .margin(10)
                        .return_key(egui::KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter)),
                )
            })
            .inner;
        // Enter can also open a conversation earlier in this frame. Never
        // send a saved draft with the same keystroke that revealed it.
        let enter = input.has_focus()
            && !input.gained_focus()
            && ui.input(|i| {
                i.events.iter().any(|event| {
                    matches!(event,
                        egui::Event::Key {
                            key: Key::Enter,
                            pressed: true,
                            repeat: false,
                            modifiers,
                            ..
                        } if modifiers.is_none()
                    )
                })
            });
        let enabled = ready && !text.is_empty() && draft_error(text).is_none();
        send = ui
            .add_enabled(enabled, primary("Send").min_size(vec2(80., 38.)))
            .clicked()
            || (enabled && enter);
    });
    if let Some(error) = draft_error(text) {
        ui.colored_label(ALERT, error);
    } else {
        ui.label(
            RichText::new(format!(
                "Enter to send    ·    Shift+Enter for a new line    ·    {} / {LIMIT} bytes",
                text.len()
            ))
            .size(13.)
            .color(MUTED),
        );
    }
    if send {
        let text = text.clone();
        ui.memory_mut(|m| m.request_focus(id));
        Some(text)
    } else {
        None
    }
}

impl History {
    pub(super) fn index(&mut self, messages: &[Message]) {
        self.messages.clear();
        for (index, message) in messages.iter().enumerate() {
            self.messages.entry(message.peer).or_default().push(index);
        }
    }

    pub(super) fn show(
        &mut self,
        ui: &mut Ui,
        peer: u64,
        scroll_id: Id,
        messages: &[Message],
        ready: bool,
    ) -> Option<String> {
        let Some(rows) = self.messages.get(&peer) else {
            ui.vertical_centered(|ui| {
                ui.add_space(36.);
                ui.heading("No messages yet");
                ui.colored_label(MUTED, "Check the username above before sending.");
            });
            return None;
        };
        let count = self.earlier.entry(peer).or_insert(PAGE);
        let mut retry = None;
        ScrollArea::vertical()
            .id_salt(scroll_id)
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let start = rows.len().saturating_sub(*count);
                if start > 0 && ui.button("Show earlier messages").clicked() {
                    *count += PAGE;
                }
                for &index in &rows[start..] {
                    let message = &messages[index];
                    if bubble(ui, message, ready) {
                        retry = Some(message.request_id.clone());
                    }
                }
            });
        retry
    }
}

fn bubble(ui: &mut Ui, message: &Message, ready: bool) -> bool {
    let (align, fill) = if message.outgoing {
        (Align::Max, Color32::from_rgb(47, 57, 30))
    } else {
        (Align::Min, PANEL)
    };
    let width = (ui.available_width() * 0.78).min(660.);
    let mut retry = false;
    ui.with_layout(Layout::top_down(align), |ui| {
        Frame::new()
            .fill(fill)
            .corner_radius(13)
            .inner_margin(egui::Margin::symmetric(14, 10))
            .show(ui, |ui| {
                ui.set_max_width(width);
                let body = if message.text.is_empty() {
                    "Attachment unavailable on desktop"
                } else {
                    &message.text
                };
                ui.add(Label::new(body).selectable(true).wrap().halign(Align::Min));
                if message.outgoing {
                    let (status, color) = match message.status.as_str() {
                        "pending" => ("Pending", MUTED),
                        "failed" => ("Failed", ALERT),
                        "accepted" => ("Accepted", MUTED),
                        "delivered" => ("Delivered", LIME),
                        _ => ("Status unavailable", MUTED),
                    };
                    ui.label(RichText::new(status).size(12.).color(color));
                    if message.status == "pending" {
                        retry = ui.add_enabled(ready, egui::Button::new("Retry")).clicked();
                    }
                }
            });
    });
    retry
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_limit_counts_utf8_bytes() {
        assert!(draft_error(" \n\t").is_some());
        assert!(draft_error("text\0").is_some());
        let exact = "🐾".repeat(1024);
        assert!(draft_error(&exact).is_none());
        assert!(draft_error(&(exact + "a")).is_some());
    }

    #[test]
    fn saved_draft_does_not_clear_new_edits_or_other_chats() {
        let ctx = Context::default();
        let mut inbox = Inbox::default();
        inbox.drafts.insert(1, "new".into());
        inbox.drafts.insert(2, "other".into());
        let mut view = View {
            queued: true,
            ..Default::default()
        };
        inbox.update(&ctx, &mut view, Some(Pending::Send(1, "old".into())));
        assert_eq!(inbox.drafts[&1], "new");
        inbox.update(&ctx, &mut view, Some(Pending::Send(1, "new".into())));
        assert!(!inbox.drafts.contains_key(&1));
        assert_eq!(inbox.drafts[&2], "other");
    }
}
