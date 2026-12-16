use crate::InputInstruction;
use crate::keyboard_parser::{KittyKeyboardParser, KittyParseItem};
use crate::os_input_output::{ClientOsApi, STDIN_EOF};
use crate::stdin_ansi_parser::StdinAnsiParser;
#[cfg(windows)]
use crate::stdin_handler_windows::enable_vt_input;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use zellij_utils::{
    channels::SenderWithContext,
    vendored::termwiz::input::{InputEvent, InputParser},
};

pub(crate) fn stdin_loop(
    mut os_input: Box<dyn ClientOsApi>,
    send_input_instructions: SenderWithContext<InputInstruction>,
    stdin_ansi_parser: Arc<Mutex<StdinAnsiParser>>,
    explicitly_disable_kitty_keyboard_protocol: bool,
    resize_sender: Option<std::sync::mpsc::Sender<()>>,
) {
    // On Windows, choose between two input strategies early — we need this
    // decision before the startup ANSI query below.
    //
    // 1. Native console (no TERM env var): Use crossterm's event::read() which
    //    reads INPUT_RECORDs via ReadConsoleInput. Works in cmd.exe, PowerShell,
    //    and Windows Terminal where ALT is reported as a modifier flag.
    //
    // 2. Terminal emulator (TERM is set, e.g. Alacritty): Enable
    //    ENABLE_VIRTUAL_TERMINAL_INPUT so ReadFile on stdin returns raw VT bytes,
    //    bypassing conpty's lossy VT→INPUT_RECORD translation. Then use the
    //    termwiz byte parser (same as Unix) which understands ESC-prefixed ALT.
    #[cfg(windows)]
    let use_vt_reader = std::env::var("TERM").is_ok() && enable_vt_input();

    // Send the startup host query string so the host terminal replies
    // with its live pixel dimensions, fg/bg, and sync-output support.
    // These replies will be classified by the
    // continuous parser as they arrive and routed via `InputInstruction::
    // AnsiStdinInstructions` — no deadline, no cache, no loading gate.
    {
        // On Windows native console, the crossterm event::read() loop
        // reads INPUT_RECORDs via ReadConsoleInput — not raw bytes — so
        // ANSI query responses can never be read on that path.
        #[cfg(windows)]
        let can_query_terminal = use_vt_reader;
        #[cfg(not(windows))]
        let can_query_terminal = true;

        if can_query_terminal {
            let query_string = build_startup_query_string();
            let mut stdout = os_input.get_stdout_writer();
            let _ = stdout.write_all(query_string.as_bytes());
            let _ = stdout.flush();
        }
    }

    #[cfg(windows)]
    if !use_vt_reader {
        crate::stdin_handler_windows::native_console_stdin_loop(
            send_input_instructions,
            resize_sender,
        );
        return;
    }

    // Drop the resize sender so the signal handler thread falls back to
    // polling. Only the Windows native console path (above) keeps it alive;
    // the VT reader path and Unix don't produce crossterm resize events.
    drop(resize_sender);

    // Byte reader + termwiz/kitty parser path.
    // Used on Unix always, and on Windows inside terminal emulators (Alacritty,
    // etc.) with ENABLE_VIRTUAL_TERMINAL_INPUT enabled so stdin delivers raw VT
    // byte sequences.
    let mut input_parser = InputParser::new();
    // Kitty keyboard parser is long-lived so a Kitty CSI sequence split
    // across stdin reads still resolves on a follow-up chunk instead of
    // silently degrading to a legacy CSI form (and losing modifier
    // metadata).
    let mut kitty_parser = KittyKeyboardParser::new();
    let mut current_buffer = vec![];
    let (stdin_tx, stdin_rx) = mpsc::sync_channel(32);
    let _stdin_pump = std::thread::Builder::new()
        .name("stdin_pump".to_string())
        .spawn({
            move || loop {
                match os_input.read_from_stdin() {
                    Ok(buf) => {
                        if stdin_tx.send(Ok(buf)).is_err() {
                            break; // receiver dropped
                        }
                    },
                    Err(e) => {
                        let _ = stdin_tx.send(Err(e));
                        break;
                    },
                }
            }
        });
    let mut needs_finalization = false;
    'stdin: loop {
        match if needs_finalization {
            stdin_rx.recv_timeout(Duration::from_millis(50))
        } else {
            stdin_rx
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } {
            Ok(result) => {
                match result {
                    Ok(buf) => {
                        // Strip + classify any host-reply sequences
                        // continuously. The residue is the byte stream
                        // the keyboard parser should see.
                        let parse_output = {
                            let mut p = stdin_ansi_parser.lock().unwrap();
                            p.feed(&buf)
                        };
                        if !parse_output.replies.is_empty() {
                            let _ = send_input_instructions.send(
                                InputInstruction::AnsiStdinInstructions(parse_output.replies),
                            );
                        }
                        if let Some((token, reply_bytes)) = parse_output.completed_forward {
                            let _ = send_input_instructions.send(
                                InputInstruction::ForwardedReplyFromHostComplete {
                                    token,
                                    reply_bytes,
                                },
                            );
                        }
                        for payload in parse_output.desktop_notifications {
                            let _ = send_input_instructions
                                .send(InputInstruction::DesktopNotificationResponse(payload));
                        }
                        let has_partial = parse_output.has_partial_state;
                        let residue = parse_output.residue;
                        if residue.is_empty() {
                            if has_partial || kitty_parser.has_incomplete() {
                                needs_finalization = true;
                            }
                            continue;
                        }

                        let items = if explicitly_disable_kitty_keyboard_protocol {
                            vec![KittyParseItem::Passthrough(residue)]
                        } else {
                            kitty_parser.feed_ordered(&residue)
                        };

                        for item in items {
                            match item {
                                KittyParseItem::Key(key_with_modifier, seq_bytes) => {
                                    if send_input_instructions
                                        .send(InputInstruction::KeyWithModifierEvent(
                                            key_with_modifier,
                                            seq_bytes,
                                            true,
                                        ))
                                        .is_err()
                                    {
                                        log::debug!("input receiver gone; stopping stdin handler");
                                        break 'stdin;
                                    }
                                },
                                KittyParseItem::Passthrough(bytes) => {
                                    if !forward_passthrough_bytes(
                                        &bytes,
                                        true,
                                        &mut input_parser,
                                        &mut current_buffer,
                                        &send_input_instructions,
                                    ) {
                                        log::debug!("input receiver gone; stopping stdin handler");
                                        break 'stdin;
                                    }
                                },
                            }
                        }

                        needs_finalization = has_partial
                            || kitty_parser.has_incomplete()
                            || input_parser.buffered_len() > 0
                            || !current_buffer.is_empty();
                    },
                    Err(e) => {
                        if e == STDIN_EOF {
                            log::info!("STDIN reached EOF, the host terminal is gone");
                            let _ =
                                send_input_instructions.send(InputInstruction::HostTerminalClosed);
                            break;
                        } else if e == "Session ended" {
                            log::debug!("Switched sessions, signing this thread off...");
                        } else {
                            log::error!("Failed to read from STDIN: {}", e);
                        }
                        let _ = send_input_instructions.send(InputInstruction::Exit);
                        break;
                    },
                }
            },
            Err(mpsc::RecvTimeoutError::Timeout) => {
                finalize_events(
                    &mut kitty_parser,
                    explicitly_disable_kitty_keyboard_protocol,
                    &mut input_parser,
                    &mut current_buffer,
                    &send_input_instructions,
                    &stdin_ansi_parser,
                );
                needs_finalization = false;
            },
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                log::debug!("STDIN pump disconnected");
                let _ = send_input_instructions.send(InputInstruction::Exit);
                break;
            },
        }
    }
}

