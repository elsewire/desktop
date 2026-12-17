//! Single-threaded account worker. Only display data leaves this module.

mod device;

use self::device::Device;
use crate::{
    model::{Action, Message, Peer, Screen, Secret, View},
    vault::{MAX_RECORD, Vault},
    voice::{Call, Phase},
};
use elsewire_client::{Http, Transport, execute};
use elsewire_protocol::{Request, Response};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::cell::Cell;
use std::io::{self, Write};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use zeroize::{Zeroize, Zeroizing};

#[cfg(test)]
mod tests;

const BAD_RECORD: &str = "Could not restore the saved account. The vault was left intact.";
const BAD_REPLY: &str = "The client returned an invalid response.";
const EXPIRED: &str = "Your session expired. Sign in again.";
const SAVE_ERROR: &str =
    "Could not confirm the vault update. Unlock again to check the saved state.";
const RECORD_LIMIT: &str =
    "Account data exceeds the 256 MiB vault limit. The previous vault was left intact.";
const RECOVER: &str = "Sign in to the original account to recover pending messages.";

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    origin: String,
    state: String,
    device: Option<Device>,
}

// Measure escaped JSON before allocating. Growing a plaintext Vec can leave
// copies behind and its spare capacity also has to be wiped at drop.
#[derive(Default)]
struct RecordSize(usize);

impl Write for RecordSize {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > MAX_RECORD - self.0 {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        self.0 += data.len();
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Record {
    fn encode(&self) -> Result<Zeroizing<Vec<u8>>, &'static str> {
        if self.state.is_empty() && self.device.is_none() {
            return Ok(Zeroizing::default());
        }
        let mut size = RecordSize::default();
        serde_json::to_writer(&mut size, self).map_err(|_| RECORD_LIMIT)?;
        let mut bytes = Zeroizing::new(Vec::new());
        bytes.try_reserve_exact(size.0).map_err(|_| SAVE_ERROR)?;
        serde_json::to_writer(&mut *bytes, self).map_err(|_| SAVE_ERROR)?;
        Ok(bytes)
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        self.state.zeroize();
    }
}

struct Challenge {
    handle: Secret,
    device: Device,
}

type Save = dyn FnMut(Zeroizing<Vec<u8>>) -> Result<(), String>;

// A single poll may acknowledge an entire page one RPC at a time. Leave
// room before the channel's 60 s timeout for the last 10 s HTTP request,
// persisting partial progress and emitting the view.
const RPC_START_WINDOW: Duration = Duration::from_secs(40);

struct TimedTransport<'a> {
    inner: &'a dyn Transport,
    expired: &'a dyn Fn() -> bool,
    interrupted: Cell<bool>,
}

impl Transport for TimedTransport<'_> {
    fn origin(&self) -> &str {
        self.inner.origin()
    }

    fn exchange(&self, request: &Request) -> Result<Response, elsewire_client::Error> {
        if (self.expired)() {
            self.interrupted.set(true);
            // Unavailable leaves sends pending without an immediate network retry.
            return Err(elsewire_client::Error::Unavailable);
        }
        self.inner.exchange(request)
    }
}

impl TimedTransport<'_> {
    fn execute(self, state: &str, command: Value) -> Value {
        let mut reply = execute(&self, state, command);
        // Keep the returned snapshot, including any receipts already confirmed.
        if self.interrupted.into_inner() {
            reply["error"] = "request_timeout".into();
        }
        reply
    }
}

#[derive(Default)]
pub struct Engine {
    save: Option<Box<Save>>,
    transport: Option<Box<dyn Transport>>,
    record: Record,
    challenge: Option<Challenge>,
    cooldown: Option<Instant>,
    rpc_deadline: Option<Instant>,
    expires: i64,
    view: View,
    call: Option<Call>,
    voice: Option<std::thread::JoinHandle<()>>,
}

