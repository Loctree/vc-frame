use crate::web_client::authentication::SessionTokenHash;
use crate::web_client::control_message::{
    SetConfigPayload, TerminalMetricsPayload, WebClientToWebServerControlMessage,
    WebClientToWebServerControlMessagePayload, WebServerToWebClientControlMessage,
};
use crate::web_client::message_handlers::{
    StdinSession, parse_stdin, render_to_client, send_control_messages_to_client,
};
use crate::web_client::server_listener::zellij_server_listener;
use crate::web_client::types::{AppState, TerminalParams};

use axum::{
    extract::{
        Path as AxumPath, Query, State,
        ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade, close_code},
    },
    response::IntoResponse,
};
use futures::StreamExt;
use std::time::Duration;
use tokio::time::{Instant, Interval, MissedTickBehavior};
use tokio_util::sync::CancellationToken;
use zellij_utils::{
    input::mouse::MouseEvent,
    ipc::{ClientToServerMsg, PixelDimensions},
    pane_size::SizeInPixels,
};

const PING_INTERVAL: Duration = Duration::from_secs(30);
const PONG_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeartbeatTick {
    SendPing,
    TimedOut,
}

struct Heartbeat {
    interval: Interval,
    last_pong: Instant,
    pong_timeout: Duration,
}

impl Heartbeat {
    fn new(ping_interval: Duration, pong_timeout: Duration) -> Self {
        let now = Instant::now();
        let mut interval = tokio::time::interval_at(now + ping_interval, ping_interval);
        interval.set_missed_tick_behavior(MissedTickBehavior::Delay);
        Heartbeat {
            interval,
            last_pong: now,
            pong_timeout,
        }
    }

    async fn tick(&mut self) -> HeartbeatTick {
        self.interval.tick().await;
        if self.last_pong.elapsed() > self.pong_timeout {
            HeartbeatTick::TimedOut
        } else {
            HeartbeatTick::SendPing
        }
    }

    fn pong_received(&mut self) {
        self.last_pong = Instant::now();
    }
}

enum TerminalSocketEvent {
    Frame(Message),
    Closed,
    FinalizeIdle,
    Heartbeat(HeartbeatTick),
}

pub async fn ws_handler_control(
    ws: WebSocketUpgrade,
    _path: Option<AxumPath<String>>,
    State(state): State<AppState>,
    axum::Extension(session_token_hash): axum::Extension<SessionTokenHash>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| handle_ws_control(socket, state, session_token_hash))
}

pub async fn ws_handler_terminal(
    ws: WebSocketUpgrade,
    session_name: Option<AxumPath<String>>,
    Query(params): Query<TerminalParams>,
    State(state): State<AppState>,
    axum::Extension(session_token_hash): axum::Extension<SessionTokenHash>,
) -> impl IntoResponse {
    ws.on_upgrade(move |socket| {
        handle_ws_terminal(socket, session_name, params, state, session_token_hash)
    })
}