/// Reconcile the raw-byte mirror buffer with `InputParser`'s still-buffered
/// unparsed tail. Bracketed paste markers (`\x1b[200~`) and parked `ESC`
/// prefixes are consumed silently by `InputParser` without emitting an event,
/// so trimming `current_buffer` from the front prevents stale marker bytes from
/// polluting subsequent keystrokes (#5446).
fn realign_current_buffer(current_buffer: &mut Vec<u8>, input_parser: &InputParser) {
    let buffered = input_parser.buffered_len();
    if current_buffer.len() > buffered {
        let stale = current_buffer.len() - buffered;
        current_buffer.drain(..stale);
    }
}

fn forward_passthrough_bytes(
    bytes: &[u8],
    maybe_more: bool,
    input_parser: &mut InputParser,
    current_buffer: &mut Vec<u8>,
    send_input_instructions: &SenderWithContext<InputInstruction>,
) -> bool {
    if !bytes.is_empty() {
        current_buffer.extend_from_slice(bytes);
    }
    let mut events: Vec<(InputEvent, usize)> = Vec::new();
    input_parser.parse_with_consumed(
        bytes,
        |input_event: InputEvent, consumed: usize| {
            events.push((input_event, consumed));
        },
        maybe_more,
    );
    for (input_event, consumed) in events {
        let take = consumed.min(current_buffer.len());
        let raw_bytes: Vec<u8> = current_buffer.drain(..take).collect();
        if send_input_instructions
            .send(InputInstruction::KeyEvent(input_event, raw_bytes))
            .is_err()
        {
            return false;
        }
    }
    realign_current_buffer(current_buffer, input_parser);
    true
}