impl Engine {
    // A compact reply permits reuse of the entire previous chat frame, including
    // transient fields like selected, queued, notices and call state. An empty
    // server poll alone is insufficient. Unchanged histories share their Arcs.
    pub fn dispatch(&mut self, action: Action) -> Option<View> {
        let compact = matches!(
            action,
            Action::Poll { compact: true } | Action::VoiceStatus { compact: true }
        ) && self.view.screen == Screen::Chat;
        let previous = compact.then(|| self.view.clone());
        let next = self.handle(action);
        (previous.as_ref() != Some(&next)).then_some(next)
    }

    /// Run on the same thread for the entire lifetime of the account.
    pub fn handle(&mut self, action: Action) -> View {
        self.rpc_deadline = Instant::now().checked_add(RPC_START_WINDOW);
        self.view.error.clear();
        self.view.notice.clear();
        self.view.selected = None;
        self.view.queued = false;
        if let Err(message) = self.run(action) {
            self.view.error = message;
        }
        if self.view.screen == Screen::Auth && self.view.can_discard {
            self.view.notice = format!("{RECOVER} Server {}", self.record.origin);
        }
        if self.view.screen != Screen::Chat
            || self
                .call
                .as_ref()
                .is_some_and(|call| !self.view.secret.peers.contains(&call.peer))
        {
            self.call = None;
        }
        self.view.voice = self.call.as_mut().map(Call::status);
        self.view.clone()
    }

    fn active_call(&mut self, peer: u64) -> Result<&mut Call, String> {
        self.call
            .as_mut()
            .filter(|call| call.peer == peer)
            .ok_or_else(|| "Open voice for this verified device first.".into())
    }

