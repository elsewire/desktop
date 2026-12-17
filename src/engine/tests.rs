use super::*;
use elsewire_client::Error;
use elsewire_protocol::{
    self as wire, auth_request::Action as Auth, auth_result::Step, request::Op,
    response::Result as Reply,
};
use ring::signature::{ECDSA_P256_SHA256_ASN1, UnparsedPublicKey};
use std::{cell::RefCell, rc::Rc};

const ORIGIN: &str = "https://chat.example";
const INSTANCE: &str = "test";
const PEER: u64 = 9_007_199_254_740_993;
const EMAIL: &str = "test@example.invalid";

fn test_password() -> &'static str {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    use ring::rand::{SecureRandom, SystemRandom};
    use std::sync::LazyLock;

    static VALUE: LazyLock<String> = LazyLock::new(|| {
        let mut bytes = [0; 24];
        SystemRandom::new().fill(&mut bytes).unwrap();
        URL_SAFE_NO_PAD.encode(bytes)
    });
    &VALUE
}

#[derive(Default)]
struct Fixture {
    saved: Vec<u8>,
    fail_write: bool,
    totp: bool,
    device: Vec<u8>,
    transcript: Vec<u8>,
    sent: Vec<wire::Message>,
    secret_sends: Vec<wire::SecretSend>,
    incoming: Vec<wire::Event>,
    receipts: Vec<u64>,
    offline: bool,
    secret_poll_offline: bool,
    reject: Option<&'static str>,
    calls: usize,
}

#[derive(Clone, Default)]
struct Server(Rc<RefCell<Fixture>>);

fn profile(id: u64) -> wire::Profile {
    wire::Profile {
        account: Some(wire::AccountId {
            instance: INSTANCE.into(),
            id,
        }),
        username: if id == PEER { "fern" } else { "sky" }.into(),
        ..Default::default()
    }
}

fn auth(step: Step) -> Reply {
    Reply::Auth(wire::AuthResult { step: Some(step) })
}

fn failure(code: &str) -> Reply {
    Reply::Error(wire::Failure {
        code: code.into(),
        retry_after_seconds: if code == "rate_limited" { 60 } else { 0 },
    })
}

fn session() -> Reply {
    Reply::Session(wire::Session {
        token: vec![8; 32],
        profile: Some(profile(1)),
        expires_at_ms: i64::MAX,
        device: Some(wire::Device {
            id: vec![7; 16],
            trusted_at_ms: 1,
        }),
    })
}

impl Transport for Server {
    fn origin(&self) -> &str {
        ORIGIN
    }