fn finalize_events(
    kitty_parser: &mut KittyKeyboardParser,
    explicitly_disable_kitty_keyboard_protocol: bool,
    input_parser: &mut InputParser,
    current_buffer: &mut Vec<u8>,
    send_input_instructions: &SenderWithContext<InputInstruction>,
    stdin_ansi_parser: &Arc<Mutex<StdinAnsiParser>>,
) {
    // Drain any speculatively-buffered partial host-reply bytes (a lone
    // trailing ESC, or an unterminated OSC/CSI prefix whose follow-up never
    // arrived), plus any stashed incomplete Kitty prefix.
    let drained = stdin_ansi_parser.lock().unwrap().finalize();
    let mut passthrough = Vec::new();
    if !drained.is_empty() {
        if explicitly_disable_kitty_keyboard_protocol {
            passthrough.extend_from_slice(&drained);
        } else {
            for item in kitty_parser.feed_ordered(&drained) {
                match item {
                    KittyParseItem::Key(k, seq) => {
                        if send_input_instructions
                            .send(InputInstruction::KeyWithModifierEvent(k, seq, true))
                            .is_err()
                        {
                            return;
                        }
                    },
                    KittyParseItem::Passthrough(bytes) => passthrough.extend_from_slice(&bytes),
                }
            }
        }
    }
    let kitty_tail = kitty_parser.flush_incomplete();
    if !kitty_tail.is_empty() {
        passthrough.extend_from_slice(&kitty_tail);
    }
    let _ = forward_passthrough_bytes(
        &passthrough,
        false,
        input_parser,
        current_buffer,
        send_input_instructions,
    );
}

/// Build the fire-and-forget host-query batch sent at client startup.
/// The host's replies refine `Screen`'s cached state asynchronously as
/// they arrive; the UI does not block on them.
fn build_startup_query_string() -> String {
    // <ESC>[14t => get text area size in pixels,
    // <ESC>[16t => get character cell size in pixels
    // <ESC>]11;?<ESC>\ => get background color
    // <ESC>]10;?<ESC>\ => get foreground color
    // <ESC>[?2026$p => get synchronised output mode
    String::from("\u{1b}[14t\u{1b}[16t\u{1b}]11;?\u{1b}\u{5c}\u{1b}]10;?\u{1b}\u{5c}\u{1b}[?2026$p")
}

#[cfg(test)]
mod tests {
    use super::{
        InputEvent, InputInstruction, InputParser, KittyKeyboardParser, KittyParseItem,
        build_startup_query_string, forward_passthrough_bytes, realign_current_buffer,
    };
    use zellij_utils::channels::SenderWithContext;

    #[test]
    fn startup_host_query_does_not_sweep_palette_registers() {
        let query = build_startup_query_string();

        assert!(
            !query.contains("\u{1b}]4;"),
            "startup query must not ask the host for all OSC 4 palette registers"
        );
    }

    #[test]
    fn realign_after_lone_paste_start_empties_the_buffer() {
        let mut parser = InputParser::new();
        parser.parse_with_consumed(b"\x1b[200~", |_, _| {}, true);
        let mut current_buffer = b"\x1b[200~".to_vec();
        realign_current_buffer(&mut current_buffer, &parser);
        assert!(current_buffer.is_empty());
    }