    fn run(&mut self, action: Action) -> Result<(), String> {
        use Action::*;
        if matches!(action, Lock {} | Logout {} | Hangup {}) {
            self.call = None;
        }
        if matches!(action, Lock {}) {
            self.cancel();
            self.reset();
            return Ok(());
        }
        let recovering = self.view.screen == Screen::Auth && self.view.can_discard;
        if matches!(action, Logout {}) && (self.view.screen == Screen::Chat || recovering) {
            return self.logout();
        }
        if self.view.screen == Screen::Chat && expired(self.expires) {
            return self.expire();
        }
        match (&self.view.screen, action) {
            (
                Screen::Locked,
                Unlock {
                    password: passphrase,
                },
            ) => {
                let (mut vault, data) = Vault::open(&passphrase)?;
                drop(passphrase);
                self.restore(Box::new(move |bytes| vault.save(bytes)), data)
            }
            (Screen::Auth, Code { origin, email }) => {
                let instance = self.registration(&origin)?;
                self.call(json!({"op":"code", "email":email.trim()}))?;
                self.view.notice = format!("Check your email for a code. Instance {instance}");
                Ok(())
            }
            (
                Screen::Auth,
                Signup {
                    origin,
                    email,
                    password,
                    code,
                    username,
                    display_name,
                },
            ) => {
                let instance = self.registration(&origin)?;
                let response = self.request(json!({
                    "op":"signup","email":email.trim(),"password":password.as_str(),
                    "code":code.trim(),"username":username.trim(),"display_name":display_name.trim(),
                }))?;
                if response["error"] == "" && response["me"]["instance"] != instance {
                    return Err("The account did not match the advertised instance.".into());
                }
                self.accept(response, None)?;
                self.start_chat()
            }
            (
                Screen::Auth,
                Login {
                    origin,
                    instance,
                    email,
                    password,
                },
            ) => {
                self.connect(&origin)?;
                self.login(instance.trim(), email.trim(), password)
            }
            (Screen::Totp, Totp { code }) => {
                let challenge = self.challenge.take().ok_or(BAD_REPLY)?;
                self.view.screen = Screen::Auth;
                let response = self.request(json!({
                    "op":"verify_totp","handle":challenge.handle.as_str(),"code":code.trim()
                }))?;
                self.accept(response, Some(challenge.device))?;
                self.start_chat()
            }
            (Screen::Chat, Lookup { username }) => {
                self.check_delay()?;
                let result = self.call(json!({"op":"lookup","username":username.trim()}))?;
                let id = result["found"]["id"].as_u64().ok_or(BAD_REPLY)?;
                if !self.view.peers.iter().any(|peer| peer.id == id) {
                    return Err("Choose an account other than your own.".into());
                }
                self.view.selected = Some(id);
                Ok(())
            }
            (Screen::Chat, Listen { peer, contact }) if self.view.secret.peers.contains(&peer) => {
                // Never queue another thread and account snapshot behind a slow
                // relay shutdown, or race it for this account's incoming packets.
                if self.call.is_some() {
                    return Err("Stop listening before opening another call.".into());
                }
                if self
                    .voice
                    .as_ref()
                    .is_some_and(|thread| !thread.is_finished())
                {
                    return Err("The previous call is still closing. Try again shortly.".into());
                }
                let (call, listener) = Call::new(peer, self.expires, contact);
                self.voice = listener.start(&self.record.origin, &self.record.state);
                if self.voice.is_none() {
                    return Err("Could not start voice.".into());
                }
                self.call = Some(call);
                Ok(())
            }
            (Screen::Chat, Dial { peer }) => self.active_call(peer)?.begin(Phase::Idle),
            (Screen::Chat, Answer { peer }) => self.active_call(peer)?.begin(Phase::Ringing),
            (Screen::Chat, Mute { peer, enabled }) => self.active_call(peer)?.set_muted(enabled),
            (Screen::Chat, VoiceStatus { .. }) => {
                if let Some(call) = &self.call {
                    call.refresh();
                }
                Ok(())
            }
            (Screen::Chat, Hangup {}) => Ok(()),
            (Screen::Chat, InitCard {}) => {
                self.call(json!({"op":"secret_init"}))?;
                Ok(())
            }
            (Screen::Chat, Pair { peer, card }) => {
                self.check_delay()?;
                let username = self
                    .view
                    .peers
                    .iter()
                    .find(|p| p.id == peer)
                    .ok_or("Look up the recipient first.")?
                    .username
                    .clone();
                let lookup = self.call(json!({"op":"lookup","username":username}))?;
                if lookup["found"]["id"].as_u64() != Some(peer) {
                    return Err("The username changed. Look up the recipient again.".into());
                }
                self.call(json!({"op":"secret_pair","peer":peer,"card":card.trim()}))
                    .map_err(|error| {
                        if error == error_message("invalid_request") {
                            "Check the device card, server and recipient.".into()
                        } else {
                            error
                        }
                    })?;
                self.view.notice = "Verified device paired.".into();
                Ok(())
            }
            (Screen::Chat, PreferSecret { enabled }) => {
                self.call(json!({"op":"secret_preference","enabled":enabled}))?;
                Ok(())
            }
            (Screen::Chat, SecretSend { peer, text }) => {
                validate_text(&text)?;
                let queued = self.call(json!({"op":"secret_queue","peer":peer,"text":text}))?;
                self.view.queued = true;
                self.check_delay()?;
                self.call(json!({"op":"secret_retry","request_id":queued["request_id"]}))?;
                Ok(())
            }
            (Screen::Chat, SecretRetry { request_id: id }) => {
                self.check_delay()?;
                self.call(json!({"op":"secret_retry","request_id":id}))?;
                Ok(())
            }
            (Screen::Chat, Send { peer, text }) => {
                validate_text(&text)?;
                let queued = self.call(json!({"op":"queue","peer":peer,"text":text}))?;
                self.view.queued = true;
                self.check_delay()?;
                self.call(json!({"op":"retry","request_id":queued["request_id"]}))?;
                Ok(())
            }
            (Screen::Chat, Retry { request_id: id }) => {
                // A lost acknowledgement may already be in the cloud inbox.
                // Secret Chat availability has no bearing on this send.
                if self.poll_cloud()? {
                    return Err("Still catching up. Retry once sync finishes.".into());
                }
                if self
                    .view
                    .messages
                    .iter()
                    .any(|m| m.outgoing && m.request_id == id && m.status == "pending")
                {
                    self.call(json!({"op":"retry","request_id":id}))?;
                }
                Ok(())
            }
            (Screen::Chat, Poll { .. }) => self.poll(),
            _ => Err("That action is no longer available.".into()),
        }
    }