async fn handle_ws_control(
    socket: WebSocket,
    state: AppState,
    session_token_hash: SessionTokenHash,
) {
    let payload = SetConfigPayload::from(&*state.config.lock().unwrap());
    let set_config_msg = WebServerToWebClientControlMessage::SetConfig(Box::new(payload));

    let (control_socket_tx, mut control_socket_rx) = socket.split();

    let (control_channel_tx, control_channel_rx) = tokio::sync::mpsc::unbounded_channel();
    send_control_messages_to_client(control_channel_rx, control_socket_tx);
    let heartbeat_tx = control_channel_tx.clone();
    let mut heartbeat = Heartbeat::new(PING_INTERVAL, PONG_TIMEOUT);

    let _ = control_channel_tx.send(Message::Text(
        serde_json::to_string(&set_config_msg).unwrap().into(),
    ));

    let send_message_to_server = |deserialized_msg: WebClientToWebServerControlMessage| {
        let Some(client_connection) = state
            .connection_table
            .lock()
            .unwrap()
            .get_client_os_api(&deserialized_msg.web_client_id)
            .map(|api| api.box_clone())
        else {
            log::error!("Unknown web_client_id: {}", deserialized_msg.web_client_id);
            return;
        };
        let client_msg = match deserialized_msg.payload {
            WebClientToWebServerControlMessagePayload::TerminalResize(size) => {
                ClientToServerMsg::TerminalResize { new_size: size }
            },
            WebClientToWebServerControlMessagePayload::TerminalMetrics(metrics) => {
                terminal_metrics_to_ipc(metrics)
            },
        };

        client_connection.send_to_server(client_msg);
    };

    let mut set_client_control_channel = false;

    loop {
        let msg = tokio::select! {
            msg = control_socket_rx.next() => match msg {
                Some(Ok(msg)) => msg,
                _ => break,
            },
            tick = heartbeat.tick() => {
                match tick {
                    HeartbeatTick::SendPing => {
                        let _ = heartbeat_tx.send(Message::Ping(Default::default()));
                    },
                    HeartbeatTick::TimedOut => {
                        log::warn!("Control WebSocket timed out (no Pong received within 45s)");
                        let _ = heartbeat_tx.send(Message::Close(Some(CloseFrame {
                            code: close_code::NORMAL,
                            reason: "Connection timed out".into(),
                        })));
                        break;
                    },
                }
                continue;
            },
        };
        match msg {
            Message::Text(msg) => {
                let deserialized_msg: Result<WebClientToWebServerControlMessage, _> =
                    serde_json::from_str(&msg);
                match deserialized_msg {
                    Ok(deserialized_msg) => {
                        {
                            // Keep registration atomic with ownership verification and removal.
                            let mut table = state.connection_table.lock().unwrap();
                            let id = &deserialized_msg.web_client_id;
                            if !table.verify_client_ownership(id, &session_token_hash.0) {
                                if let Some(code) =
                                    table.recent_permanent_close_code(id, &session_token_hash.0)
                                {
                                    let _ =
                                        control_channel_tx.send(Message::Close(Some(CloseFrame {
                                            code,
                                            reason: "Connection closed".into(),
                                        })));
                                    return;
                                }
                                log::error!(
                                    "Client attempted to use web_client_id {} that does not belong to their session",
                                    id
                                );
                                return;
                            }
                            if !set_client_control_channel {
                                table.add_client_control_tx(id, control_channel_tx.clone());
                                set_client_control_channel = true;
                            }
                        }
                        send_message_to_server(deserialized_msg);
                    },
                    Err(e) => {
                        log::error!("Failed to deserialize client msg: {:?}", e);
                    },
                }
            },
            Message::Pong(_) => {
                heartbeat.pong_received();
            },
            Message::Close(_) => {
                return;
            },
            _ => {
                log::error!("Unsupported messagetype : {:?}", msg);
            },
        }
    }
}