    #[test]
    fn realign_drops_stale_bytes_from_front_and_keeps_pending_tail() {
        let mut parser = InputParser::new();
        parser.parse_with_consumed(b"\x1b[200~hel", |_, _| {}, true);
        let mut current_buffer = b"\x1b[200~hel".to_vec();
        realign_current_buffer(&mut current_buffer, &parser);
        assert_eq!(current_buffer, b"hel");
    }

    #[test]
    fn coalesced_sgr_mouse_and_polish_typing_preserve_every_keystroke_raw_bytes() {
        let (tx, rx) = zellij_utils::channels::bounded(64);
        let sender = SenderWithContext::new(tx);
        let mut kitty = KittyKeyboardParser::new();
        let mut input_parser = InputParser::new();
        let mut current_buffer = Vec::new();

        // Simulate SGR mouse move split across two reads while typing "dokładnie"
        let chunk1 = b"\x1b[<35;120";
        let chunk2 = ";45Mdokładnie".as_bytes();
        for chunk in [chunk1.as_slice(), chunk2] {
            for item in kitty.feed_ordered(chunk) {
                match item {
                    KittyParseItem::Key(k, seq) => {
                        sender
                            .send(InputInstruction::KeyWithModifierEvent(k, seq, true))
                            .unwrap();
                    },
                    KittyParseItem::Passthrough(bytes) => {
                        assert!(forward_passthrough_bytes(
                            &bytes,
                            true,
                            &mut input_parser,
                            &mut current_buffer,
                            &sender,
                        ));
                    },
                }
            }
        }

        let mut key_bytes = Vec::new();
        let mut saw_mouse = false;
        while let Ok((inst, _ctx)) = rx.try_recv() {
            if let InputInstruction::KeyEvent(ev, raw) = inst {
                match ev {
                    InputEvent::Mouse(_) => saw_mouse = true,
                    InputEvent::Key(_) => {
                        assert!(
                            !raw.is_empty(),
                            "every key event must retain its own raw bytes"
                        );
                        key_bytes.extend_from_slice(&raw);
                    },
                    _ => {},
                }
            }
        }
        assert!(saw_mouse, "expected SGR mouse event");
        assert_eq!(std::str::from_utf8(&key_bytes).unwrap(), "dokładnie");
    }

    #[test]
    fn split_kitty_key_never_poisons_subsequent_plain_typing_or_paste() {
        let mut kitty = KittyKeyboardParser::new();
        let mut input_parser = InputParser::new();
        let mut current_buffer = Vec::new();
        let (tx, rx) = zellij_utils::channels::bounded(64);
        let sender = SenderWithContext::new(tx);

        // Chunk 1: half of Kitty Cmd+Left (`\x1b[1;9`)
        assert!(kitty.feed_ordered(b"\x1b[1;9").is_empty());
        assert_eq!(input_parser.buffered_len(), 0);

        // Chunk 2: rest of Cmd+Left (`D`) + bracketed paste `/Users/polyversai` + typing `x`
        let chunk2 = b"D\x1b[200~/Users/polyversai\x1b[201~x";
        for item in kitty.feed_ordered(chunk2) {
            match item {
                KittyParseItem::Key(k, seq) => {
                    sender
                        .send(InputInstruction::KeyWithModifierEvent(k, seq, true))
                        .unwrap();
                },
                KittyParseItem::Passthrough(bytes) => {
                    assert!(forward_passthrough_bytes(
                        &bytes,
                        true,
                        &mut input_parser,
                        &mut current_buffer,
                        &sender,
                    ));
                },
            }
        }

        let mut items = Vec::new();
        while let Ok((inst, _ctx)) = rx.try_recv() {
            items.push(inst);
        }
        assert_eq!(
            items.len(),
            3,
            "expected Kitty key + Paste + Key('x'), got {:?}",
            items
        );
        assert!(matches!(
            items[0],
            InputInstruction::KeyWithModifierEvent(_, _, true)
        ));
        assert!(
            matches!(items[1], InputInstruction::KeyEvent(InputEvent::Paste(ref s), _) if s == "/Users/polyversai")
        );
        assert!(
            matches!(&items[2], InputInstruction::KeyEvent(InputEvent::Key(_), raw) if raw == b"x")
        );
    }
}