    fn exchange(&self, request: &wire::Request) -> Result<wire::Response, Error> {
        let mut f = self.0.borrow_mut();
        f.calls += 1;
        if f.offline {
            return Err(Error::Network);
        }
        let reply = match request.op.as_ref().unwrap() {
            Op::Auth(a) => {
                assert!(request.token.is_empty());
                match a.action.as_ref().unwrap() {
                    Auth::Capabilities(_) => auth(Step::Capabilities(wire::AuthCapabilities {
                        origin: ORIGIN.into(),
                        instance: INSTANCE.into(),
                        rp_id: String::new(),
                    })),
                    Auth::Begin(begin) => {
                        assert_eq!(begin.purpose, wire::AuthPurpose::PasswordLogin as i32);
                        let challenge = wire::AuthChallenge {
                            nonce: vec![5; 32],
                            expires_at_ms: i64::MAX,
                            ..Default::default()
                        };
                        f.device = begin.device_key.clone();
                        f.transcript = wire::auth_transcript(INSTANCE, ORIGIN, begin, &challenge);
                        auth(Step::Challenge(challenge))
                    }
                    Auth::Finish(finish) => {
                        UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, &f.device)
                            .verify(&f.transcript, &finish.device_signature)
                            .unwrap();
                        if finish.password != test_password() {
                            failure("invalid_credentials")
                        } else if f.totp {
                            auth(Step::TotpRequired(wire::TotpRequired {
                                ticket: vec![3; 32],
                                expires_at_ms: i64::MAX,
                            }))
                        } else {
                            session()
                        }
                    }
                    Auth::VerifyTotp(t) if t.ticket == [3; 32] && t.code == "123456" => session(),
                    Auth::VerifyTotp(_) => failure("invalid_code"),
                    _ => panic!("unexpected authentication command"),
                }
            }
            Op::RequestCode(_) | Op::Logout(_) => Reply::Ok(wire::Empty {}),
            Op::Signup(_) => session(),
            Op::Lookup(_) => Reply::Profile(profile(PEER)),
            Op::CatchUp(page) => {
                assert_eq!(request.token, [8; 32]);
                if let Some("unauthenticated") = f.reject {
                    failure("unauthenticated")
                } else {
                    let count = f.incoming.len().min(page.limit as usize);
                    let events = f.incoming.drain(..count).collect();
                    Reply::Batch(wire::Batch {
                        events,
                        more: !f.incoming.is_empty(),
                    })
                }
            }
            Op::Delivered(delivered) => {
                f.receipts.push(delivered.message_id);
                Reply::Ok(wire::Empty {})
            }
            Op::Secret(secret) => {
                if f.secret_poll_offline
                    && matches!(secret.action, Some(wire::secret_request::Action::Poll(_)))
                {
                    return Err(Error::Network);
                }
                if let Some(wire::secret_request::Action::Send(send)) = &secret.action {
                    f.secret_sends.push(send.clone());
                    if let Some(code) = f.reject {
                        return Ok(wire::Response {
                            result: Some(failure(code)),
                        });
                    }
                }
                Reply::Secret(wire::SecretResult::default())
            }
            Op::Send(send) => {
                let message = wire::Message {
                    message_id: 3,
                    sender: profile(1).account,
                    recipient: send.recipient.clone(),
                    text: send.text.clone(),
                    request_id: send.request_id.clone(),
                    accepted_at_ms: 1,
                    recipient_username: "fern".into(),
                    ..Default::default()
                };
                f.sent.push(message.clone());
                match f.reject {
                    Some(code) => failure(code),
                    None => Reply::Accepted(message),
                }
            }
            _ => panic!("unexpected command"),
        };
        Ok(wire::Response {
            result: Some(reply),
        })
    }
}

impl Server {
    fn open(&self) -> Engine {
        let mut engine = Engine {
            transport: Some(Box::new(self.clone())),
            ..Default::default()
        };
        let disk = self.clone();
        let data = self.0.borrow().saved.clone();
        engine
            .restore(
                Box::new(move |bytes| {
                    let mut f = disk.0.borrow_mut();
                    if f.fail_write {
                        return Err("diagnostic".into());
                    }
                    f.saved = bytes.to_vec();
                    Ok(())
                }),
                data.into(),
            )
            .unwrap();
        engine
    }

    fn chat(&self) -> Engine {
        let mut engine = self.open();
        assert!(engine.handle(login(test_password())).screen == Screen::Chat);
        assert_eq!(
            engine
                .handle(Action::Lookup {
                    username: "@fern".into()
                })
                .selected,
            Some(PEER)
        );
        engine
    }
}

fn login(password: &str) -> Action {
    Action::Login {
        origin: ORIGIN.into(),
        instance: INSTANCE.into(),
        email: EMAIL.into(),
        password: Secret::new(password.into()),
    }
}

fn send(text: &str) -> Action {
    Action::Send {
        peer: PEER,
        text: text.into(),
    }
}

#[test]
fn device_key_is_scoped_to_origin_instance_and_email() {
    let device = Device::prepare(None, ORIGIN, INSTANCE, EMAIL).unwrap();
    let public = device.public_key().unwrap();
    let prepare = |origin, instance, email| {
        Device::prepare(Some(&device), origin, instance, email)
            .unwrap()
            .public_key()
            .unwrap()
    };
    assert_eq!(prepare(ORIGIN, INSTANCE, "TEST@example.invalid"), public);
    assert_ne!(prepare(ORIGIN, INSTANCE, "other@example.invalid"), public);
    assert_ne!(prepare(ORIGIN, "other", EMAIL), public);
    assert_ne!(prepare("https://other.example", INSTANCE, EMAIL), public);
    assert!(device.sign("invalid base64!").is_err());
}