async fn handle_ws_terminal(
    socket: WebSocket,
    session_name: Option<AxumPath<String>>,
    params: TerminalParams,
    state: AppState,
    session_token_hash: SessionTokenHash,
) {
    let web_client_id = params.web_client_id;

    // Verify the session token owns this web_client_id
    if !state
        .connection_table
        .lock()
        .unwrap()
        .verify_client_ownership(&web_client_id, &session_token_hash.0)
    {
        log::error!(
            "Terminal WebSocket: client does not own web_client_id {}",
            web_client_id
        );
        return;
    }

    let Some(os_input) = state
        .connection_table
        .lock()
        .unwrap()
        .get_client_os_api(&web_client_id)
        .map(|api| api.box_clone())
    else {
        log::error!("Unknown web_client_id: {}", web_client_id);
        return;
    };

    let (client_terminal_channel_tx, mut client_terminal_channel_rx) = socket.split();
    let (stdout_channel_tx, stdout_channel_rx) = tokio::sync::mpsc::unbounded_channel();
    let (terminal_frame_tx, terminal_frame_rx) = tokio::sync::mpsc::unbounded_channel();
    // Register cancellation before the listener can reject and remove this client.
    let cancellation_token = CancellationToken::new();
    let close_code = {
        let mut table = state.connection_table.lock().unwrap();
        let Some(close_code) = table.get_close_code(&web_client_id) else {
            return;
        };
        table.add_client_terminal_tx(&web_client_id, stdout_channel_tx);
        table.add_client_terminal_channel_cancellation_token(
            &web_client_id,
            cancellation_token.clone(),
        );
        close_code
    };
    render_to_client(
        stdout_channel_rx,
        terminal_frame_rx,
        client_terminal_channel_tx,
        cancellation_token,
        close_code,
    );

    let (attachment_complete_tx, attachment_complete_rx) = tokio::sync::oneshot::channel();

    use crate::web_client::server_listener::ServerListenerOptions;
    zellij_server_listener(ServerListenerOptions {
        os_input: os_input.box_clone(),
        connection_table: state.connection_table.clone(),
        session_name: session_name.map(|p| p.0),
        expected_session_incarnation: params.expected_session_incarnation,
        config: state.config.lock().unwrap().clone(),
        config_options: state.config_options.clone(),
        config_file_path: state.config_file_path.clone(),
        web_client_id: web_client_id.clone(),
        session_manager: state.session_manager.clone(),
        attachment_complete_tx: Some(attachment_complete_tx),
    });

    let explicitly_disable_kitty_keyboard_protocol = state
        .config
        .lock()
        .unwrap()
        .options
        .support_kitty_keyboard_protocol
        .map(|e| !e)
        .unwrap_or(false);

    let _ = attachment_complete_rx.await;

    let mut mouse_old_event = MouseEvent::new();
    // Per-connection parser state. Hoisted so a CSI / Kitty sequence
    // split across two WebSocket frames resolves on the second frame.
    let mut stdin_session = StdinSession::new(explicitly_disable_kitty_keyboard_protocol);
    let finalize_idle = std::time::Duration::from_millis(50);
    let mut heartbeat = Heartbeat::new(PING_INTERVAL, PONG_TIMEOUT);
    loop {
        let event = tokio::select! {
            msg = client_terminal_channel_rx.next() => match msg {
                Some(Ok(m)) => TerminalSocketEvent::Frame(m),
                _ => TerminalSocketEvent::Closed,
            },
            _ = tokio::time::sleep(finalize_idle), if stdin_session.pending_finalize() => {
                TerminalSocketEvent::FinalizeIdle
            },
            tick = heartbeat.tick() => TerminalSocketEvent::Heartbeat(tick),
        };
        let msg = match event {
            TerminalSocketEvent::Frame(m) => m,
            TerminalSocketEvent::Closed => break,
            TerminalSocketEvent::Heartbeat(HeartbeatTick::SendPing) => {
                let _ = terminal_frame_tx.send(Message::Ping(Default::default()));
                continue;
            },
            TerminalSocketEvent::Heartbeat(HeartbeatTick::TimedOut) => {
                log::warn!(
                    "Terminal WebSocket for web_client_id {} timed out (no Pong received)",
                    web_client_id
                );
                state
                    .connection_table
                    .lock()
                    .unwrap()
                    .remove_client(&web_client_id);
                break;
            },
            TerminalSocketEvent::FinalizeIdle => {
                match state
                    .connection_table
                    .lock()
                    .unwrap()
                    .get_client_os_api(&web_client_id)
                    .map(|api| api.box_clone())
                {
                    Some(client_connection) => {
                        stdin_session.finalize(&*client_connection, &mut mouse_old_event);
                    },
                    _ => {
                        stdin_session.clear_pending_finalize();
                    },
                }
                continue;
            },
        };
        match msg {
            Message::Binary(buf) => {
                let Some(client_connection) = state
                    .connection_table
                    .lock()
                    .unwrap()
                    .get_client_os_api(&web_client_id)
                    .map(|api| api.box_clone())
                else {
                    log::error!("Unknown web_client_id: {}", web_client_id);
                    continue;
                };
                parse_stdin(
                    &buf,
                    client_connection.box_clone(),
                    &mut mouse_old_event,
                    &mut stdin_session,
                );
            },
            Message::Text(msg) => {
                let Some(client_connection) = state
                    .connection_table
                    .lock()
                    .unwrap()
                    .get_client_os_api(&web_client_id)
                    .map(|api| api.box_clone())
                else {
                    log::error!("Unknown web_client_id: {}", web_client_id);
                    continue;
                };
                parse_stdin(
                    msg.as_bytes(),
                    client_connection.box_clone(),
                    &mut mouse_old_event,
                    &mut stdin_session,
                );
            },
            Message::Pong(_) => {
                heartbeat.pong_received();
            },
            Message::Close(_) => {
                state
                    .connection_table
                    .lock()
                    .unwrap()
                    .remove_client(&web_client_id);
                break;
            },
            // TODO: support Message::Binary
            _ => {
                log::error!("Unsupported websocket msg type");
            },
        }
    }
    os_input.send_to_server(ClientToServerMsg::ClientExited);
}

