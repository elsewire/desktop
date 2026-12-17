//! A paired pane owns the control handle. Only the dedicated voice thread
//! receives a snapshot, and it passes that snapshot to the client once.
mod audio;

use audio::Buffers;
use eframe::egui::Context;
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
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

struct Gate {
    expires: i64,
    stopped: AtomicBool,
    // Odd values mute the mic. Preserve every transition, including between callbacks.
    mute_epoch: AtomicUsize,
}

impl Gate {
    fn live(&self) -> bool {
        !self.stopped.load(SeqCst) && !crate::engine::expired(self.expires)
    }
}

pub struct Call {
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
    ctx: Context,
    gate: Arc<Gate>,
    commands: Receiver<Phase>,
    updates: SyncSender<Phase>,
}

impl Call {
    pub fn new(ctx: Context, peer: u64, expires: i64, contact: bool) -> (Self, Listener) {
        let gate = Arc::new(Gate {
            expires,
            stopped: false.into(),
            mute_epoch: 0.into(),
        });
        let (send, commands) = mpsc::sync_channel(1);
        let (updates, receive) = mpsc::sync_channel(8);
        let listener = Listener {
            peer,
            contact,
            ctx,
            gate: gate.clone(),
            commands,
            updates,
        };
        (
            Self {
                gate,
                commands: send,
                updates: receive,
                phase: Phase::Opening,
            },
            listener,
        )
    }

    pub fn phase(&mut self) -> Phase {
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

    pub fn accept_or_dial(&mut self) {
        if matches!(self.phase, Phase::Idle | Phase::Ringing)
            && self.commands.try_send(self.phase).is_ok()
        {
            // Expose cancellation while the setup request is still in flight.
            self.phase = Phase::Dialing;
        }
    }

    pub fn muted(&self) -> bool {
        self.gate.mute_epoch.load(SeqCst) & 1 != 0
    }

    pub fn toggle_mute(&self) {
        self.gate.mute_epoch.fetch_add(1, SeqCst);
    }
}

impl Listener {
    pub fn start(
        self,
        origin: &str,
        state: &str,
        previous: Option<JoinHandle<()>>,
    ) -> Option<JoinHandle<()>> {
        let open = json!({"op":"voice", "action":"open", "server":origin,
            "state":state, "peer":self.peer, "contact":self.contact});
        std::thread::Builder::new()
            .name("voice".into())
            .spawn(move || {
                // Do not race a previous worker for this account's incoming packets.
                if let Some(worker) = previous {
                    let _ = worker.join();
                }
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
        self.ctx.request_repaint();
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
        let (_call, worker) = Call::new(Context::default(), 8, i64::MAX, false);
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
            let (mut call, worker) = Call::new(Context::default(), 1, i64::MAX, false);
            call.accept_or_dial();
            assert!(worker.commands.try_recv().is_err());
            call.phase = phase;
            call.accept_or_dial();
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
    fn closed_and_expired_panes_do_not_start_a_worker_session() {
        for expires in [1, i64::MAX] {
            let (call, worker) = Call::new(Context::default(), 1, expires, false);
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