    fn connect(&mut self, server: &str) -> Result<(), String> {
        let http = Http::new(server.trim()).map_err(|_| error_message("invalid_server"))?;
        if !self.record.state.is_empty() && self.record.origin != http.origin() {
            return Err(RECOVER.into());
        }
        if self
            .transport
            .as_ref()
            .is_none_or(|t| t.origin() != http.origin())
        {
            self.transport = Some(Box::new(http));
            self.cooldown = None;
        }
        self.check_delay()
    }

    fn registration(&mut self, origin: &str) -> Result<String, String> {
        if !self.record.state.is_empty() {
            return Err(RECOVER.into());
        }
        self.connect(origin)?;
        let capabilities = self.call(json!({"op":"capabilities"}))?;
        Ok(capabilities["instance"].as_str().ok_or(BAD_REPLY)?.into())
    }

    fn login(&mut self, instance: &str, email: &str, password: Secret) -> Result<(), String> {
        let device = Device::prepare(self.record.device.as_ref(), self.origin()?, instance, email)?;
        // password_login checks the canonical origin and instance via capabilities
        // before submitting the public key. The password only follows a valid proof.
        let begin = self.call(json!({"op":"password_login","instance":instance,
            "email":email,"device_key":device.public_key()?}))?;
        let signature = device
            .sign(begin["transcript"].as_str().ok_or(BAD_REPLY)?)
            .inspect_err(|_| self.cancel())?;
        let finish = self.request(json!({"op":"auth_continue","handle":begin["handle"],
            "device_signature":signature,"password":password.as_str()}))?;
        drop(password);
        if finish["step"] == "totp_required" {
            self.challenge = Some(Challenge {
                handle: Secret::new(finish["handle"].as_str().ok_or(BAD_REPLY)?.into()),
                device,
            });
            self.view.screen = Screen::Totp;
            return Ok(());
        }
        self.accept(finish, Some(device))?;
        self.start_chat()
    }

    fn cancel(&mut self) {
        if let Some(transport) = &self.transport {
            execute(transport.as_ref(), "", json!({"op":"auth_cancel"}));
        }
    }

    fn restore(&mut self, save: Box<Save>, bytes: Zeroizing<Vec<u8>>) -> Result<(), String> {
        if !bytes.is_empty() {
            let record: Record = serde_json::from_slice(&bytes).map_err(|_| BAD_RECORD)?;
            // Release the decrypted snapshot before the client builds a full view.
            drop(bytes);
            if let Some(device) = &record.device {
                device.public_key().map_err(|_| BAD_RECORD)?;
            }
            self.connect(&record.origin).map_err(|_| BAD_RECORD)?;
            if self.origin()? != record.origin {
                return Err(BAD_RECORD.into());
            }
            self.record = record;
        }
        self.save = Some(save);
        self.view.screen = Screen::Auth;
        if self.record.state.is_empty() {
            return Ok(());
        }
        if let Err(error) = self.call(json!({"op":"view"})) {
            // A format upgrade can fail to commit a valid account. Preserve
            // the storage error if the commit already locked the session.
            if self.save.is_none() {
                return Err(error);
            }
            return self.lock_error(BAD_RECORD);
        }
        if self.view.screen == Screen::Chat {
            return self.start_chat();
        }
        Ok(())
    }

    fn start_chat(&mut self) -> Result<(), String> {
        if self.view.screen != Screen::Chat {
            return Err(BAD_REPLY.into());
        }
        if expired(self.expires) {
            return self.expire();
        }
        self.poll()
    }

