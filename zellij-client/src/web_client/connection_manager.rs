use crate::os_input_output::ClientOsApi;
use crate::web_client::control_message::WebServerToWebClientControlMessage;
use crate::web_client::types::{
    CLOSE_CODE_KICKED_BY_HOST, CLOSE_CODE_WEB_CLIENTS_FORBIDDEN, ClientChannels,
    ClientConnectionBus, ConnectionTable, MAX_RECENT_PERMANENT_CLOSES,
};
use axum::extract::ws::{CloseFrame, Message};
use std::sync::{
    Arc,
    atomic::{AtomicU16, Ordering},
};
use tokio::sync::mpsc::UnboundedSender;
use tokio_util::sync::CancellationToken;

impl ConnectionTable {
    pub fn add_new_client(
        &mut self,
        client_id: String,
        client_os_api: Box<dyn ClientOsApi>,
        is_read_only: bool,
        session_token_hash: String,
    ) {
        self.client_id_to_channels
            .insert(client_id.clone(), ClientChannels::new(client_os_api));
        self.client_read_only_status
            .insert(client_id.clone(), is_read_only);
        self.client_session_token_hash
            .insert(client_id, session_token_hash);
    }

    pub fn verify_client_ownership(&self, client_id: &str, session_token_hash: &str) -> bool {
        self.client_session_token_hash
            .get(client_id)
            .map(|hash| hash == session_token_hash)
            .unwrap_or(false)
    }

    pub fn is_client_read_only(&self, client_id: &str) -> bool {
        self.client_read_only_status
            .get(client_id)
            .copied()
            .unwrap_or(false)
    }

    pub fn add_client_control_tx(
        &mut self,
        client_id: &str,
        control_channel_tx: UnboundedSender<Message>,
    ) {
        if let Some(c) = self.client_id_to_channels.get_mut(client_id) {
            c.add_control_tx(control_channel_tx)
        }
    }

    pub fn add_client_terminal_tx(
        &mut self,
        client_id: &str,
        terminal_channel_tx: UnboundedSender<String>,
    ) {
        if let Some(c) = self.client_id_to_channels.get_mut(client_id) {
            c.add_terminal_tx(terminal_channel_tx)
        }
    }

    pub fn add_client_terminal_channel_cancellation_token(
        &mut self,
        client_id: &str,
        terminal_channel_cancellation_token: CancellationToken,
    ) {
        if let Some(c) = self.client_id_to_channels.get_mut(client_id) {
            c.add_terminal_channel_cancellation_token(terminal_channel_cancellation_token)
        }
    }

    pub fn get_client_os_api(&self, client_id: &str) -> Option<&dyn ClientOsApi> {
        self.client_id_to_channels
            .get(client_id)
            .map(|c| c.os_api.as_ref())
    }

    pub fn get_client_terminal_tx(&self, client_id: &str) -> Option<UnboundedSender<String>> {
        self.client_id_to_channels
            .get(client_id)
            .and_then(|c| c.terminal_channel_tx.clone())
    }

    pub fn get_client_control_tx(&self, client_id: &str) -> Option<UnboundedSender<Message>> {
        self.client_id_to_channels
            .get(client_id)
            .and_then(|c| c.control_channel_tx.clone())
    }

    pub fn remove_client(&mut self, client_id: &str) {
        let client_channels = self.client_id_to_channels.remove(client_id);
        let token_hash = self.client_session_token_hash.remove(client_id);
        self.client_read_only_status.remove(client_id);
        if let Some(mut client_channels) = client_channels {
            let code = client_channels.close_code.load(Ordering::Acquire);
            if matches!(
                code,
                CLOSE_CODE_KICKED_BY_HOST | CLOSE_CODE_WEB_CLIENTS_FORBIDDEN
            ) && let Some(token_hash) = token_hash
            {
                self.recent_permanent_closes
                    .retain(|(id, _, _)| id != client_id);
                while self.recent_permanent_closes.len() >= MAX_RECENT_PERMANENT_CLOSES {
                    self.recent_permanent_closes.pop_front();
                }
                self.recent_permanent_closes
                    .push_back((client_id.to_owned(), token_hash, code));
            }
            client_channels.cleanup();
        }
    }

    pub fn recent_permanent_close_code(
        &self,
        client_id: &str,
        session_token_hash: &str,
    ) -> Option<u16> {
        self.recent_permanent_closes
            .iter()
            .rev()
            .find(|(id, hash, _)| id == client_id && hash == session_token_hash)
            .map(|(_, _, code)| *code)
    }

    pub fn get_close_code(&self, client_id: &str) -> Option<Arc<AtomicU16>> {
        self.client_id_to_channels
            .get(client_id)
            .map(|c| c.close_code.clone())
    }
}

impl ClientConnectionBus {
    pub fn send_stdout(&mut self, stdout: String) {
        match self.stdout_channel_tx.as_ref() {
            Some(stdout_channel_tx) => {
                let _ = stdout_channel_tx.send(stdout);
            },
            None => {
                self.get_stdout_channel_tx();
                if let Some(stdout_channel_tx) = self.stdout_channel_tx.as_ref() {
                    let _ = stdout_channel_tx.send(stdout);
                } else {
                    log::error!("Failed to send STDOUT message to client");
                }
            },
        }
    }

    pub fn send_control(&mut self, message: WebServerToWebClientControlMessage) {
        let message = Message::Text(serde_json::to_string(&message).unwrap().into());
        if let Some(tx) = &self.control_channel_tx {
            let _ = tx.send(message);
            return;
        }

        let mut table = self.connection_table.lock().unwrap();
        if let Some(client) = table.client_id_to_channels.get_mut(&self.web_client_id) {
            client.send_or_buffer_control(message);
            self.control_channel_tx = client.control_channel_tx.clone();
        } else {
            log::error!("Failed to send control message to client");
        }
    }

    pub fn close_connection(&mut self) {
        let mut table = self.connection_table.lock().unwrap();
        let code = table
            .get_close_code(&self.web_client_id)
            .map_or(axum::extract::ws::close_code::NORMAL, |code| {
                code.load(Ordering::Acquire)
            });
        if let Some(tx) = self
            .control_channel_tx
            .clone()
            .or_else(|| table.get_client_control_tx(&self.web_client_id))
        {
            let _ = tx.send(Message::Close(Some(CloseFrame {
                code,
                reason: "Connection closed".into(),
            })));
        }
        table.remove_client(&self.web_client_id);
    }

    pub fn close_connection_kicked(&mut self) {
        self.close_with_code(CLOSE_CODE_KICKED_BY_HOST);
    }

    pub fn close_connection_forbidden(&mut self) {
        self.close_with_code(CLOSE_CODE_WEB_CLIENTS_FORBIDDEN);
    }

    fn close_with_code(&mut self, code: u16) {
        if let Some(close_code) = self
            .connection_table
            .lock()
            .unwrap()
            .get_close_code(&self.web_client_id)
        {
            close_code.store(code, Ordering::Release);
        }
        self.close_connection();
    }

    fn get_stdout_channel_tx(&mut self) {
        if let Some(stdout_channel_tx) = self
            .connection_table
            .lock()
            .unwrap()
            .get_client_terminal_tx(&self.web_client_id)
        {
            self.stdout_channel_tx = Some(stdout_channel_tx);
        }
    }
}