#[test]
fn vault_sizing_counts_escaped_json_and_keeps_the_existing_format() {
    assert!(Record::default().encode().unwrap().is_empty());
    let record = Record {
        origin: ORIGIN.into(),
        state: json!({"text":"猫\n\u{0001}\""}).to_string(),
        device: Some(Device::prepare(None, ORIGIN, INSTANCE, EMAIL).unwrap()),
    };
    let expected = serde_json::to_vec(&record).unwrap();
    assert!(expected.len() > record.state.len());
    assert!(*record.encode().unwrap() == expected);

    let mut exact = RecordSize(MAX_RECORD - expected.len());
    serde_json::to_writer(&mut exact, &record).unwrap();
    assert_eq!(exact.0, MAX_RECORD);
    let mut short = RecordSize(MAX_RECORD - expected.len() + 1);
    let error = serde_json::to_writer(&mut short, &record).unwrap_err();
    assert_eq!(error.io_error_kind(), Some(io::ErrorKind::FileTooLarge));
}

#[test]
fn invalid_account_snapshot_cannot_unlock_or_replace_the_vault() {
    let server = Server::default();
    let mut engine = Engine {
        transport: Some(Box::new(server.clone())),
        ..Default::default()
    };
    let bytes = serde_json::to_vec(&Record {
        origin: ORIGIN.into(),
        state: "invalid account data".into(),
        device: None,
    })
    .unwrap();
    let result = engine.restore(Box::new(|_| panic!("unexpected write")), bytes.into());
    assert_eq!(result.unwrap_err(), BAD_RECORD);
    assert!(engine.handle(login(test_password())).screen == Screen::Locked);
    assert!(engine.save.is_none());
    assert_eq!(server.0.borrow().calls, 0);
}

#[test]
fn failed_snapshot_migration_reports_a_storage_error_and_stays_locked() {
    let server = Server::default();
    let mut record = server.chat().record;
    // The client upgrades the old account format on the first view.
    let mut legacy: Value = serde_json::from_str(&record.state).unwrap();
    legacy["version"] = json!(1);
    record.state = legacy.to_string();
    let mut engine = Engine {
        transport: Some(Box::new(server.clone())),
        ..Default::default()
    };
    let calls = server.0.borrow().calls;
    let result = engine.restore(
        Box::new(|_| Err("disk full".into())),
        record.encode().unwrap(),
    );
    assert_eq!(result.unwrap_err(), SAVE_ERROR);
    assert!(engine.view.screen == Screen::Locked);
    assert!(engine.save.is_none());
    assert!(engine.record.state.is_empty());
    assert_eq!(server.0.borrow().calls, calls);
}

#[test]
fn encrypted_outbox_survives_expiry_lock_and_device_reauthentication() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::default();
    let unlock = || {
        let (mut vault, data) = Vault::open_in(dir.path(), "synthetic local phrase").unwrap();
        let mut engine = Engine {
            transport: Some(Box::new(server.clone())),
            ..Default::default()
        };
        engine
            .restore(Box::new(move |bytes| vault.save(bytes)), data)
            .unwrap();
        engine
    };
    let mut engine = unlock();
    assert!(engine.handle(login(test_password())).screen == Screen::Chat);
    let public = server.0.borrow().device.clone();
    engine.handle(Action::Lookup {
        username: "fern".into(),
    });
    server.0.borrow_mut().reject = Some("unauthenticated");
    let expired = engine.handle(send("recover me"));
    assert!(expired.queued && expired.can_discard);
    assert!(engine.handle(Action::Lock {}).screen == Screen::Locked);

    let mut engine = unlock();
    assert!(engine.view.screen == Screen::Auth && engine.view.can_discard);
    server.0.borrow_mut().reject = None;
    server.0.borrow_mut().totp = true;
    assert!(engine.handle(login(test_password())).screen == Screen::Totp);
    assert_eq!(server.0.borrow().device, public);
    // Discard is only available from the recovery screen.
    assert!(engine.handle(Action::Logout {}).screen == Screen::Totp);
    let restored = engine.handle(Action::Totp {
        code: Secret::new("123456".into()),
    });
    assert!(restored.screen == Screen::Chat);
    assert_eq!(restored.messages.len(), 1);
    assert_eq!(restored.messages[0].text, "recover me");
    assert_eq!(restored.messages[0].status, "pending");
    assert_eq!(server.0.borrow().sent.len(), 1);
}