fn terminal_metrics_to_ipc(metrics: TerminalMetricsPayload) -> ClientToServerMsg {
    ClientToServerMsg::TerminalPixelDimensions {
        pixel_dimensions: PixelDimensions {
            text_area_size: Some(SizeInPixels {
                width: metrics.text_area_pixel_width,
                height: metrics.text_area_pixel_height,
            }),
            character_cell_size: Some(SizeInPixels {
                width: metrics.cell_pixel_width,
                height: metrics.cell_pixel_height,
            }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_metrics_to_ipc_preserves_all_dimensions() {
        let metrics = TerminalMetricsPayload {
            cell_pixel_width: 9,
            cell_pixel_height: 18,
            text_area_pixel_width: 80 * 9,
            text_area_pixel_height: 24 * 18,
        };
        let msg = terminal_metrics_to_ipc(metrics);
        match msg {
            ClientToServerMsg::TerminalPixelDimensions { pixel_dimensions } => {
                let cell = pixel_dimensions
                    .character_cell_size
                    .expect("cell size missing");
                let area = pixel_dimensions
                    .text_area_size
                    .expect("text area size missing");
                assert_eq!(cell.width, 9);
                assert_eq!(cell.height, 18);
                assert_eq!(area.width, 720);
                assert_eq!(area.height, 432);
            },
            other => panic!("expected TerminalPixelDimensions, got {:?}", other),
        }
    }

    #[test]
    fn terminal_metrics_round_trips_through_json_payload() {
        // The browser sends this message as JSON over the control
        // socket. Verify that the on-wire shape deserializes into the
        // variant we route into terminal_metrics_to_ipc.
        let raw = serde_json::json!({
            "web_client_id": "abc",
            "payload": {
                "type": "TerminalMetrics",
                "cell_pixel_width": 7,
                "cell_pixel_height": 14,
                "text_area_pixel_width": 560,
                "text_area_pixel_height": 336,
            }
        });
        let parsed: WebClientToWebServerControlMessage =
            serde_json::from_value(raw).expect("parse");
        let metrics = match parsed.payload {
            WebClientToWebServerControlMessagePayload::TerminalMetrics(m) => m,
            other => panic!("expected TerminalMetrics, got {:?}", other),
        };
        assert_eq!(metrics.cell_pixel_width, 7);
        assert_eq!(metrics.cell_pixel_height, 14);
        assert_eq!(metrics.text_area_pixel_width, 560);
        assert_eq!(metrics.text_area_pixel_height, 336);
    }

    #[test]
    fn terminal_resize_still_deserializes_after_adding_variant() {
        // Regression guard for the new enum variant: the existing
        // TerminalResize wire shape must continue to parse unchanged
        // (no `type` rename, no required-field changes).
        let raw = serde_json::json!({
            "web_client_id": "abc",
            "payload": {
                "type": "TerminalResize",
                "rows": 24,
                "cols": 80,
            }
        });
        let parsed: WebClientToWebServerControlMessage =
            serde_json::from_value(raw).expect("parse");
        match parsed.payload {
            WebClientToWebServerControlMessagePayload::TerminalResize(size) => {
                assert_eq!(size.rows, 24);
                assert_eq!(size.cols, 80);
            },
            other => panic!("expected TerminalResize, got {:?}", other),
        }
    }

    #[tokio::test(start_paused = true)]
    async fn heartbeat_sends_pings_until_pong_timeout() {
        let mut heartbeat = Heartbeat::new(PING_INTERVAL, PONG_TIMEOUT);
        assert_eq!(heartbeat.tick().await, HeartbeatTick::SendPing);
        assert_eq!(heartbeat.tick().await, HeartbeatTick::TimedOut);

        let mut heartbeat = Heartbeat::new(PING_INTERVAL, PONG_TIMEOUT);
        assert_eq!(heartbeat.tick().await, HeartbeatTick::SendPing);
        heartbeat.pong_received();
        assert_eq!(heartbeat.tick().await, HeartbeatTick::SendPing);
        assert_eq!(heartbeat.tick().await, HeartbeatTick::TimedOut);
    }
}
