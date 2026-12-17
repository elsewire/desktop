//! One account per native application process. Only inherited pipes carry requests.
mod engine;
mod model;
mod vault;
mod voice;

use engine::Engine;
use model::{Action, Message, View};
use std::io::{self, BufRead, Read, Write};
use std::process::ExitCode;
use zeroize::{Zeroize, Zeroizing};

const MAX_REQUEST: usize = 64 * 1024;
const MAX_REPLY: usize = 32 * 1024 * 1024;

fn main() -> ExitCode {
    // Panic payloads and parser errors can contain private request fields.
    std::panic::set_hook(Box::new(|_| {}));
    let mut args = std::env::args_os().skip(1);
    if let Some(flag) = args.next() {
        if flag == "--version" && args.next().is_none() {
            println!("Elsewire worker {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        return ExitCode::FAILURE;
    }
    match serve(io::stdin().lock(), io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

// Buffer before writing so a projection that exceeds the limit cannot leave
// a partial JSON frame on the pipe.
#[derive(Default)]
struct Frame(Zeroizing<Vec<u8>>);

impl Write for Frame {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() >= MAX_REPLY - self.0.len() {
            return Err(io::Error::other("Reply exceeds the frame limit."));
        }
        self.0.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

// Reduce only the copy sent to the native client. The engine retains the
// complete outbox for retries, including pending entries outside this window.
fn recent_history(rows: &mut std::sync::Arc<[Message]>) {
    const RECENT: usize = 512;
    const PENDING: usize = 64;
    let (older, latest) = rows.split_at(rows.len().saturating_sub(RECENT));
    if older.is_empty() {
        return;
    }
    let mut pending = older
        .iter()
        .rev()
        .filter(|row| row.outgoing && row.status == "pending")
        .take(PENDING)
        .cloned()
        .collect::<Vec<_>>();
    pending.reverse();
    pending.extend_from_slice(latest);
    *rows = pending.into();
}

fn encode(engine: &mut Engine, mut view: View) -> io::Result<Frame> {
    let mut frame = Frame::default();
    if serde_json::to_writer(&mut frame, &view).is_err() {
        frame.0.zeroize();
        recent_history(&mut view.messages);
        recent_history(&mut view.secret.messages);
        if !view.notice.is_empty() {
            view.notice.push(' ');
        }
        view.notice.push_str("Some older messages are hidden by the desktop size limit. Full history remains in the vault.");
        if serde_json::to_writer(&mut frame, &view).is_err() {
            frame.0.zeroize();
            let mut error = rejected(engine, "Account data exceeds the desktop reply limit.");
            error.queued = view.queued;
            serde_json::to_writer(&mut frame, &error)?;
        }
    }
    frame.0.push(b'\n');
    Ok(frame)
}

fn rejected(engine: &mut Engine, reason: &str) -> View {
    let mut view = engine.handle(Action::Lock {});
    view.error = reason.into();
    view
}

fn serve(mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    let mut engine = Engine::default();
    let mut line = Zeroizing::new(Vec::with_capacity(MAX_REQUEST));
    loop {
        if input
            .by_ref()
            .take(MAX_REQUEST as u64)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(());
        }
        let incomplete = line.last() != Some(&b'\n');
        let view = if incomplete {
            line.zeroize();
            Some(rejected(
                &mut engine,
                "Incomplete or oversized worker request.",
            ))
        } else {
            let action = serde_json::from_slice(&line);
            line.zeroize();
            match action {
                Ok(action) => engine.dispatch(action),
                Err(_) => Some(rejected(&mut engine, "Invalid worker request.")),
            }
        };
        if let Some(view) = view {
            let frame = encode(&mut engine, view)?;
            output.write_all(&frame.0)?;
        } else {
            output.write_all(b"{\"unchanged\":true}\n")?;
        }
        output.flush()?;
        if incomplete {
            // Lock and reply before waiting for a delimiter that may never arrive.
            input.skip_until(b'\n')?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn replies(input: &[u8]) -> Vec<Value> {
        let mut output = Vec::new();
        serve(input, &mut output).unwrap();
        assert_eq!(output.last(), Some(&b'\n'));
        std::str::from_utf8(&output)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    fn framing_counts_newlines_and_recovers_after_an_oversized_request() {
        let mut input = br#"{"op":"lock"}"#.to_vec();
        input.resize(MAX_REQUEST - 1, b' ');
        input.push(b'\n');
        input.extend(vec![b' '; MAX_REQUEST]);
        input.extend_from_slice(b"{\"op\":\"lock\"}\n{\"op\":\"lock\"}\n{\"op\":\"lock\"}");
        let frames = replies(&input);
        assert_eq!(frames.len(), 4);
        for (frame, valid) in frames.iter().zip([true, false, true, false]) {
            assert_eq!(frame["screen"], "locked");
            assert_eq!(frame["error"] == "", valid);
            assert_eq!(frame["notice"], "");
            assert!(frame["voice"].is_null());
        }
    }

    #[test]
    fn oversized_request_is_rejected_before_draining_the_pipe() {
        struct Stalled;
        impl Read for Stalled {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::ErrorKind::WouldBlock.into())
            }
        }
        let bytes = vec![b' '; MAX_REQUEST];
        let input = io::BufReader::new(bytes.as_slice().chain(Stalled));
        let mut output = Vec::new();
        assert_eq!(
            serve(input, &mut output).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        let frame: Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(frame["screen"], "locked");
        assert_ne!(frame["error"], "");
    }

    #[test]
    fn invalid_requests_never_echo_secrets_or_execute_partial_actions() {
        for line in [
            br#"{"op":"unlock","password":"DO_NOT_ECHO","state":1}"#.as_slice(),
            br#"{"op":"lock","op":"poll"}"#,
            br#"{"op":"lock","extra":false}"#,
            br#"{"op":"lock","compact":true}"#,
            br#"{"op":"poll","compact":1}"#,
            br#"{"op":"voice_status","compact":true,"compact":true}"#,
            br#"{"op":"login"}"#,
            br#"{"op":"listen","peer":1,"contact":1}"#,
            br#"{"op":"secret_send","peer":0,"text":"DO_NOT_ECHO"}"#,
            br#"{"op":"send","peer":9223372036854775808,"text":"DO_NOT_ECHO"}"#,
            br#"{"op":"dial","peer":1.0}"#,
            br#"{"op":"answer","peer":"1"}"#,
            br#"{"op":"lock"}{}"#,
            b"\xff",
            b"",
        ] {
            let frame = replies(&[line, b"\n"].concat()).pop().unwrap();
            assert_eq!(frame["error"], "Invalid worker request.");
            assert!(!frame.to_string().contains("DO_NOT_ECHO"));
        }
    }

    #[test]
    fn large_projection_preserves_the_vault_view_and_pending_message_identity() {
        // Control characters expand to six bytes each in the JSON reply.
        let messages = (0..1400)
            .map(|id| Message {
                peer: 5,
                outgoing: true,
                text: "\u{0001}".repeat(4096),
                request_id: id.to_string(),
                accepted_at_ms: None,
                status: if id == 9 { "pending" } else { "accepted" }.into(),
            })
            .collect();
        let original = View {
            messages,
            queued: true,
            screen: model::Screen::Chat,
            ..View::default()
        };
        let frame = encode(&mut Engine::default(), original.clone()).unwrap();
        let value: Value = serde_json::from_slice(&frame.0).unwrap();
        assert_eq!(original.messages.len(), 1400);
        assert_eq!(value["screen"], "chat");
        assert_eq!(value["queued"], true);
        assert_eq!(value["messages"][0]["request_id"], "9");
        assert_eq!(value["messages"][512]["request_id"], "1399");
        assert!(value["notice"].as_str().unwrap().contains("hidden"));
    }

    #[test]
    fn output_reserves_room_for_the_delimiter() {
        let mut frame = Frame::default();
        frame.0.resize(MAX_REPLY - 2, 0);
        frame.write_all(b"a").unwrap();
        assert!(frame.write_all(b"b").is_err());
        assert_eq!(frame.0.len(), MAX_REPLY - 1);
    }
}