#[test]
fn device_proof_totp_and_restore() {
    let server = Server::default();
    let mut engine = server.open();
    let mut attempt = login(test_password());
    if let Action::Login { instance, .. } = &mut attempt {
        *instance = "different".into();
    }
    assert!(engine.handle(attempt).screen == Screen::Auth);
    assert!(server.0.borrow().device.is_empty());
    assert!(engine.handle(login("wrong")).screen == Screen::Auth);
    server.0.borrow_mut().totp = true;
    assert!(engine.handle(login(test_password())).screen == Screen::Totp);
    assert!(server.0.borrow().saved.is_empty());
    assert!(
        engine
            .handle(Action::Totp {
                code: Secret::new("999999".into())
            })
            .screen
            == Screen::Auth
    );
    assert!(
        engine
            .handle(Action::Totp {
                code: Secret::new("123456".into())
            })
            .screen
            == Screen::Auth
    );
    assert!(engine.handle(login(test_password())).screen == Screen::Totp);
    assert!(
        engine
            .handle(Action::Totp {
                code: Secret::new("123456".into())
            })
            .screen
            == Screen::Chat
    );
    let bytes = server.0.borrow().saved.clone();
    assert!(!String::from_utf8_lossy(&bytes).contains(test_password()));
    let key = server.0.borrow().device.clone();
    engine.handle(Action::Lock {});
    let mut engine = server.open();
    assert!(engine.view.screen == Screen::Chat);
    server.0.borrow_mut().reject = Some("unauthenticated");
    assert!(engine.handle(Action::Poll { compact: false }).screen == Screen::Auth);
    assert!(engine.handle(login(test_password())).screen == Screen::Totp);
    assert_eq!(server.0.borrow().device, key);
    assert!(engine.handle(Action::Lock {}).screen == Screen::Locked);
}

#[test]
fn signup_and_offline_logout() {
    let server = Server::default();
    let mut engine = server.open();
    let code = engine.handle(Action::Code {
        origin: ORIGIN.into(),
        email: EMAIL.into(),
    });
    assert!(code.notice.contains(INSTANCE));
    let view = engine.handle(Action::Signup {
        origin: ORIGIN.into(),
        email: EMAIL.into(),
        username: "sky".into(),
        display_name: "Sky".into(),
        code: Secret::new("123456".into()),
        password: Secret::new(test_password().into()),
    });
    assert!(view.screen == Screen::Chat);
    server.0.borrow_mut().offline = true;
    let signed_out = engine.handle(Action::Logout {});
    assert!(signed_out.screen == Screen::Auth && signed_out.error.contains("locally"));
    assert!(server.0.borrow().saved.is_empty());
}

#[test]
fn text_boundaries_and_compact_poll() {
    let server = Server::default();
    let mut engine = server.chat();
    for invalid in [" \n", "a\0b", &"猫".repeat(1366)] {
        assert!(!engine.handle(send(invalid)).queued);
    }
    assert!(server.0.borrow().sent.is_empty());
    let body = "🐈".repeat(1024);
    let sent = engine.handle(send(&body));
    assert!(sent.queued && sent.selected.is_none());
    assert_eq!(sent.messages[0].status, "accepted");
    assert_eq!(sent.messages[0].accepted_at_ms, Some(1));
    let mut delivered = server.0.borrow().sent[0].clone();
    delivered.delivered = true;
    server.0.borrow_mut().incoming.push(wire::Event {
        cursor: 1,
        message: Some(delivered),
    });
    let updated = engine.handle(Action::Poll { compact: false });
    assert_eq!(updated.messages[0].status, "delivered");
    assert_eq!(sent.messages[0].status, "accepted");
    let idle = engine.handle(Action::Poll { compact: false });
    assert!(std::sync::Arc::ptr_eq(&updated.messages, &idle.messages));
    assert!(std::sync::Arc::ptr_eq(&updated.peers, &idle.peers));
    assert!(!idle.queued);
    assert_eq!(idle.messages.len(), 1);
    assert_eq!(idle.messages[0].text, body);
    assert_eq!(idle.messages[0].peer, PEER);
}

