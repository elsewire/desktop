use crate::model::{Action, Screen, View};
use eframe::egui::{self, Color32, Context, Id, Key, Modifiers, RichText, Ui};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod auth;
mod chat;
mod private;

const INK: Color32 = Color32::from_rgb(15, 16, 18);
const PANEL: Color32 = Color32::from_rgb(26, 28, 31);
const EDGE: Color32 = Color32::from_rgb(54, 57, 61);
const TEXT: Color32 = Color32::from_rgb(242, 243, 244);
const MUTED: Color32 = Color32::from_rgb(173, 178, 186);
const LIME: Color32 = Color32::from_rgb(224, 255, 0);
const ALERT: Color32 = Color32::from_rgb(255, 158, 146);
const INTERVAL: Duration = Duration::from_secs(3);

pub struct App {
    tx: SyncSender<Action>,
    rx: Receiver<View>,
    logo: egui::TextureHandle,
    view: View,
    pending: Option<Pending>,
    deferred: Option<Action>,
    offline: bool,
    interval: Duration,
    next_poll: Instant,
    form: auth::Form,
    inbox: chat::Inbox,
    private: private::Pane,
    confirm_logout: bool,
}

enum Pending {
    Code,
    Lookup,
    Send(u64, String),
    SecretSend(u64, String),
    Poll,
    Lock,
    Logout,
    Account,
}

fn theme(ctx: &Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals(egui::Visuals::dark());
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8., 7.);
        style.spacing.button_padding = egui::vec2(12., 7.);
        style.interaction.selectable_labels = false;
        for kind in [egui::TextStyle::Body, egui::TextStyle::Button] {
            style
                .text_styles
                .insert(kind, egui::FontId::proportional(15.));
        }
        let v = &mut style.visuals;
        v.panel_fill = INK;
        v.window_fill = PANEL;
        v.extreme_bg_color = INK;
        // A blinking caret would redraw the entire window even in an idle vault.
        v.text_cursor.blink = false;
        v.text_cursor.stroke.color = LIME;
        v.selection.bg_fill = Color32::from_rgb(78, 91, 39);
        v.selection.stroke = egui::Stroke::new(1.5_f32, LIME);
        v.widgets.noninteractive.bg_stroke.color = EDGE;
        v.widgets.noninteractive.fg_stroke.color = TEXT;
        v.widgets.inactive.fg_stroke.color = TEXT;
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, EDGE);
        for w in [&mut v.widgets.hovered, &mut v.widgets.active] {
            w.bg_stroke = egui::Stroke::new(1.5_f32, LIME);
        }
        for w in [
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            w.corner_radius = 8.into();
        }
    });
}

fn primary(label: &str) -> egui::Button<'_> {
    egui::Button::new(RichText::new(label).strong().color(INK)).fill(LIME)
}

fn shortcut(ctx: &Context, key: Key) -> bool {
    ctx.input_mut(|input| input.consume_key(Modifiers::CTRL, key))
}

fn feedback(ui: &mut Ui, view: &View) {
    if !view.error.is_empty() {
        ui.colored_label(ALERT, &view.error);
    }
    if !view.notice.is_empty() {
        ui.colored_label(MUTED, &view.notice);
    }
}

