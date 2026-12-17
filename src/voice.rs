//! The engine owns the control handle. Only the dedicated voice thread
//! receives a snapshot, and it passes that snapshot to the client once.
mod audio;

use audio::Buffers;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase {
    Opening,
    Idle,
    Dialing,
    Ringing,
    Connected { direct: bool },
    Unavailable,
    DeviceError,
}

impl Phase {
    fn parse(reply: &Value) -> Result<Self, Self> {
        if reply.get("error").is_some_and(|e| e != "") {
            return Err(Self::Unavailable);
        }
        let direct = match reply["route"].as_str() {
            Some("relay") => false,
            Some("direct") => true,
            _ => return Err(Self::Unavailable),
        };
        match reply["phase"].as_str() {
            Some("idle") => Ok(Self::Idle),
            Some("dialing") => Ok(Self::Dialing),
            Some("ringing") => Ok(Self::Ringing),
            Some("connected") => Ok(Self::Connected { direct }),
            _ => Err(Self::Unavailable),
        }
    }

    fn interval(self) -> Duration {
        Duration::from_millis(match self {
            Self::Connected { .. } => 40,
            Self::Ringing | Self::Dialing => 200,
            _ => 1000,
        })
    }
}

#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    peer: u64,
    phase: &'static str,
    direct: bool,
    muted: bool,
}

// A stalled native process cannot leave the microphone running indefinitely.
const HEARTBEAT_MS: u64 = 5000;
struct Gate {
    started: Instant,
    refreshed_ms: AtomicU64,
    expires: i64,
    stopped: AtomicBool,
    // Odd values mute the mic. Preserve every transition, including between callbacks.
    mute_epoch: AtomicUsize,
}

impl Gate {
    fn live(&self) -> bool {
        if self.started.elapsed().as_millis() as u64
            >= self.refreshed_ms.load(SeqCst) + HEARTBEAT_MS
        {
            self.stopped.store(true, SeqCst);
        }
        !self.stopped.load(SeqCst) && !crate::engine::expired(self.expires)
    }
}

pub struct Call {
    pub peer: u64,
    gate: Arc<Gate>,
    commands: SyncSender<Phase>,
    updates: Receiver<Phase>,
    phase: Phase,
}

impl Drop for Call {
    fn drop(&mut self) {
        self.gate.stopped.store(true, SeqCst);
    }
}

pub struct Listener {
    pub peer: u64,
    pub contact: bool,
    gate: Arc<Gate>,
    commands: Receiver<Phase>,
    updates: SyncSender<Phase>,
}

impl Call {
    pub fn new(peer: u64, expires: i64, contact: bool) -> (Self, Listener) {
        let gate = Arc::new(Gate {
            started: Instant::now(),
            refreshed_ms: 0.into(),
            expires,
            stopped: false.into(),
            mute_epoch: 0.into(),
        });
        let (send, commands) = mpsc::sync_channel(1);
        let (updates, receive) = mpsc::sync_channel(8);
        let listener = Listener {
            peer,
            contact,
            gate: gate.clone(),
            commands,
            updates,
        };
        (
            Self {
                peer,
                gate,
                commands: send,
                updates: receive,
                phase: Phase::Opening,
            },
            listener,
        )
    }

    pub fn status(&mut self) -> Status {
        let phase = self.phase();
        Status {
            peer: self.peer,
            phase: match phase {
                Phase::Opening => "opening",
                Phase::Idle => "idle",
                Phase::Dialing => "dialing",
                Phase::Ringing => "ringing",
                Phase::Connected { .. } => "connected",
                Phase::Unavailable => "unavailable",
                Phase::DeviceError => "device_error",
            },
            direct: matches!(phase, Phase::Connected { direct: true }),
            muted: self.muted(),
        }
    }

    pub fn refresh(&self) {
        if self.gate.live() {
            self.gate
                .refreshed_ms
                .store(self.gate.started.elapsed().as_millis() as u64, SeqCst);
        }
    }

    fn phase(&mut self) -> Phase {
        if !self.gate.live() {
            return Phase::Unavailable;
        }
        loop {
            match self.updates.try_recv() {
                Ok(phase) => self.phase = phase,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.phase != Phase::DeviceError {
                        self.phase = Phase::Unavailable;
                    }
                    break;
                }
            }
        }
        self.phase
    }

    pub fn begin(&mut self, expected: Phase) -> Result<(), String> {
        self.refresh();
        if !matches!(expected, Phase::Idle | Phase::Ringing)
            || self.phase() != expected
            || self.commands.try_send(expected).is_err()
        {
            return Err("The call state changed. Check the call again.".into());
        }
        self.phase = Phase::Dialing;
        Ok(())
    }

    pub fn set_muted(&mut self, enabled: bool) -> Result<(), String> {
        self.refresh();
        if !matches!(self.phase(), Phase::Connected { .. }) {
            return Err("No connected call.".into());
        }
        if enabled != self.muted() {
            self.toggle_mute();
        }
        Ok(())
    }

    pub fn muted(&self) -> bool {
        self.gate.mute_epoch.load(SeqCst) & 1 != 0
    }

    pub fn toggle_mute(&self) {
        self.gate.mute_epoch.fetch_add(1, SeqCst);
    }
}

