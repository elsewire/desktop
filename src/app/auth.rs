use super::*;
use crate::model::Secret;
use std::mem;

#[derive(Default, PartialEq, Eq)]
enum Mode {
    #[default]
    Login,
    Request,
    Signup,
}

#[derive(Default)]
pub(super) struct Form {
    mode: Mode,
    origin: String,
    instance: String,
    email: String,
    username: String,
    name: String,
    password: Secret,
    code: Secret,
}

fn field(ui: &mut Ui, id: &str, label: &str, hint: &str, value: &mut String, secret: bool) -> bool {
    ui.label(RichText::new(label).size(14.));
    let response = ui.add(
        egui::TextEdit::singleline(value)
            .id(Id::new(id))
            .password(secret)
            .hint_text(hint)
            .margin(10)
            .desired_width(f32::INFINITY),
    );
    if secret && let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), response.id) {
        state.clear_undoer();
    }
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
}

impl Form {
    pub(super) fn update(&mut self, ctx: &Context, view: &View, pending: Option<Pending>) {
        if matches!(pending, Some(Pending::Code)) && view.error.is_empty() {
            self.mode = Mode::Signup;
            ctx.memory_mut(|m| m.request_focus(Id::new("code")));
        } else if !view.error.is_empty() {
            let focus = match view.screen {
                Screen::Locked => "passphrase",
                Screen::Totp => "totp",
                _ if self.mode == Mode::Signup => "code",
                _ if self.mode == Mode::Request => "email",
                _ => "password",
            };
            ctx.memory_mut(|m| m.request_focus(Id::new(focus)));
        }
    }

    fn switch(&mut self, ctx: &Context, mode: Mode) {
        self.mode = mode;
        self.password = Secret::default();
        self.code = Secret::default();
        ctx.memory_mut(|m| m.request_focus(Id::new("server")));
        ctx.request_repaint();
    }

    fn fields(&mut self, ui: &mut Ui, screen: &Screen) -> Option<Action> {
        let (enter, button) = match screen {
            Screen::Locked => (
                field(
                    ui,
                    "passphrase",
                    "Local passphrase",
                    "At least 10 characters",
                    &mut self.password,
                    true,
                ),
                "Open vault",
            ),
            Screen::Totp => (
                field(
                    ui,
                    "totp",
                    "Authenticator code",
                    "Enter your current code",
                    &mut self.code,
                    true,
                ),
                "Verify",
            ),
            Screen::Auth if self.mode == Mode::Signup => {
                ui.colored_label(
                    MUTED,
                    format!("Enter the code sent to {} on {}.", self.email, self.origin),
                );
                field(ui, "code", "Email code", "", &mut self.code, true);
                field(
                    ui,
                    "username",
                    "Username",
                    "username",
                    &mut self.username,
                    false,
                );
                field(ui, "display", "Display name", "", &mut self.name, false);
                (
                    field(ui, "password", "Password", "", &mut self.password, true),
                    "Create account",
                )
            }
            Screen::Auth => {
                field(
                    ui,
                    "server",
                    "Server URL",
                    "https://example.org",
                    &mut self.origin,
                    false,
                );
                if self.mode == Mode::Login {
                    field(
                        ui,
                        "instance",
                        "Instance",
                        "Instance name",
                        &mut self.instance,
                        false,
                    );
                }
                let email = field(
                    ui,
                    "email",
                    "Email",
                    "you@example.org",
                    &mut self.email,
                    false,
                );
                if self.mode == Mode::Login {
                    (
                        field(ui, "password", "Password", "", &mut self.password, true),
                        "Sign in",
                    )
                } else {
                    (email, "Send email code")
                }
            }
            Screen::Chat => return None,
        };
        ui.add_space(5.);
        if !ui
            .add_sized([ui.available_width(), 40.], primary(button))
            .clicked()
            && !enter
        {
            return None;
        }
        let origin = self.origin.trim().to_owned();
        let email = self.email.trim().to_owned();
        let password = mem::take(&mut self.password);
        let code = mem::take(&mut self.code);
        Some(match screen {
            Screen::Locked => Action::Unlock(password),
            Screen::Totp => Action::Totp(code),
            Screen::Auth => match self.mode {
                Mode::Request => Action::Code { origin, email },
                Mode::Signup => Action::Signup {
                    origin,
                    email,
                    password,
                    code,
                    username: self.username.trim().to_owned(),
                    display_name: self.name.trim().to_owned(),
                },
                Mode::Login => Action::Login {
                    origin,
                    email,
                    password,
                    instance: self.instance.trim().to_owned(),
                },
            },
            Screen::Chat => unreachable!(),
        })
    }
}