#[test]
fn compact_replies_only_reuse_identical_chat_views() {
    let server = Server::default();
    let mut engine = server.chat();
    let poll = || Action::Poll { compact: true };
    let status = || Action::VoiceStatus { compact: true };

    // The first idle poll still needs to clear the last lookup selection.
    assert!(engine.dispatch(poll()).unwrap().selected.is_none());
    assert!(engine.dispatch(poll()).is_none());
    assert!(engine.dispatch(status()).is_none());
    assert!(engine.dispatch(Action::Poll { compact: false }).is_some());

    assert!(engine.dispatch(send("hello")).unwrap().queued);
    assert!(!engine.dispatch(status()).unwrap().queued);
    assert!(engine.dispatch(status()).is_none());
    server.0.borrow_mut().offline = true;
    assert!(!engine.dispatch(poll()).unwrap().error.is_empty());
    server.0.borrow_mut().offline = false;
    assert!(engine.dispatch(poll()).unwrap().error.is_empty());
    assert!(engine.dispatch(poll()).is_none());

    server.0.borrow_mut().reject = Some("unauthenticated");
    assert!(engine.dispatch(poll()).unwrap().screen == Screen::Auth);
    for _ in 0..2 {
        assert!(engine.dispatch(status()).unwrap().screen == Screen::Auth);
    }
}

#[test]
fn failed_writes_stop_sends_and_receipts() {
    let server = Server::default();
    let mut engine = server.chat();
    server.0.borrow_mut().fail_write = true;
    let view = engine.handle(send("unsaved"));
    assert!(view.screen == Screen::Locked && !view.queued);
    assert!(server.0.borrow().sent.is_empty());
    let mut engine = server.open();
    server.0.borrow_mut().incoming.push(wire::Event {
        cursor: 1,
        message: Some(wire::Message {
            message_id: 9,
            sender: profile(PEER).account,
            recipient: profile(1).account,
            sender_username: "fern".into(),
            text: "hello".into(),
            request_id: vec![4; 16],
            accepted_at_ms: 1,
            ..Default::default()
        }),
    });
    assert!(engine.handle(Action::Poll { compact: false }).screen == Screen::Locked);
    engine.handle(Action::Poll { compact: false });
    assert!(server.0.borrow().receipts.is_empty());
}

#[test]
fn slow_receipts_save_partial_progress_before_the_channel_timeout() {
    let server = Server::default();
    let mut engine = server.chat();
    server
        .0
        .borrow_mut()
        .incoming
        .extend((1..=4).map(|id| wire::Event {
            cursor: id,
            message: Some(wire::Message {
                message_id: id,
                sender: profile(PEER).account,
                recipient: profile(1).account,
                sender_username: "fern".into(),
                text: "hello".into(),
                request_id: vec![id as u8; 16],
                accepted_at_ms: 1,
                ..Default::default()
            }),
        }));
    assert_eq!(engine.call(json!({"op":"poll"})).unwrap()["more"], true);
    assert!(server.0.borrow().receipts.is_empty());

    // Expire the simulated time budget immediately after the second receipt.
    let transport = TimedTransport {
        inner: &server,
        expired: &|| server.0.borrow().receipts.len() == 2,
        interrupted: Cell::new(false),
    };
    let reply = transport.execute(&engine.record.state, json!({"op":"poll"}));
    let error = engine.accept(reply, None).unwrap_err();
    assert_eq!(error, error_message("request_timeout"));
    assert_eq!(server.0.borrow().receipts.len(), 2);

    engine.handle(Action::Lock {});
    let restored = server.open();
    assert_eq!(restored.view.messages.len(), 4);
    let mut receipts = server.0.borrow().receipts.clone();
    receipts.sort_unstable();
    assert_eq!(receipts, [1, 2, 3, 4]);
}

#[test]
fn expired_turn_keeps_local_queue_and_resets_the_budget_for_retry() {
    let server = Server::default();
    let mut engine = server.chat();
    let calls = server.0.borrow().calls;
    engine.rpc_deadline = Some(Instant::now());
    let error = engine.run(send("delayed")).unwrap_err();
    assert_eq!(error, error_message("request_timeout"));
    assert_eq!(server.0.borrow().calls, calls);
    assert!(engine.view.queued);
    assert_eq!(engine.view.messages[0].status, "pending");
    let id = engine.view.messages[0].request_id.clone();
    let reply = engine.handle(Action::Retry {
        request_id: id.clone(),
    });
    assert!(reply.error.is_empty(), "{}", reply.error);
    assert_eq!(reply.messages[0].request_id, id);
    assert_eq!(reply.messages[0].status, "accepted");
    assert_eq!(server.0.borrow().sent.len(), 1);
}

