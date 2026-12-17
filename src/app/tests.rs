use super::*;
use crate::model::{Message, Peer};
use egui::{Event, RawInput, Rect, vec2};
use std::sync::mpsc::{self, Sender};

struct Window {
    ctx: Context,
    app: App,
    views: Sender<View>,
    commands: Receiver<Action>,
    narrow: bool,
}

impl Window {
    fn new() -> Self {
        let ctx = Context::default();
        let (tx, commands) = mpsc::sync_channel(1);
        let (views, rx) = mpsc::channel();
        let app = App::init(&ctx, tx, rx);
        let mut window = Self {
            ctx,
            app,
            views,
            commands,
            narrow: false,
        };
        window.frame(vec![]);
        window
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        let size = if self.narrow {
            vec2(480., 560.)
        } else {
            vec2(1120., 760.)
        };
        let input = RawInput {
            system_theme: Some(egui::Theme::Light),
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let output = self.ctx.run(input, |ctx| self.app.draw(ctx));
        assert!(self.ctx.style().visuals.dark_mode);
        output
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        self.frame(
            [true, false]
                .map(|pressed| Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                })
                .into(),
        );
    }

    fn input(&mut self, text: &str, key: Key) {
        self.frame(vec![Event::Text(text.into())]);
        self.key(key, Modifiers::NONE);
    }

    fn receive(&mut self, screen: Screen) {
        self.views
            .send(View {
                screen,
                ..Default::default()
            })
            .unwrap();
        self.frame(vec![]);
    }

    fn unlock(&mut self) {
        self.input("local test phrase", Key::Enter);
        assert!(
            matches!(self.commands.try_recv(), Ok(Action::Unlock(s)) if *s == "local test phrase")
        );
        self.receive(Screen::Auth);
    }
}

#[test]
fn keyboard_sign_in_and_authenticator() {
    let mut w = Window::new();
    w.unlock();
    w.input("https://example.test", Key::Tab);
    w.input("example", Key::Tab);
    w.input("mail@example.test", Key::Tab);
    w.input("test login", Key::Enter);
    assert!(
        matches!(w.commands.try_recv(), Ok(Action::Login { origin, instance, email, password })
        if origin == "https://example.test" && instance == "example" && email == "mail@example.test" && *password == "test login")
    );
    w.receive(Screen::Totp);
    w.input("123456", Key::Enter);
    assert!(matches!(w.commands.try_recv(), Ok(Action::Totp(code)) if *code == "123456"));
}

fn chat() -> View {
    View {
        screen: Screen::Chat,
        peers: [4, 5]
            .map(|id| Peer {
                id,
                username: format!("peer{id}"),
                display_name: "Тест".repeat(80),
            })
            .into(),
        ..Default::default()
    }
}

#[test]
fn keyboard_signup_lookup_resize_and_send() {
    let mut w = Window::new();
    w.unlock();
    w.key(Key::N, Modifiers::CTRL);
    w.input("https://example.test", Key::Tab);
    w.input("mail@example.test", Key::Enter);
    assert!(
        matches!(w.commands.try_recv(), Ok(Action::Code { origin, email })
        if origin == "https://example.test" && email == "mail@example.test")
    );
    w.receive(Screen::Auth);
    w.input("123456", Key::Tab);
    w.input("test", Key::Tab);
    w.input("Тест", Key::Tab);
    w.input("secret test", Key::Enter);
    assert!(
        matches!(w.commands.try_recv(), Ok(Action::Signup { code, username, display_name, password, .. })
        if *code == "123456" && username == "test" && display_name == "Тест" && *password == "secret test")
    );
    w.receive(Screen::Chat);
    w.input("@peer5", Key::Enter);
    assert!(matches!(w.commands.try_recv(), Ok(Action::Lookup(s)) if s == "peer5"));
    w.views
        .send(View {
            selected: Some(5),
            ..chat()
        })
        .unwrap();
    w.frame(vec![]);
    w.narrow = true;
    w.frame(vec![Event::Text("Привет".into())]);
    w.key(Key::Enter, Modifiers::SHIFT);
    w.input("🐾", Key::Enter);
    assert!(
        matches!(w.commands.try_recv(), Ok(Action::Send { peer:5, text }) if text == "Привет\n🐾")
    );
    w.key(Key::Enter, Modifiers::NONE);
    assert!(w.commands.try_recv().is_err());

    w.views
        .send(View {
            error: "Could not save.".into(),
            ..chat()
        })
        .unwrap();
    w.frame(vec![]);
    w.key(Key::Enter, Modifiers::NONE);
    assert!(
        matches!(w.commands.try_recv(), Ok(Action::Send { peer:5, text }) if text == "Привет\n🐾")
    );
    let messages = ["a", "b"]
        .map(|id| Message {
            peer: 5,
            outgoing: true,
            text: "a".repeat(4096),
            request_id: id.into(),
            status: "pending".into(),
        })
        .into();
    w.views
        .send(View {
            queued: true,
            messages,
            error: "Offline".into(),
            ..chat()
        })
        .unwrap();
    w.frame(vec![]);
    w.key(Key::Enter, Modifiers::NONE);
    assert!(w.commands.try_recv().is_err());
}