impl App {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        tx: SyncSender<Action>,
        rx: Receiver<View>,
    ) -> Self {
        Self::init(&cc.egui_ctx, tx, rx)
    }

    fn init(ctx: &Context, tx: SyncSender<Action>, rx: Receiver<View>) -> Self {
        theme(ctx);
        let icon = image::load_from_memory(include_bytes!("../assets/Elsewire.png"))
            .expect("bundled Elsewire icon")
            .thumbnail(128, 128)
            .into_rgba8();
        let pixels = egui::ColorImage::from_rgba_unmultiplied([128, 128], &icon);
        let logo = ctx.load_texture("Elsewire", pixels, Default::default());
        ctx.memory_mut(|m| m.request_focus(Id::new("passphrase")));
        Self {
            tx,
            rx,
            logo,
            view: View::default(),
            pending: None,
            deferred: None,
            offline: false,
            interval: INTERVAL,
            next_poll: Instant::now(),
            form: auth::Form::default(),
            inbox: chat::Inbox::default(),
            private: private::Pane::default(),
            confirm_logout: false,
        }
    }

    fn brand(&self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.add(egui::Image::new((self.logo.id(), egui::Vec2::splat(34.))).corner_radius(8));
            ui.label(RichText::new("Elsewire").size(23.).strong());
        });
    }

    fn ready(&self) -> bool {
        !self.offline
            && self.deferred.is_none()
            && matches!(self.pending, None | Some(Pending::Poll))
    }

    fn submit(&mut self, ctx: &Context, action: Action) {
        if self.offline
            || matches!(self.pending, Some(Pending::Lock))
            || (!self.ready() && !matches!(action, Action::Lock))
        {
            return;
        }
        if matches!(action, Action::Lock | Action::Logout) {
            self.private.call = None;
        }
        // A background poll must not swallow a click or an Enter key. Keep at
        // most one local action and recheck the session when the reply arrives.
        if self.pending.is_some() {
            if !matches!(action, Action::Poll) {
                self.deferred = Some(action);
                ctx.request_repaint();
            }
            return;
        }
        self.pending = Some(match &action {
            Action::Code { .. } => Pending::Code,
            Action::Lookup(_) => Pending::Lookup,
            Action::SecretSend { peer, text } => Pending::SecretSend(*peer, text.clone()),
            Action::Send { peer, text } => Pending::Send(*peer, text.clone()),
            Action::Poll => Pending::Poll,
            Action::Lock => Pending::Lock,
            Action::Logout => Pending::Logout,
            _ => Pending::Account,
        });
        if self.tx.try_send(action).is_err() {
            self.disconnect(ctx);
        }
        if !matches!(self.pending, Some(Pending::Poll)) {
            ctx.request_repaint();
        }
    }

    fn disconnect(&mut self, ctx: &Context) {
        self.offline = true;
        self.deferred = None;
        self.receive(
            ctx,
            View {
                error: "The background worker stopped. Close and reopen Elsewire.".into(),
                ..Default::default()
            },
        );
    }

    fn receive(&mut self, ctx: &Context, mut view: View) {
        let pending = self.pending.take();
        let deferred = self.deferred.take();
        if matches!(deferred, Some(Action::Lock)) {
            self.submit(ctx, Action::Lock);
            return;
        }
        self.interval = if matches!(pending, Some(Pending::Poll)) && !view.error.is_empty() {
            (2 * self.interval).min(Duration::from_secs(60))
        } else {
            INTERVAL
        };
        self.next_poll = Instant::now() + self.interval;

        let reset = view.screen != self.view.screen || self.offline;
        if reset {
            self.form = auth::Form::default();
            self.inbox = chat::Inbox::default();
            self.private = private::Pane::default();
            self.confirm_logout = false;
            // Undo history is keyed by widget, so dropping our draft buffers alone
            // would let the next account undo into a previous conversation.
            ctx.data_mut(|d| d.remove_by_type::<egui::text_edit::TextEditState>());
            let focus = match view.screen {
                Screen::Locked => "passphrase",
                Screen::Auth => "server",
                Screen::Totp => "totp",
                Screen::Chat => "lookup",
            };
            ctx.memory_mut(|m| m.request_focus(Id::new(focus)));
        }
        if view.screen == Screen::Chat {
            if reset || !Arc::ptr_eq(&view.messages, &self.view.messages) {
                self.inbox.history.index(&view.messages);
            }
            if reset || !Arc::ptr_eq(&view.secret.messages, &self.view.secret.messages) {
                self.private.history.index(&view.secret.messages);
            }
            self.private.receive(ctx, &view, pending.as_ref());
            self.inbox.update(ctx, &mut view, pending);
        } else if !reset {
            self.form.update(ctx, &view, pending);
        }
        self.view = view;
        if self.view.screen == Screen::Chat
            && let Some(action) = deferred
        {
            self.submit(ctx, action);
        }
    }

    fn logout_dialog(&mut self, ctx: &Context) {
        let dialog = egui::Modal::new(Id::new("logout")).show(ctx, |ui| {
            ui.set_width(340.);
            ui.heading("Clear this account?");
            ui.label("Signing out removes saved conversations and unsent messages from this device. Lock instead to keep them.");
            ui.horizontal(|ui| {
                if ui.button("Cancel").clicked() {
                    self.confirm_logout = false;
                }
                if ui.button(RichText::new("Sign out and clear").color(ALERT)).clicked() {
                    self.confirm_logout = false;
                    self.submit(ctx, Action::Logout);
                }
            });
        });
        if dialog.should_close() {
            self.confirm_logout = false;
        }
    }

    fn draw(&mut self, ctx: &Context) {
        if !self.offline {
            match self.rx.try_recv() {
                Ok(view) => self.receive(ctx, view),
                Err(TryRecvError::Disconnected) => self.disconnect(ctx),
                Err(TryRecvError::Empty) => (),
            }
        }
        if self.view.screen != Screen::Locked && shortcut(ctx, Key::L) {
            self.submit(ctx, Action::Lock);
        }
        if matches!(self.pending, Some(Pending::Lock))
            || matches!(self.deferred, Some(Action::Lock))
        {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.centered_and_justified(|ui| ui.heading("Locking…"));
            });
            return;
        }
        // Hide cached content at the local deadline, even during a slow poll or a modal dialog.
        if let Some(deadline) = self.view.expires_at_ms {
            let remaining = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|now| Duration::from_millis(deadline.max(0) as u64).checked_sub(now))
                .unwrap_or_default();
            if remaining.is_zero() {
                self.private.call = None;
                if self.pending.is_none() {
                    self.submit(ctx, Action::Poll);
                }
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.centered_and_justified(|ui| ui.heading("Session expired"));
                });
                return;
            }
            ctx.request_repaint_after(remaining.min(Duration::from_secs(30)));
        }
        if self.view.screen == Screen::Chat {
            self.chat(ctx);
        } else {
            self.auth(ctx);
        }
        if self.confirm_logout {
            self.logout_dialog(ctx);
        }
        if self.pending.is_none() && self.view.screen == Screen::Chat && !self.confirm_logout {
            let wait = self.next_poll.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                self.submit(ctx, Action::Poll);
            } else {
                // egui subtracts one predicted frame. Avoid waking just before
                // the polling deadline and spinning until it expires.
                let frame = Duration::from_secs_f32(ctx.input(|i| i.predicted_dt));
                ctx.request_repaint_after(wait + frame);
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        self.draw(ctx);
    }
}

#[cfg(test)]
mod tests;