#[test]
fn restart_reconciles_pending_and_preserves_terminal_errors() {
    let server = Server::default();
    let mut engine = server.chat();
    server.0.borrow_mut().reject = Some("unavailable");
    let sent = engine.handle(send("  hello  "));
    assert!(sent.queued && !sent.error.is_empty());
    let request_id = sent.messages[0].request_id.clone();
    assert_eq!(sent.messages[0].status, "pending");
    engine.handle(Action::Lock {});
    let mut engine = server.open();
    assert_eq!(engine.view.messages[0].request_id, request_id);
    let accepted = server.0.borrow().sent[0].clone();
    server.0.borrow_mut().incoming.push(wire::Event {
        cursor: 1,
        message: Some(accepted),
    });
    let merged = engine.handle(Action::Retry { request_id });
    assert_eq!(merged.messages.len(), 1);
    assert_eq!(merged.messages[0].status, "accepted");
    assert_eq!(server.0.borrow().sent.len(), 1);
    server.0.borrow_mut().reject = Some("conflict");
    assert_eq!(engine.handle(send("conflict")).messages[1].status, "failed");
    engine.handle(Action::Lock {});
    assert_eq!(server.open().view.messages[1].status, "failed");
}

#[test]
fn retry_waits_for_an_acknowledgement_beyond_the_two_page_budget() {
    let server = Server::default();
    let mut engine = server.chat();
    server.0.borrow_mut().reject = Some("unavailable");
    let pending = engine.handle(send("lost acknowledgement"));
    let retry = || Action::Retry {
        request_id: pending.messages[0].request_id.clone(),
    };
    let mut f = server.0.borrow_mut();
    f.reject = None;
    let ack = f.sent[0].clone();
    f.incoming.extend((1..=64).map(|cursor| wire::Event {
        cursor,
        message: Some(wire::Message {
            message_id: 100 + cursor,
            sender: profile(PEER).account,
            recipient: profile(1).account,
            sender_username: "fern".into(),
            text: "earlier".into(),
            request_id: vec![cursor as u8; 16],
            accepted_at_ms: 1,
            delivered: true,
            ..Default::default()
        }),
    }));
    f.incoming.push(wire::Event {
        cursor: 65,
        message: Some(ack),
    });
    drop(f);

    let busy = engine.handle(retry());
    assert!(busy.error.contains("catching up"));
    assert_eq!(busy.messages[0].status, "pending");
    assert_eq!(server.0.borrow().incoming.len(), 1);
    let merged = engine.handle(retry());
    assert!(merged.error.is_empty(), "{}", merged.error);
    assert_eq!(merged.messages[0].status, "accepted");
    assert_eq!(server.0.borrow().sent.len(), 1);
}

#[test]
fn recovery_cannot_be_overwritten_by_registration() {
    let server = Server::default();
    let mut engine = server.chat();
    server.0.borrow_mut().reject = Some("unauthenticated");
    let expired = engine.handle(send("pending"));
    assert!(expired.queued && expired.screen == Screen::Auth && expired.can_discard);
    assert!(expired.messages.is_empty());
    let calls = server.0.borrow().calls;
    engine.handle(Action::Code {
        origin: ORIGIN.into(),
        email: EMAIL.into(),
    });
    assert_eq!(server.0.borrow().calls, calls);
    assert!(!engine.handle(Action::Logout {}).can_discard);
    assert!(server.0.borrow().saved.is_empty());
}

#[test]
fn rate_limited_send_keeps_same_uuid_for_retry() {
    let server = Server::default();
    let mut engine = server.chat();
    server.0.borrow_mut().reject = Some("rate_limited");
    let pending = engine.handle(send("try again"));
    let id = pending.messages[0].request_id.clone();
    let calls = server.0.borrow().calls;
    assert!(
        engine
            .handle(Action::Retry {
                request_id: id.clone()
            })
            .error
            .contains("seconds")
    );
    assert_eq!(server.0.borrow().calls, calls);
    engine.cooldown = None;
    server.0.borrow_mut().reject = None;
    let sent = engine.handle(Action::Retry { request_id: id });
    assert_eq!(sent.messages[0].status, "accepted");
    let f = server.0.borrow();
    assert_eq!(f.sent[0].request_id, f.sent[1].request_id);
}