#[test]
fn only_chat_polls_and_failures_back_off() {
    let mut w = Window::new();
    w.app.next_poll = Instant::now();
    w.frame(vec![]);
    assert!(w.commands.try_recv().is_err());
    w.unlock();
    w.receive(Screen::Chat);
    for seconds in [6, 12, 24, 48, 60, 60] {
        w.app.next_poll = Instant::now();
        w.frame(vec![]);
        assert!(matches!(w.commands.try_recv(), Ok(Action::Poll)));
        w.frame(vec![]);
        assert!(w.commands.try_recv().is_err());
        w.views
            .send(View {
                error: "Offline".into(),
                ..chat()
            })
            .unwrap();
        w.frame(vec![]);
        assert_eq!(w.app.interval, Duration::from_secs(seconds));
    }
    w.key(Key::R, Modifiers::CTRL);
    assert!(matches!(w.commands.try_recv(), Ok(Action::Poll)));
    w.receive(Screen::Chat);
    assert_eq!(w.app.interval, INTERVAL);
}

#[test]
fn idle_frames_sleep_until_input_or_poll() {
    let mut w = Window::new();
    let delay =
        |output: egui::FullOutput| output.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    for screen in [Screen::Locked, Screen::Auth, Screen::Totp] {
        w.receive(screen);
        w.frame(vec![]);
        assert_eq!(delay(w.frame(vec![])), Duration::MAX);
    }
    w.receive(Screen::Chat);
    w.frame(vec![]);
    let before = w.app.next_poll.saturating_duration_since(Instant::now());
    let wait = delay(w.frame(vec![]));
    assert!(wait <= before && wait >= w.app.next_poll.saturating_duration_since(Instant::now()));
    w.app.next_poll = Instant::now();
    assert_eq!(delay(w.frame(vec![])), Duration::MAX);
    assert!(matches!(w.commands.try_recv(), Ok(Action::Poll)));
    assert!(w.app.ready());
}

impl Window {
    fn open_chat(&mut self) {
        self.views
            .send(View {
                selected: Some(5),
                ..chat()
            })
            .unwrap();
        self.frame(vec![]);
    }

    fn poll(&mut self) {
        self.app.next_poll = Instant::now();
        self.frame(vec![]);
        assert!(matches!(self.commands.try_recv(), Ok(Action::Poll)));
    }
}

#[test]
fn poll_defers_one_send_and_expiry_cancels_it() {
    let mut w = Window::new();
    w.open_chat();
    w.poll();
    w.input("first", Key::Enter);
    w.key(Key::Enter, Modifiers::NONE);
    assert!(w.commands.try_recv().is_err());
    w.views.send(chat()).unwrap();
    w.frame(vec![]);
    assert!(matches!(w.commands.try_recv(), Ok(Action::Send { peer:5, text }) if text == "first"));
    w.views
        .send(View {
            queued: true,
            ..chat()
        })
        .unwrap();
    w.frame(vec![]);
    w.poll();
    w.input("second", Key::Enter);
    w.receive(Screen::Auth);
    w.open_chat();
    w.key(Key::Enter, Modifiers::NONE);
    assert!(w.commands.try_recv().is_err());
}

#[test]
fn lock_during_poll_cancels_deferred_send_and_forgets_undo() {
    let mut w = Window::new();
    w.open_chat();
    w.poll();
    w.input("draft", Key::Enter);
    w.key(Key::L, Modifiers::CTRL);
    assert!(w.commands.try_recv().is_err());
    w.views.send(chat()).unwrap();
    w.frame(vec![]);
    assert!(matches!(w.commands.try_recv(), Ok(Action::Lock)));
    w.receive(Screen::Locked);
    assert!(egui::TextEdit::load_state(&w.ctx, Id::new(("draft", 5_u64))).is_none());
    w.open_chat();
    w.key(Key::Z, Modifiers::COMMAND);
    w.key(Key::Enter, Modifiers::NONE);
    assert!(w.commands.try_recv().is_err());
}

#[test]
fn narrow_chat_controls() {
    let mut w = Window::new();
    w.narrow = true;
    w.open_chat();
    let mut expected = vec![
        "Sign out…",
        "Lock",
        "Refresh",
        "Back",
        "Send",
        "Write a message",
    ];
    for shape in w.frame(vec![]).shapes {
        if let egui::Shape::Text(text) = shape.shape
            && expected.contains(&text.galley.text())
        {
            assert!(shape.clip_rect.contains_rect(text.visual_bounding_rect()));
            expected.retain(|label| *label != text.galley.text());
        }
    }
    assert!(expected.is_empty(), "Missing controls {expected:?}");
}