impl App {
    pub(super) fn auth(&mut self, ctx: &Context) {
        if self.ready()
            && self.view.screen == Screen::Auth
            && !self.confirm_logout
            && !self.view.can_discard
            && shortcut(ctx, Key::N)
        {
            self.form.switch(ctx, Mode::Request);
        }
        let (title, height) = match self.view.screen {
            Screen::Locked => ("Your local vault", 408.),
            Screen::Totp => ("Two-step verification", 360.),
            _ => match self.form.mode {
                Mode::Login => ("Sign in", 638.),
                Mode::Request => ("Create an account", 495.),
                Mode::Signup => ("Finish signing up", 686.),
            },
        };
        egui::CentralPanel::default().show(ctx, |ui| {
            let offset = ((ui.available_height() - height) / 2.).max(12.);
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(offset);
                ui.vertical_centered(|ui| {
                    ui.set_max_width(436.);
                    egui::Frame::new().fill(PANEL).stroke((1., EDGE)).corner_radius(18)
                        .inner_margin(26).show(ui, |ui| {
                            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                                self.brand(ui);
                                ui.add_space(12.);
                                ui.label(RichText::new(title).size(26.).strong());
                                match self.view.screen {
                                    Screen::Locked => {
                                        ui.colored_label(MUTED, "Choose a passphrase on first use. You’ll need it each time you open Elsewire on this device.");
                                    }
                                    Screen::Auth => {
                                        ui.colored_label(MUTED, "Only use a server you trust. Its operator can read your messages.");
                                    }
                                    _ => (),
                                }
                                ui.add_space(4.);
                                ui.add_enabled_ui(self.ready(), |ui| {
                                    if let Some(action) = self.form.fields(ui, &self.view.screen) {
                                        self.submit(ctx, action);
                                    }
                                    self.auth_links(ui);
                                });
                                if self.pending.is_some() {
                                    ui.colored_label(LIME, "Working…");
                                } else {
                                    feedback(ui, &self.view);
                                }
                            });
                        });
                    ui.add_space(8.);
                    ui.label(RichText::new(concat!("Elsewire ", env!("CARGO_PKG_VERSION"), "   •   A Zero HQ project")).size(13.).color(MUTED));
                });
            });
        });
    }

    fn auth_links(&mut self, ui: &mut Ui) {
        if self.view.screen == Screen::Locked {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if self.view.screen == Screen::Auth {
                if self.view.can_discard {
                    if ui.button("Discard pending messages…").clicked() {
                        self.confirm_logout = true;
                    }
                } else {
                    let (label, mode) = match self.form.mode {
                        Mode::Login => ("Create account   Ctrl+N", Mode::Request),
                        Mode::Request => ("Back to sign in", Mode::Login),
                        Mode::Signup => ("Back to email", Mode::Request),
                    };
                    if ui.button(label).clicked() {
                        self.form.switch(ui.ctx(), mode);
                        self.view.error.clear();
                        self.view.notice.clear();
                    }
                }
            }
            if ui.button("Lock").on_hover_text("Ctrl+L").clicked() {
                self.submit(ui.ctx(), Action::Lock);
            }
        });
    }
}