fn paired(server: &Server) -> Engine {
    let mut engine = server.chat();
    let own = engine.handle(Action::InitCard {}).secret.card;
    assert!(!own.is_empty());
    let refused = engine.handle(Action::Pair {
        peer: PEER,
        card: own,
    });
    assert!(!refused.error.is_empty() && refused.secret.peers.is_empty());

    // A second native client generates the peer's card for an independent session.
    struct Recipient;
    impl Transport for Recipient {
        fn origin(&self) -> &str {
            ORIGIN
        }
        fn exchange(&self, request: &wire::Request) -> Result<wire::Response, Error> {
            assert!(matches!(request.op, Some(Op::Signup(_))));
            Ok(wire::Response {
                result: Some(Reply::Session(wire::Session {
                    token: vec![9; 32],
                    profile: Some(profile(PEER)),
                    expires_at_ms: i64::MAX,
                    ..Default::default()
                })),
            })
        }
    }
    let peer = execute(
        &Recipient,
        "",
        json!({"op":"signup","email":"fern@example.invalid","password":test_password(),"username":"fern","display_name":"Fern","code":"123456"}),
    );
    let init = execute(
        &Recipient,
        peer["state"].as_str().unwrap(),
        json!({"op":"secret_init"}),
    );
    let card = init["secret"]["card"].as_str().unwrap().to_owned();
    let result = engine.handle(Action::Pair { peer: PEER, card });
    assert_eq!(result.secret.peers, vec![PEER], "{}", result.error);
    engine
}

#[test]
fn cloud_retry_requires_cloud_sync_but_not_a_secret_inbox() {
    let server = Server::default();
    let mut engine = paired(&server);
    server.0.borrow_mut().reject = Some("unavailable");
    let pending = engine.handle(send("retry me"));
    let retry = || Action::Retry {
        request_id: pending.messages[0].request_id.clone(),
    };
    assert_eq!(pending.messages[0].status, "pending");

    server.0.borrow_mut().reject = None;
    server.0.borrow_mut().offline = true;
    let blocked = engine.handle(retry());
    assert_eq!(blocked.error, error_message("network"));
    assert_eq!(blocked.messages[0].status, "pending");
    assert_eq!(server.0.borrow().sent.len(), 1);

    server.0.borrow_mut().offline = false;
    server.0.borrow_mut().secret_poll_offline = true;
    let poll = engine.handle(Action::Poll { compact: true });
    assert_eq!(poll.error, error_message("network"));
    let calls = server.0.borrow().calls;
    let retried = engine.handle(retry());
    assert!(retried.error.is_empty(), "{}", retried.error);
    assert_eq!(retried.messages[0].status, "accepted");
    let f = server.0.borrow();
    assert_eq!(f.calls - calls, 2);
    assert_eq!(f.sent.len(), 2);
    assert_eq!(f.sent[0].request_id, f.sent[1].request_id);
}

#[test]
fn secret_send_waits_for_storage_and_retries_the_saved_envelope() {
    let server = Server::default();
    let mut engine = paired(&server);
    for text in ["  ", "a\0b", &"猫".repeat(1366)] {
        let view = engine.handle(Action::SecretSend {
            peer: PEER,
            text: text.into(),
        });
        assert!(!view.queued && view.error.contains("4096"));
    }
    assert!(server.0.borrow().secret_sends.is_empty());
    let send = || Action::SecretSend {
        peer: PEER,
        text: "private 🐾".into(),
    };
    server.0.borrow_mut().fail_write = true;
    let locked = engine.handle(send());
    assert!(locked.screen == Screen::Locked && locked.secret.card.is_empty());
    assert!(server.0.borrow().secret_sends.is_empty());

    server.0.borrow_mut().fail_write = false;
    let mut engine = server.open();
    assert!(engine.view.secret.messages.is_empty());
    server.0.borrow_mut().reject = Some("unavailable");
    let pending = engine.handle(send());
    assert!(pending.queued && pending.messages.is_empty());
    assert_eq!(pending.secret.messages[0].status, "pending");
    assert_eq!(pending.secret.messages[0].accepted_at_ms, None);
    let id = pending.secret.messages[0].request_id.clone();
    assert!(engine.handle(Action::Lock {}).secret.messages.is_empty());

    server.0.borrow_mut().reject = None;
    let mut engine = server.open();
    assert_eq!(engine.view.secret.messages[0].request_id, id);
    let accepted = engine.handle(Action::SecretRetry { request_id: id });
    assert_eq!(accepted.secret.messages[0].status, "accepted");
    let f = server.0.borrow();
    assert_eq!(f.secret_sends.len(), 2);
    assert_eq!(f.secret_sends[0], f.secret_sends[1]);
    assert!(f.sent.is_empty());
}