#[test]
fn keyboard_open_does_not_send_a_saved_draft() {
    let mut w = Window::new();
    w.open_chat();
    w.frame(vec![Event::Text("private draft".into())]);
    w.key(Key::K, Modifiers::CTRL);
    for _ in 0..2 {
        w.key(Key::Tab, Modifiers::NONE);
        w.frame(vec![]);
    }
    w.key(Key::Enter, Modifiers::NONE);
    w.frame(vec![]);
    assert!(w.ctx.memory(|m| m.has_focus(Id::new(("draft", 5_u64)))));
    assert!(w.commands.try_recv().is_err());
}

#[test]
fn failed_unlock_accepts_a_fresh_passphrase() {
    let mut w = Window::new();
    w.input("incorrect local phrase", Key::Enter);
    assert!(matches!(w.commands.try_recv(), Ok(Action::Unlock(_))));
    w.views
        .send(View {
            error: "Cannot open vault.".into(),
            ..View::default()
        })
        .unwrap();
    w.frame(vec![]);
    w.unlock();
}

#[test]
fn preference_only_routes_new_chats_and_preserves_cloud_history() {
    let mut view = chat();
    assert!(!private::prefers_private(&view, 5));
    view.secret.enabled = true;
    assert!(private::prefers_private(&view, 5));
    view.messages = vec![Message {
        peer: 5,
        text: "cloud".into(),
        outgoing: false,
        request_id: String::new(),
        status: "delivered".into(),
    }]
    .into();
    assert!(!private::prefers_private(&view, 5));
    assert!(private::prefers_private(&view, 4));
}

#[test]
fn secret_composer_never_falls_back_to_cloud() {
    let mut w = Window::new();
    let mut view = chat();
    view.secret.peers.push(5);
    view.selected = Some(5);
    w.views.send(view).unwrap();
    w.frame(vec![]);
    assert!(w.app.private.visible);
    w.ctx
        .memory_mut(|m| m.request_focus(Id::new(("secret-draft", 5_u64))));
    w.input("private 🐾", Key::Enter);
    assert!(
        matches!(w.commands.try_recv(),Ok(Action::SecretSend{peer:5,text}) if text=="private 🐾")
    );
    w.receive(Screen::Locked);
    assert!(!w.app.private.visible);
}

#[test]
fn secret_deadline_hides_cached_view_even_during_a_dialog() {
    let mut w = Window::new();
    let mut view = chat();
    view.secret.peers.push(5);
    view.selected = Some(5);
    w.views.send(view).unwrap();
    w.frame(vec![]);
    w.app.confirm_logout = true;
    w.app.view.expires_at_ms = Some(1);
    let output = w.frame(vec![]);
    let mut expired = false;
    for shape in output.shapes {
        if let egui::Shape::Text(text) = shape.shape {
            let label = text.galley.text();
            expired |= label == "Session expired";
            assert!(!label.contains("peer5") && !label.contains("Encrypted message"));
        }
    }
    assert!(expired);
    assert!(matches!(w.commands.try_recv(), Ok(Action::Poll)));
    w.receive(Screen::Auth);
    assert!(!w.app.private.visible && !w.app.confirm_logout);
}

#[test]
fn secret_lock_cancels_deferred_send_and_forgets_undo() {
    let mut w = Window::new();
    let mut view = chat();
    view.secret.peers.push(5);
    view.selected = Some(5);
    w.views.send(view).unwrap();
    w.frame(vec![]);
    let id = Id::new(("secret-draft", 5_u64));
    w.ctx.memory_mut(|m| m.request_focus(id));
    w.poll();
    w.input("private draft", Key::Enter);
    assert!(matches!(w.app.deferred, Some(Action::SecretSend { .. })));
    w.key(Key::L, Modifiers::CTRL);
    w.views.send(chat()).unwrap();
    w.frame(vec![]);
    assert!(matches!(w.commands.try_recv(), Ok(Action::Lock)));
    w.receive(Screen::Locked);
    assert!(!w.app.private.visible);
    assert!(egui::TextEdit::load_state(&w.ctx, id).is_none());
}