impl Listener {
    pub fn start(self, origin: &str, state: &str) -> Option<JoinHandle<()>> {
        let open = json!({"op":"voice", "action":"open", "server":origin,
            "state":state, "peer":self.peer, "contact":self.contact});
        std::thread::Builder::new()
            .name("voice".into())
            .spawn(move || {
                if self.gate.live() {
                    let result = self.run(open, elsewire_client::voice);
                    if let Err(phase) = result {
                        let _ = self.publish(phase);
                    }
                    elsewire_client::voice(json!({"op":"voice", "action":"close"}));
                }
            })
            .ok()
    }

    pub(crate) fn publish(&self, phase: Phase) -> Result<(), Phase> {
        self.updates
            .try_send(phase)
            .map_err(|_| Phase::Unavailable)?;
        Ok(())
    }

    fn run(&self, mut command: Value, mut invoke: impl FnMut(Value) -> Value) -> Result<(), Phase> {
        let mut audio = Audio(None);
        let mut phase = Phase::Opening;
        let mut consent = false;
        while self.gate.live() {
            let start = Instant::now();
            let reply = invoke(command);
            if !self.gate.live() {
                break;
            }
            let next = Phase::parse(&reply)?;
            if matches!(next, Phase::Connected { .. }) {
                if !consent {
                    return Err(Phase::Unavailable);
                }
                if audio.0.is_none() {
                    audio.0 =
                        Some(Buffers::start(self.gate.clone()).map_err(|_| Phase::DeviceError)?);
                }
                if let Some(data) = reply.get("pcm") {
                    audio
                        .0
                        .as_ref()
                        .unwrap()
                        .play(data.as_str().ok_or(Phase::Unavailable)?)
                        .map_err(|_| Phase::Unavailable)?;
                }
            } else {
                audio = Audio(None);
                if matches!(next, Phase::Idle | Phase::Ringing) {
                    consent = false;
                    self.gate.mute_epoch.store(0, SeqCst);
                }
            }
            if phase != next {
                phase = next;
                self.publish(phase)?;
            }
            let wait = phase.interval().saturating_sub(start.elapsed());
            let action = match self.commands.recv_timeout(wait) {
                Ok(request)
                    if request == phase && matches!(phase, Phase::Ringing | Phase::Idle) =>
                {
                    consent = true;
                    phase = Phase::Opening;
                    if request == Phase::Ringing {
                        "answer"
                    } else {
                        "dial"
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
                _ => "tick",
            };
            command = json!({"op":"voice", "action":action});
            if let Some(buffers) = &audio.0 {
                command["pcm"] = Value::String(
                    buffers
                        .capture(&self.gate)
                        .map_err(|_| Phase::DeviceError)?,
                );
            }
        }
        Ok(())
    }
}

struct Audio(Option<Arc<Buffers>>);

impl Drop for Audio {
    fn drop(&mut self) {
        if let Some(buffers) = &self.0 {
            buffers.stop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_capture_from_an_unexpected_connection() {
        let (_call, worker) = Call::new(8, i64::MAX, false);
        assert_eq!(
            worker.run(json!({}), |_| json!({"phase":"connected","route":"relay"})),
            Err(Phase::Unavailable)
        );
        assert_eq!(
            Phase::parse(&json!({"error":"expired","phase":"idle","route":"direct"})),
            Err(Phase::Unavailable)
        );
        assert_eq!(
            Phase::parse(&json!({"phase":"connected","route":"unknown"})),
            Err(Phase::Unavailable)
        );
        assert_eq!(
            Phase::parse(&json!({"phase":"connected","route":"direct"})),
            Ok(Phase::Connected { direct: true })
        );
    }

    #[test]
    fn explicit_commands_match_the_visible_call_state() {
        for (phase, expected) in [(Phase::Idle, "dial"), (Phase::Ringing, "answer")] {
            let (mut call, worker) = Call::new(1, i64::MAX, false);
            assert!(call.begin(phase).is_err());
            assert!(worker.commands.try_recv().is_err());
            call.phase = phase;
            call.begin(phase).unwrap();
            let mut actions = Vec::new();
            let result = worker.run(json!({"action":"open"}), |cmd| {
                actions.push(cmd["action"].as_str().unwrap().to_owned());
                assert!(cmd.get("pcm").is_none());
                if actions.len() == 1 {
                    let name = if phase == Phase::Idle {
                        "idle"
                    } else {
                        "ringing"
                    };
                    json!({"phase":name,"route":"relay"})
                } else {
                    json!({"error":"expired"})
                }
            });
            assert_eq!(actions, ["open", expected]);
            assert_eq!(result, Err(Phase::Unavailable));
        }
    }

    #[test]
    fn missed_heartbeat_stops_audio_and_cannot_be_renewed() {
        let (mut call, listener) = Call::new(1, i64::MAX, false);
        listener.publish(Phase::Connected { direct: true }).unwrap();
        call.set_muted(true).unwrap();
        call.set_muted(true).unwrap();
        let status = call.status();
        assert!(status.muted && status.direct && status.phase == "connected");
        drop(listener);
        Arc::get_mut(&mut call.gate).unwrap().started -= Duration::from_millis(HEARTBEAT_MS * 2);
        call.refresh();
        assert!(call.gate.stopped.load(SeqCst));
        assert_eq!(call.status().phase, "unavailable");
        assert!(call.set_muted(false).is_err());
    }

    #[test]
    fn closed_and_expired_calls_do_not_start_a_worker_session() {
        for expires in [1, i64::MAX] {
            let (call, worker) = Call::new(1, expires, false);
            assert_eq!(worker.gate.live(), expires == i64::MAX);
            drop(call);
            assert!(
                worker
                    .run(Value::Null, |_| panic!("unexpected open"))
                    .is_ok()
            );
        }
    }
}