#[test]
fn local_expiry_removes_the_private_session_before_another_call() {
    let server = Server::default();
    let mut engine = paired(&server);
    let calls = server.0.borrow().calls;
    engine.expires = 1;
    let expired = engine.handle(Action::Poll { compact: false });
    assert!(expired.screen == Screen::Auth && expired.secret.card.is_empty());
    assert_eq!(server.0.borrow().calls, calls);
    let signed_in = engine.handle(login(test_password()));
    assert!(signed_in.screen == Screen::Chat && signed_in.secret.peers.is_empty());
}

#[test]
fn native_projection_keeps_private_history_separate_and_ids_exact() {
    let server = Server::default();
    let mut engine = paired(&server);
    let send: Action = serde_json::from_str(
        r#"{"op":"secret_send","text":"🐾\nonly here","peer":9007199254740993}"#,
    )
    .unwrap();
    let view = serde_json::to_value(engine.handle(send)).unwrap();
    assert_eq!(view["own_id"], 1);
    assert_eq!(view["username"], "sky");
    assert_eq!(view["screen"], "chat");
    assert_eq!(view["messages"], json!([]));
    assert_eq!(view["secret"]["peers"], json!([PEER]));
    let row = &view["secret"]["messages"][0];
    assert_eq!(row["outgoing"], true);
    assert_eq!(row["peer"], PEER);
    assert_eq!(row["text"], "🐾\nonly here");
    assert_eq!(row["status"], "accepted");
    assert_eq!(row["request_id"].as_str().unwrap().len(), 36);
    let mut public = view;
    public["secret"] = Value::Null;
    assert!(!public.to_string().contains("only here"));
    for key in ["token", "state", "device", "password", "handle"] {
        assert!(public.get(key).is_none());
    }
}

#[test]
fn voice_commands_require_a_paired_peer_and_current_call() {
    let mut engine = Server::default().chat();
    for action in [
        Action::Listen {
            peer: PEER,
            contact: true,
        },
        Action::Dial { peer: PEER },
        Action::Answer { peer: PEER },
        Action::Mute {
            peer: PEER,
            enabled: true,
        },
    ] {
        let view = engine.handle(action);
        assert!(!view.error.is_empty() && view.voice.is_none());
    }

    let mut engine = paired(&Server::default());
    let (call, listener) = Call::new(PEER, i64::MAX, false);
    engine.call = Some(call);
    listener.publish(Phase::Idle).unwrap();
    let duplicate = engine.handle(Action::Listen {
        peer: PEER,
        contact: true,
    });
    assert!(duplicate.voice.is_some() && !duplicate.error.is_empty());
    let status = || Action::VoiceStatus { compact: true };
    assert!(engine.dispatch(status()).unwrap().error.is_empty());
    assert!(engine.dispatch(status()).is_none());
    listener.publish(Phase::Ringing).unwrap();
    assert!(engine.dispatch(status()).is_some());
    listener.publish(Phase::Idle).unwrap();
    assert!(!engine.handle(Action::Dial { peer: 1 }).error.is_empty());
    assert!(
        !engine
            .handle(Action::Answer { peer: PEER })
            .error
            .is_empty()
    );
    let view = engine.handle(Action::Dial { peer: PEER });
    assert_eq!(
        serde_json::to_value(view).unwrap()["voice"]["phase"],
        "dialing"
    );
    assert!(engine.handle(Action::Hangup {}).voice.is_none());
    assert!(listener.publish(Phase::Ringing).is_err());
}

#[test]
fn closing_listener_blocks_replacement_even_across_lock() {
    let server = Server::default();
    let mut engine = paired(&server);
    let (release, closing) = std::sync::mpsc::channel();
    engine.voice = Some(std::thread::spawn(move || {
        let _ = closing.recv();
    }));
    engine.handle(Action::Lock {});
    engine.transport = Some(Box::new(server.clone()));
    let saved = server.0.borrow().saved.clone();
    engine.restore(Box::new(|_| Ok(())), saved.into()).unwrap();
    let result = engine.handle(Action::Listen {
        peer: PEER,
        contact: false,
    });
    assert!(result.voice.is_none() && result.error.contains("still closing"));
    release.send(()).unwrap();
    engine.voice.take().unwrap().join().unwrap();
}