#[test]
fn narrow_secret_chat_copies_only_the_public_card_and_pages_history() {
    let mut w = Window::new();
    w.narrow = true;
    let mut view = chat();
    view.secret.peers.push(5);
    view.selected = Some(5);
    view.secret.card = "synthetic public card".into();
    view.secret.messages = (0..101)
        .map(|i| Message {
            peer: 5,
            outgoing: true,
            text: format!("private {i}"),
            status: "accepted".into(),
            request_id: format!("test-{i}"),
        })
        .collect();
    w.views.send(view).unwrap();
    w.frame(vec![]);
    let mut expected = vec![
        "Back to cloud",
        "Copy my public card",
        "Contacts",
        "Send",
        "Encrypted message",
    ];
    let mut copy = None;
    for shape in w.frame(vec![]).shapes {
        if let egui::Shape::Text(text) = shape.shape {
            let label = text.galley.text();
            if expected.contains(&label) {
                assert!(
                    shape.clip_rect.contains_rect(text.visual_bounding_rect()),
                    "Clipped control {label}"
                );
                expected.retain(|candidate| *candidate != label);
            }
            if label == "Copy my public card" {
                copy = Some(text.visual_bounding_rect().center());
            }
            assert_ne!(label, "private 0");
        }
    }
    assert!(expected.is_empty(), "Missing controls {expected:?}");
    let pos = copy.unwrap();
    let pointer = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    w.frame(vec![Event::PointerMoved(pos), pointer(true)]);
    let output = w.frame(vec![pointer(false)]);
    let copied: Vec<_> = output
        .platform_output
        .commands
        .into_iter()
        .filter_map(|command| {
            if let egui::OutputCommand::CopyText(text) = command {
                Some(text)
            } else {
                None
            }
        })
        .collect();
    assert_eq!(copied, ["synthetic public card"]);
    assert!(w.commands.try_recv().is_err());
}

#[test]
fn foreground_voice_requires_a_pair_and_separate_contact_consent() {
    use crate::voice::Phase;
    let mut w = Window::new();
    w.narrow = true;
    let mut view = chat();
    view.expires_at_ms = Some(i64::MAX);
    view.selected = Some(5);
    w.views.send(view.clone()).unwrap();
    w.frame(vec![]);
    assert!(w.commands.try_recv().is_err());
    w.app.private.open(Some(5));
    w.frame(vec![]);
    assert!(w.commands.try_recv().is_err());
    view.secret.peers.push(5);
    view.selected = None;
    w.views.send(view.clone()).unwrap();
    w.frame(vec![]);
    let Action::Listen(listener) = w.commands.try_recv().unwrap() else {
        panic!("no listener")
    };
    assert_eq!(listener.peer, 5);
    assert!(!listener.contact);
    listener.publish(Phase::Idle).unwrap();
    w.views.send(view.clone()).unwrap();
    w.frame(vec![]);
    let mut checkbox = None;
    for shape in w.frame(vec![]).shapes {
        if let egui::Shape::Text(text) = shape.shape
            && text.galley.text().starts_with("Voice contact")
        {
            assert!(text.galley.text().contains("local IP"));
            assert!(shape.clip_rect.contains_rect(text.visual_bounding_rect()));
            checkbox = Some(text.visual_bounding_rect().center());
        }
    }
    let pos = checkbox.unwrap();
    for pressed in [true, false] {
        w.frame(vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            },
        ]);
    }
    w.frame(vec![]);
    assert!(listener.publish(Phase::Ringing).is_err());
    let Action::Listen(second) = w.commands.try_recv().unwrap() else {
        panic!("no consent update")
    };
    assert!(second.contact);
    second.publish(Phase::Connected { direct: false }).unwrap();
    w.views.send(view).unwrap();
    w.frame(vec![]);
    let output = w.frame(vec![]);
    for label in ["Encrypted · Relay", "Mute", "Hang up"] {
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::Shape::Text(t)
            if t.galley.text() == label && s.clip_rect.contains_rect(t.visual_bounding_rect()))),
            "Missing {label}"
        );
    }
    w.key(Key::L, Modifiers::CTRL);
    assert!(second.publish(Phase::Idle).is_err());
    assert!(matches!(w.commands.try_recv(), Ok(Action::Lock)));
}

#[test]
fn foreground_voice_closes_when_the_peer_or_deadline_disappears() {
    for lose_peer in [true, false] {
        let mut w = Window::new();
        let mut view = chat();
        view.expires_at_ms = Some(i64::MAX);
        view.selected = Some(5);
        view.secret.peers.push(5);
        w.views.send(view.clone()).unwrap();
        w.frame(vec![]);
        let Action::Listen(listener) = w.commands.try_recv().unwrap() else {
            panic!("no listener")
        };
        listener.publish(crate::voice::Phase::Idle).unwrap();
        view.selected = None;
        if lose_peer {
            view.peers = Arc::default();
        } else {
            view.expires_at_ms = None;
        }
        w.views.send(view).unwrap();
        w.frame(vec![]);
        assert!(listener.publish(crate::voice::Phase::Ringing).is_err());
    }
}