    // Bound a worker turn so a busy inbox cannot starve lock or sign-out.
    fn poll_cloud(&mut self) -> Result<bool, String> {
        self.check_delay()?;
        for _ in 0..2 {
            if self.call(json!({"op":"poll"}))?["more"] != true {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn poll(&mut self) -> Result<(), String> {
        let mut more = self.poll_cloud()?;
        if !self.view.secret.peers.is_empty() {
            more |= self.call(json!({"op":"secret_poll"}))?["more"] == true;
        }
        if more {
            self.view.notice = "Catching up on messages…".into();
        }
        Ok(())
    }

    fn check_delay(&self) -> Result<(), String> {
        if let Some(until) = self.cooldown
            && until > Instant::now()
        {
            return Err(format!(
                "Try again in {} seconds.",
                until.saturating_duration_since(Instant::now()).as_secs() + 1
            ));
        }
        Ok(())
    }

    fn origin(&self) -> Result<&str, String> {
        self.transport
            .as_ref()
            .map(|t| t.origin())
            .ok_or_else(|| BAD_RECORD.into())
    }

    fn request(&self, command: Value) -> Result<Value, String> {
        let transport = TimedTransport {
            inner: self.transport.as_deref().ok_or(BAD_RECORD)?,
            expired: &|| self.rpc_deadline.is_some_and(|end| Instant::now() >= end),
            interrupted: Cell::new(false),
        };
        Ok(transport.execute(&self.record.state, command))
    }

    fn call(&mut self, command: Value) -> Result<Value, String> {
        let response = self.request(command)?;
        let rejected = response["error"] == "unauthenticated" && self.view.screen == Screen::Chat;
        let result = self.accept(response, None);
        if rejected && self.save.is_some() {
            self.expire()?;
        }
        result
    }

    fn expire(&mut self) -> Result<(), String> {
        let response = self.request(json!({"op":"expire"}))?;
        self.accept(response, None)?;
        Err(EXPIRED.into())
    }

    fn logout(&mut self) -> Result<(), String> {
        let remote = self.view.screen == Screen::Chat;
        let revoked = remote && self.request(json!({"op":"logout"}))?["error"] == "";
        self.record = Record::default();
        self.persist()?;
        self.view = View {
            screen: Screen::Auth,
            ..View::default()
        };
        self.expires = 0;
        self.transport = None;
        self.cooldown = None;
        if remote && !revoked {
            return Err(
                "Signed out locally. The server did not confirm session revocation.".into(),
            );
        }
        Ok(())
    }

    fn accept(&mut self, mut response: Value, device: Option<Device>) -> Result<Value, String> {
        // Even a failed command can change the outbox or consume receipts.
        // Never project, retry, or acknowledge anything ahead of this commit.
        if let Value::String(state) = response["state"].take() {
            if state != self.record.state || (device.is_some() && response["error"] == "") {
                let origin = self.origin()?.to_owned();
                if response["error"] == "" && (device.is_some() || self.record.state.is_empty()) {
                    self.record.device = device;
                }
                self.record.origin = origin;
                self.record.state.zeroize();
                self.record.state = state;
                self.persist()?;
            }
            if !self.record.state.is_empty() {
                self.expires = response["expires_at_ms"].as_i64().ok_or(BAD_REPLY)?;
                if self.expires == 0 {
                    self.view = View {
                        screen: Screen::Auth,
                        can_discard: true,
                        queued: self.view.queued,
                        ..View::default()
                    };
                } else if self.project(&mut response).is_err() {
                    return self.lock_error(BAD_REPLY);
                }
            } else {
                self.view = View {
                    screen: Screen::Auth,
                    ..View::default()
                };
                self.expires = 0;
            }
        }
        let error = response["error"].as_str().ok_or(BAD_REPLY)?;
        if error.is_empty() {
            return Ok(response);
        }
        let seconds = response["retry_after_seconds"].as_u64().unwrap_or_default();
        if seconds > 0 {
            self.cooldown = Instant::now().checked_add(Duration::from_secs(seconds));
            return Err(format!(
                "{} Try again in {seconds} seconds.",
                error_message(error)
            ));
        }
        Err(error_message(error).into())
    }

    fn project(&mut self, response: &mut Value) -> Result<(), String> {
        let me = &response["me"];
        let own = me["id"].as_u64().ok_or(BAD_REPLY)?;
        self.view.own_id = Some(own);
        self.view.username = me["username"].as_str().ok_or(BAD_REPLY)?.into();
        self.view.me = format!(
            "@{} · {} · {}",
            self.view.username,
            me["instance"].as_str().ok_or(BAD_REPLY)?,
            self.record.origin
        );
        self.view.secret =
            serde_json::from_value(response["secret"].take()).map_err(|_| BAD_REPLY)?;
        self.view.expires_at_ms = Some(self.expires);
        self.view.screen = Screen::Chat;
        self.view.can_discard = false;
        self.view.peers = response["peers"]
            .as_array_mut()
            .ok_or(BAD_REPLY)?
            .iter_mut()
            .map(|p| {
                Ok(Peer {
                    id: p["id"].as_u64().ok_or(BAD_REPLY)?,
                    username: take_string(&mut p["username"])?,
                    display_name: take_string(&mut p["display_name"])?,
                })
            })
            .collect::<Result<_, String>>()?;
        self.view.messages = response["messages"]
            .as_array_mut()
            .ok_or(BAD_REPLY)?
            .iter_mut()
            .map(|m| {
                let sender = m["sender"].as_u64().ok_or(BAD_REPLY)?;
                let outgoing = sender == own;
                let mut text = take_string(&mut m["text"])?;
                if !m["attachment"].is_null() {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str("[Attachment unavailable on desktop]");
                }
                Ok(Message {
                    peer: if outgoing {
                        m["recipient"].as_u64().ok_or(BAD_REPLY)?
                    } else {
                        sender
                    },
                    outgoing,
                    text,
                    request_id: take_string(&mut m["request_id"])?,
                    accepted_at_ms: m["accepted_at_ms"].as_i64().filter(|time| *time > 0),
                    status: take_string(&mut m["status"])?,
                })
            })
            .collect::<Result<_, String>>()?;
        Ok(())
    }

    fn persist(&mut self) -> Result<(), String> {
        let bytes = match self.record.encode() {
            Ok(bytes) => bytes,
            Err(error) => return self.lock_error(error),
        };
        if self.save.as_mut().is_none_or(|save| save(bytes).is_err()) {
            return self.lock_error(SAVE_ERROR);
        }
        Ok(())
    }

    fn reset(&mut self) {
        // Dropping Call shuts the audio gate immediately. Keep the join handle
        // across unlocks until the listener's final network request returns.
        *self = Self {
            voice: self.voice.take(),
            ..Self::default()
        };
    }

    fn lock_error<T>(&mut self, message: &str) -> Result<T, String> {
        let queued = self.view.queued;
        self.reset();
        self.view.queued = queued;
        Err(message.into())
    }
}

pub(crate) fn expired(expires: i64) -> bool {
    expires <= 0
        || !SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .is_ok_and(|now| now.as_millis() < expires as u128)
}

fn validate_text(text: &str) -> Result<(), String> {
    if text.trim().is_empty() || text.contains('\0') || text.len() > 4096 {
        return Err(
            "Enter a nonblank message of up to 4096 UTF-8 bytes without NUL characters.".into(),
        );
    }
    Ok(())
}

fn take_string(value: &mut Value) -> Result<String, String> {
    match value.take() {
        Value::String(text) => Ok(text),
        _ => Err(BAD_REPLY.into()),
    }
}

fn error_message(code: &str) -> &'static str {
    match code {
        "invalid_server" => "Check the server origin and instance. Use HTTPS or loopback HTTP.",
        "invalid_state" => BAD_RECORD,
        "invalid_request" => "Check your details or start sign-in again.",
        "unsupported_version" => "This server does not support this client version.",
        "unauthenticated" => EXPIRED,
        "invalid_credentials" => "Sign-in failed. Check the email and password.",
        "invalid_code" => "Invalid or expired code. Start again.",
        "username_taken" => "That username is taken.",
        "account_exists" => "An account already exists. Sign in instead.",
        "forbidden" => "The server denied this request.",
        "not_found" => "Account or message not found.",
        "conflict" => "This request conflicts with existing account or message data.",
        "rate_limited" => "Too many requests. Wait and try again.",
        "network" => "Could not reach the server. Check your connection.",
        "request_timeout" => "The request timed out. Check your connection and try again.",
        "unavailable" => "The server is temporarily unavailable.",
        "invalid_response" => "The server returned an invalid response.",
        _ => "The request could not be completed.",
    }
}
