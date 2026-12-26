use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use russh::client;
use russh::keys::{load_secret_key, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{ChannelMsg, Disconnect};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use russh_sftp::client::SftpSession;
use crate::events::EventSink;
use tokio::sync::{mpsc, RwLock};
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::error::{AppError, AuthFailure};
use crate::models::{
    AuthType, ConnectRequest, ExecOutputEvent, ExecResult, ForwardKind, PortForwardInfo,
    SessionInfo, StartForwardRequest, TerminalCloseReason, TerminalEvent, TransferProgress,
    LOCAL_PROFILE_ID,
};
use crate::ssh::host_key;
use crate::ssh::local;
use crate::ssh::sftp::{SftpDirListing, SftpHandle};
use crate::storage::Storage;

type RemoteTargets = Arc<RwLock<HashMap<u32, (String, u16)>>>;

const PTY_COALESCE_BYTES: usize = 64 * 1024;
const PTY_COALESCE_WINDOW: Duration = Duration::from_millis(4);
const TERMINAL_TYPE: &str = "xterm-256color";
/// Upper bound for the TCP connection and key exchange. The OS would otherwise
/// keep retrying an unreachable route for over a minute.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// Upper bound for authentication and the initial channel setup.
const SESSION_SETUP_TIMEOUT: Duration = Duration::from_secs(30);
/// How long to wait for the server when abandoning a half-configured connection,
/// so a dead peer cannot stall the error path.
const TEARDOWN_TIMEOUT: Duration = Duration::from_secs(3);
/// Upper bound for a single non-interactive command executed on behalf of the AI
/// assistant, so a hung command cannot pin the request forever.
pub(crate) const EXEC_TIMEOUT: Duration = Duration::from_secs(60);
/// Output cap per exec stream; the model sees a truncation marker beyond this.
pub(crate) const MAX_EXEC_OUTPUT: usize = 128 * 1024;

pub enum ShellCmd {
    Input(Vec<u8>),
    Resize { cols: u32, rows: u32 },
    Close,
}

struct ClientHandler {
    storage: Arc<Storage>,
    host: String,
    port: u16,
    trusted_fingerprint: Option<String>,
    replace_host_key: bool,
    host_key_error: Arc<Mutex<Option<AppError>>>,
    remote_targets: RemoteTargets,
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    fn check_server_key(
        &mut self,
        server_public_key: &PublicKeyOrCertificate,
    ) -> impl Future<Output = Result<bool, Self::Error>> + Send {
        let (key_type, fingerprint) = host_key::extract_key_info(server_public_key);
        let result = host_key::verify_host_key(
            &self.storage,
            &self.host,
            self.port,
            &key_type,
            &fingerprint,
            self.trusted_fingerprint.as_deref(),
            self.replace_host_key,
        );
        let err_slot = self.host_key_error.clone();
        async move {
            match result {
                Ok(()) => Ok(true),
                Err(app_err) => {
                    *err_slot.lock().unwrap() = Some(app_err);
                    Ok(false)
                }
            }
        }
    }

    fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<client::Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        let targets = self.remote_targets.clone();
        async move {
            let target = targets.read().await.get(&connected_port).cloned();
            let Some((host, port)) = target else {
                reply
                    .reject(russh::ChannelOpenFailure::ConnectFailed)
                    .await;
                return Ok(());
            };
            match TcpStream::connect((host.as_str(), port)).await {
                Ok(stream) => {
                    reply.accept().await;
                    tokio::spawn(async move {
                        bridge_channel(channel, stream, CancellationToken::new()).await;
                    });
                }
                Err(_) => {
                    reply
                        .reject(russh::ChannelOpenFailure::ConnectFailed)
                        .await;
                }
            }
            Ok(())
        }
    }
}

struct ForwardRule {
    info: PortForwardInfo,
    cancel: CancellationToken,
    session: Arc<ActiveSession>,
}

enum SessionBackend {
    Ssh {
        ssh_handle: russh::client::Handle<ClientHandler>,
        /// Separate connection used only for AI commands, when configured.
        ai_handle: Option<russh::client::Handle<ClientHandler>>,
        /// True when the profile asked for a dedicated AI account, even if the
        /// second connection failed. Prevents accidentally falling back to the
        /// human account.
        ai_separate: bool,
        #[allow(dead_code)]
        ai_username: Option<String>,
        ai_error: Option<String>,
        /// `None` when the server does not provide the SFTP subsystem.
        sftp: Option<Arc<SftpHandle>>,
        remote_targets: RemoteTargets,
    },
    Local {
        home_dir: String,
    },
}

pub(crate) struct ActiveSession {
    backend: SessionBackend,
    pub terminals: RwLock<HashMap<String, mpsc::Sender<ShellCmd>>>,
    pub transfer_ids: Arc<RwLock<HashSet<String>>>,
}

/// Everything `connect` needs from a freshly established SSH connection.
struct SessionResources {
    terminal_id: String,
    shell_tx: mpsc::Sender<ShellCmd>,
    sftp: Option<Arc<SftpHandle>>,
    home_dir: String,
}

pub struct SessionManager {
    sessions: RwLock<HashMap<String, Arc<ActiveSession>>>,
    transfers: RwLock<HashMap<String, CancellationToken>>,
    forwards: RwLock<HashMap<String, ForwardRule>>,
}

impl SessionManager {
    pub fn new() -> Self {
        Self {
            sessions: RwLock::new(HashMap::new()),
            transfers: RwLock::new(HashMap::new()),
            forwards: RwLock::new(HashMap::new()),
        }
    }

    pub async fn connect(
        &self,
        storage: Arc<Storage>,
        req: ConnectRequest,
        on_terminal_event: EventSink<TerminalEvent>,
    ) -> Result<SessionInfo, AppError> {
        if req.profile_id.as_deref() == Some(LOCAL_PROFILE_ID) {
            return self.connect_local(&req, on_terminal_event).await;
        }

        let host = req.host.trim().to_string();
        if host.is_empty() {
            return Err(AppError::InvalidInput("Host cannot be empty".to_string()));
        }
        if req.username.trim().is_empty() {
            return Err(AppError::InvalidInput(
                "Username cannot be empty".to_string(),
            ));
        }

        let config = connection_config();

        let host_key_error = Arc::new(Mutex::new(None));
        let remote_targets: RemoteTargets = Arc::new(RwLock::new(HashMap::new()));
        let handler = ClientHandler {
            storage: storage.clone(),
            host: host.clone(),
            port: req.port,
            trusted_fingerprint: req.trusted_fingerprint.clone(),
            replace_host_key: req.replace_host_key,
            host_key_error: host_key_error.clone(),
            remote_targets: remote_targets.clone(),
        };

        let connected = tokio::time::timeout(
            CONNECT_TIMEOUT,
            client::connect(Arc::new(config), (host.as_str(), req.port), handler),
        )
        .await;
        let mut handle = match connected {
            Ok(result) => result.map_err(|err| {
                if let Some(hk_err) = host_key_error.lock().unwrap().take() {
                    hk_err
                } else {
                    AppError::Ssh(err.to_string())
                }
            })?,
            Err(_) => {
                return Err(AppError::ConnectTimeout {
                    host,
                    port: req.port,
                    seconds: CONNECT_TIMEOUT.as_secs(),
                })
            }
        };

        let setup = tokio::time::timeout(
            SESSION_SETUP_TIMEOUT,
            open_session_resources(&mut handle, &req, &storage, on_terminal_event),
        )
        .await;
        let setup = match setup {
            Ok(setup) => setup,
            // Setup did not finish in time; the future's state was dropped with it
            Err(_) => Err(AppError::ConnectTimeout {
                host: host.clone(),
                port: req.port,
                seconds: SESSION_SETUP_TIMEOUT.as_secs(),
            }),
        };
        let resources = match setup {
            Ok(resources) => resources,
            Err(err) => {
                // Close the half-configured connection; bound it so a dead
                // peer cannot stall the error path.
                let _ = tokio::time::timeout(
                    TEARDOWN_TIMEOUT,
                    handle.disconnect(Disconnect::ByApplication, "", ""),
                )
                .await;
                return Err(err);
            }
        };

        let sftp_available = resources.sftp.is_some();
        let session_id = Uuid::new_v4().to_string();

        let ai_requested = !req.ai_share_account && !req.ai_username.trim().is_empty();
        let ai_account = if ai_requested {
            Some(req.ai_username.trim().to_string())
        } else {
            None
        };
        let mut ai_handle = None;
        let mut ai_error = None;
        let mut ai_warning = None;
        if ai_requested {
            match connect_ai_account(&storage, &req, &host, req.port).await {
                Ok(handle) => ai_handle = Some(handle),
                Err(err) => {
                    let message = format!(
                        "AI account {} could not connect: {err}",
                        req.ai_username.trim()
                    );
                    ai_error = Some(message.clone());
                    ai_warning = Some(message);
                }
            }
        } else if !req.ai_share_account {
            let message =
                "AI is set to a dedicated account but no AI username is configured".to_string();
            ai_error = Some(message.clone());
            ai_warning = Some(message);
        }

        let mut terminals = HashMap::new();
        terminals.insert(resources.terminal_id.clone(), resources.shell_tx);
        let active = Arc::new(ActiveSession {
            backend: SessionBackend::Ssh {
                ssh_handle: handle,
                ai_handle,
                ai_separate: !req.ai_share_account,
                ai_username: ai_account.clone(),
                ai_error,
                sftp: resources.sftp,
                remote_targets,
            },
            terminals: RwLock::new(terminals),
            transfer_ids: Arc::new(RwLock::new(HashSet::new())),
        });
        self.sessions
            .write()
            .await
            .insert(session_id.clone(), active);

        // Port forwarding rules are saved on the profile but started explicitly
        // from the session's forwarding panel. Connecting must not bind ports.
        Ok(SessionInfo {
            session_id,
            terminal_id: resources.terminal_id,
            home_dir: resources.home_dir,
            sftp_available,
            forward_warnings: Vec::new(),
            ai_account,
            ai_shared: req.ai_share_account,
            ai_warning,
        })
    }

    async fn connect_local(
        &self,
        req: &ConnectRequest,
        on_terminal_event: EventSink<TerminalEvent>,
    ) -> Result<SessionInfo, AppError> {
        let home_dir = local::local_home_dir();
        let shell_tx = local::spawn_local_pty(req.cols, req.rows, &home_dir, on_terminal_event)?;
        let session_id = Uuid::new_v4().to_string();
        let terminal_id = Uuid::new_v4().to_string();

        let mut terminals = HashMap::new();
        terminals.insert(terminal_id.clone(), shell_tx);

        let active = Arc::new(ActiveSession {
            backend: SessionBackend::Local {
                home_dir: home_dir.clone(),
            },
            terminals: RwLock::new(terminals),
            transfer_ids: Arc::new(RwLock::new(HashSet::new())),
        });
        self.sessions
            .write()
            .await
            .insert(session_id.clone(), active);

        Ok(SessionInfo {
            session_id,
            terminal_id,
            home_dir,
            sftp_available: true,
            forward_warnings: Vec::new(),
            ai_account: None,
            ai_shared: true,
            ai_warning: None,
        })
    }

    pub(crate) async fn get_session(&self, session_id: &str) -> Result<Arc<ActiveSession>, AppError> {
        self.sessions
            .read()
            .await
            .get(session_id)
            .cloned()
            .ok_or_else(|| AppError::SessionNotFound(session_id.to_string()))
    }

    pub async fn open_terminal(
        &self,
        session_id: &str,
        cols: u32,
        rows: u32,
        on_terminal_event: EventSink<TerminalEvent>,
    ) -> Result<String, AppError> {
        let session = self.get_session(session_id).await?;
        let shell_tx = match &session.backend {
            SessionBackend::Ssh { ssh_handle, .. } => {
                let pty_channel = open_pty(ssh_handle, cols, rows).await?;
                let (shell_tx, shell_rx) = mpsc::channel::<ShellCmd>(256);
                tokio::spawn(run_pty_loop(pty_channel, shell_rx, on_terminal_event));
                shell_tx
            }
            SessionBackend::Local { home_dir } => {
                local::spawn_local_pty(cols, rows, home_dir, on_terminal_event)?
            }
        };

        let terminal_id = Uuid::new_v4().to_string();
        session
            .terminals
            .write()
            .await
            .insert(terminal_id.clone(), shell_tx);
        Ok(terminal_id)
    }

    pub async fn close_terminal(&self, session_id: &str, terminal_id: &str) -> Result<(), AppError> {
        let session = self.get_session(session_id).await?;
        if let Some(tx) = session.terminals.write().await.remove(terminal_id) {
            let _ = tx.send(ShellCmd::Close).await;
        }
        Ok(())
    }

    pub async fn send_input(
        &self,
        session_id: &str,
        terminal_id: &str,
        data: Vec<u8>,
    ) -> Result<(), AppError> {
        let session = self.get_session(session_id).await?;
        let tx = session
            .terminals
            .read()
            .await
            .get(terminal_id)
            .cloned()
            .ok_or_else(|| AppError::Ssh("Terminal channel not found".to_string()))?;
        tx.send(ShellCmd::Input(data))
            .await
            .map_err(|_| AppError::Ssh("Terminal channel is closed".to_string()))
    }

    pub async fn resize(
        &self,
        session_id: &str,
        terminal_id: &str,
        cols: u32,
        rows: u32,
    ) -> Result<(), AppError> {
        let session = self.get_session(session_id).await?;
        let tx = session
            .terminals
            .read()
            .await
            .get(terminal_id)
            .cloned()
            .ok_or_else(|| AppError::Ssh("Terminal channel not found".to_string()))?;
        tx.send(ShellCmd::Resize {
            cols: cols.max(10),
            rows: rows.max(4),
        })
        .await
        .map_err(|_| AppError::Ssh("Terminal channel is closed".to_string()))
    }


    pub async fn start_port_forward(
        &self,
        req: StartForwardRequest,
    ) -> Result<PortForwardInfo, AppError> {
        let session = self.get_session(&req.session_id).await?;
        if matches!(session.backend, SessionBackend::Local { .. }) {
            return Err(AppError::InvalidInput(
                "Port forwarding is not supported for local sessions".to_string(),
            ));
        }
        let bind_host = req.bind_host.trim().to_string();
        if bind_host.is_empty() {
            return Err(AppError::InvalidInput(
                "Bind host cannot be empty".to_string(),
            ));
        }
        let target_host = req
            .target_host
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToString::to_string);
        let target_port = req.target_port;
        if matches!(req.kind, ForwardKind::Local | ForwardKind::Remote)
            && (target_host.is_none() || target_port.is_none() || target_port == Some(0))
        {
            return Err(AppError::InvalidInput(
                "Target host and port are required".to_string(),
            ));
        }

        let id = Uuid::new_v4().to_string();
        let mut info = PortForwardInfo {
            id: id.clone(),
            session_id: req.session_id.clone(),
            kind: req.kind,
            bind_host: bind_host.clone(),
            bind_port: req.bind_port,
            target_host: target_host.clone(),
            target_port,
            active: true,
            error: None,
        };
        let cancel = CancellationToken::new();

        match req.kind {
            ForwardKind::Local => {
                let listener = TcpListener::bind((bind_host.as_str(), req.bind_port))
                    .await
                    .map_err(|err| {
                        AppError::InvalidInput(format!(
                            "Cannot listen on {bind_host}:{}: {err}",
                            req.bind_port
                        ))
                    })?;
                info.bind_port = listener
                    .local_addr()
                    .map_err(|err| AppError::Ssh(err.to_string()))?
                    .port();
                let target_host = target_host.unwrap_or_default();
                let target_port = target_port.unwrap_or(0);
                tokio::spawn(run_local_forward(
                    listener,
                    session.clone(),
                    target_host,
                    target_port,
                    cancel.clone(),
                ));
            }
            ForwardKind::Dynamic => {
                let listener = TcpListener::bind((bind_host.as_str(), req.bind_port))
                    .await
                    .map_err(|err| {
                        AppError::InvalidInput(format!(
                            "Cannot listen on {bind_host}:{}: {err}",
                            req.bind_port
                        ))
                    })?;
                info.bind_port = listener
                    .local_addr()
                    .map_err(|err| AppError::Ssh(err.to_string()))?
                    .port();
                tokio::spawn(run_socks_forward(listener, session.clone(), cancel.clone()));
            }
            ForwardKind::Remote => {
                let SessionBackend::Ssh {
                    ssh_handle,
                    remote_targets,
                    ..
                } = &session.backend
                else {
                    return Err(AppError::InvalidInput(
                        "Port forwarding is not supported for local sessions".to_string(),
                    ));
                };
                let requested_port = req.bind_port;
                let bound_port = tokio::time::timeout(
                    Duration::from_secs(10),
                    ssh_handle.tcpip_forward(bind_host.clone(), requested_port as u32),
                )
                .await
                .map_err(|_| {
                    AppError::Ssh("Timed out waiting for the server to open the port".to_string())
                })?
                .map_err(|err| AppError::Ssh(err.to_string()))?;
                if requested_port == 0 {
                    info.bind_port = u16::try_from(bound_port).map_err(|_| {
                        AppError::Ssh("Server returned an invalid port".to_string())
                    })?;
                }
                remote_targets.write().await.insert(
                    info.bind_port as u32,
                    (
                        target_host.clone().unwrap_or_default(),
                        target_port.unwrap_or(0),
                    ),
                );
            }
        }

        self.forwards.write().await.insert(
            id,
            ForwardRule {
                info: info.clone(),
                cancel,
                session,
            },
        );
        Ok(info)
    }

    pub async fn stop_port_forward(&self, forward_id: &str) -> Result<(), AppError> {
        let rule = self.forwards.write().await.remove(forward_id);
        if let Some(rule) = rule {
            rule.cancel.cancel();
            if rule.info.kind == ForwardKind::Remote {
                if let SessionBackend::Ssh {
                    ssh_handle,
                    remote_targets,
                    ..
                } = &rule.session.backend
                {
                    let _ = tokio::time::timeout(
                        Duration::from_secs(2),
                        ssh_handle.cancel_tcpip_forward(
                            rule.info.bind_host.clone(),
                            rule.info.bind_port as u32,
                        ),
                    )
                    .await;
                    remote_targets
                        .write()
                        .await
                        .remove(&(rule.info.bind_port as u32));
                }
            }
        }
        Ok(())
    }

    pub async fn list_port_forwards(&self, session_id: &str) -> Vec<PortForwardInfo> {
        self.forwards
            .read()
            .await
            .values()
            .filter(|rule| rule.info.session_id == session_id)
            .map(|rule| rule.info.clone())
            .collect()
    }

    async fn stop_forwards_for_session(&self, session_id: &str) {
        let ids: Vec<String> = self
            .forwards
            .read()
            .await
            .iter()
            .filter(|(_, rule)| rule.info.session_id == session_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            let _ = self.stop_port_forward(&id).await;
        }
    }

    pub async fn disconnect(&self, session_id: &str) -> Result<(), AppError> {
        self.stop_forwards_for_session(session_id).await;
        let session = self.sessions.write().await.remove(session_id);
        if let Some(session) = session {
            let ids: Vec<String> = session.transfer_ids.read().await.iter().cloned().collect();
            for id in ids {
                if let Some(token) = self.transfers.write().await.remove(&id) {
                    token.cancel();
                }
            }
            let txs: Vec<mpsc::Sender<ShellCmd>> =
                session.terminals.write().await.drain().map(|(_, tx)| tx).collect();
            for tx in txs {
                let _ = tx.send(ShellCmd::Close).await;
            }
            if let SessionBackend::Ssh {
                ssh_handle,
                ai_handle,
                sftp,
                ..
            } = &session.backend
            {
                if let Some(sftp) = sftp {
                    sftp.close().await;
                }
                if let Some(ai_handle) = ai_handle {
                    let _ = tokio::time::timeout(
                        TEARDOWN_TIMEOUT,
                        ai_handle.disconnect(Disconnect::ByApplication, "", ""),
                    )
                    .await;
                }
                let _ = ssh_handle
                    .disconnect(Disconnect::ByApplication, "", "")
                    .await;
            }
        }
        Ok(())
    }

    pub async fn sftp_list_dir(
        &self,
        session_id: &str,
        path: &str,
    ) -> Result<SftpDirListing, AppError> {
        let session = self.get_session(session_id).await?;
        match &session.backend {
            SessionBackend::Ssh { sftp, .. } => {
                sftp.as_ref()
                    .ok_or(AppError::SftpUnavailable)?
                    .list_dir(path)
                    .await
            }
            SessionBackend::Local { home_dir } => local::list_dir(path, home_dir).await,
        }
    }

    pub async fn sftp_mkdir(
        &self,
        session_id: &str,
        parent_dir: &str,
        folder_name: &str,
    ) -> Result<String, AppError> {
        let session = self.get_session(session_id).await?;
        match &session.backend {
            SessionBackend::Ssh { sftp, .. } => {
                sftp.as_ref()
                    .ok_or(AppError::SftpUnavailable)?
                    .mkdir(parent_dir, folder_name)
                    .await
            }
            SessionBackend::Local { .. } => local::mkdir(parent_dir, folder_name).await,
        }
    }

    pub async fn sftp_rename(
        &self,
        session_id: &str,
        old_path: &str,
        new_name: &str,
    ) -> Result<String, AppError> {
        let session = self.get_session(session_id).await?;
        match &session.backend {
            SessionBackend::Ssh { sftp, .. } => {
                sftp.as_ref()
                    .ok_or(AppError::SftpUnavailable)?
                    .rename(old_path, new_name)
                    .await
            }
            SessionBackend::Local { .. } => local::rename(old_path, new_name).await,
        }
    }

    pub async fn sftp_delete(
        &self,
        session_id: &str,
        path: &str,
        is_dir: bool,
    ) -> Result<(), AppError> {
        let session = self.get_session(session_id).await?;
        match &session.backend {
            SessionBackend::Ssh { sftp, .. } => {
                sftp.as_ref()
                    .ok_or(AppError::SftpUnavailable)?
                    .delete(path, is_dir)
                    .await
            }
            SessionBackend::Local { .. } => local::delete(path, is_dir).await,
        }
    }

    pub async fn sftp_create_file(
        &self,
        session_id: &str,
        parent_dir: &str,
        file_name: &str,
    ) -> Result<String, AppError> {
        let session = self.get_session(session_id).await?;
        match &session.backend {
            SessionBackend::Ssh { sftp, .. } => {
                sftp.as_ref()
                    .ok_or(AppError::SftpUnavailable)?
                    .create_file(parent_dir, file_name)
                    .await
            }
            SessionBackend::Local { .. } => local::create_file(parent_dir, file_name).await,
        }
    }

    pub async fn sftp_read_file(
        &self,
        session_id: &str,
        path: &str,
    ) -> Result<crate::models::FileContent, AppError> {
        let session = self.get_session(session_id).await?;
        match &session.backend {
            SessionBackend::Ssh { sftp, .. } => {
                sftp.as_ref()
                    .ok_or(AppError::SftpUnavailable)?
                    .read_text_file(path)
                    .await
            }
            SessionBackend::Local { .. } => local::read_text_file(path).await,
        }
    }

    pub async fn sftp_write_file(
        &self,
        session_id: &str,
        path: &str,
        data: &[u8],
    ) -> Result<(), AppError> {
        let session = self.get_session(session_id).await?;
        match &session.backend {
            SessionBackend::Ssh { sftp, .. } => {
                sftp.as_ref()
                    .ok_or(AppError::SftpUnavailable)?
                    .write_text_file(path, data)
                    .await
            }
            SessionBackend::Local { .. } => local::write_text_file(path, data).await,
        }
    }

    pub async fn sftp_upload(
        &self,
        session_id: &str,
        transfer_id: String,
        local_path: &str,
        remote_dir: &str,
        overwrite: bool,
        on_progress: EventSink<TransferProgress>,
    ) -> Result<(), AppError> {
        let session = self.get_session(session_id).await?;
        let token = self.begin_transfer(&session, transfer_id.clone()).await;

        let result = match &session.backend {
            SessionBackend::Ssh { sftp, .. } => match sftp.as_ref() {
                Some(sftp) => {
                    sftp.upload_file(
                        local_path,
                        remote_dir,
                        overwrite,
                        transfer_id.clone(),
                        token,
                        on_progress,
                    )
                    .await
                }
                None => Err(AppError::SftpUnavailable),
            },
            SessionBackend::Local { .. } => {
                local::upload_file(
                    local_path,
                    remote_dir,
                    overwrite,
                    transfer_id.clone(),
                    token,
                    on_progress,
                )
                .await
            }
        };

        self.finish_transfer(&session, &transfer_id).await;
        result
    }

    pub async fn sftp_download(
        &self,
        session_id: &str,
        transfer_id: String,
        remote_path: &str,
        local_path: &str,
        on_progress: EventSink<TransferProgress>,
    ) -> Result<(), AppError> {
        let session = self.get_session(session_id).await?;
        let token = self.begin_transfer(&session, transfer_id.clone()).await;

        let result = match &session.backend {
            SessionBackend::Ssh { sftp, .. } => match sftp.as_ref() {
                Some(sftp) => {
                    sftp.download_file(
                        remote_path,
                        local_path,
                        transfer_id.clone(),
                        token,
                        on_progress,
                    )
                    .await
                }
                None => Err(AppError::SftpUnavailable),
            },
            SessionBackend::Local { .. } => {
                local::download_file(
                    remote_path,
                    local_path,
                    transfer_id.clone(),
                    token,
                    on_progress,
                )
                .await
            }
        };

        self.finish_transfer(&session, &transfer_id).await;
        result
    }

    /// Registers a transfer so `cancel_transfer` and `disconnect` can find it.
    async fn begin_transfer(
        &self,
        session: &Arc<ActiveSession>,
        transfer_id: String,
    ) -> CancellationToken {
        let token = CancellationToken::new();
        self.transfers
            .write()
            .await
            .insert(transfer_id.clone(), token.clone());
        session
            .transfer_ids
            .write()
            .await
            .insert(transfer_id);
        token
    }

    async fn finish_transfer(&self, session: &Arc<ActiveSession>, transfer_id: &str) {
        self.transfers.write().await.remove(transfer_id);
        session.transfer_ids.write().await.remove(transfer_id);
    }

    pub async fn cancel_transfer(&self, transfer_id: &str) -> Result<(), AppError> {
        if let Some(token) = self.transfers.read().await.get(transfer_id) {
            token.cancel();
        }
        Ok(())
    }

    /// Runs a single non-interactive command through a dedicated exec channel on
    /// the session's existing connection. The interactive terminals are untouched.
    pub async fn exec_command(
        &self,
        session_id: &str,
        command: &str,
        on_output: Option<EventSink<ExecOutputEvent>>,
    ) -> Result<ExecResult, AppError> {
        let command = command.trim();
        if command.is_empty() {
            return Err(AppError::InvalidInput(
                "Command cannot be empty".to_string(),
            ));
        }
        if command.len() > 8192 {
            return Err(AppError::InvalidInput(
                "Command is too long (max 8192 bytes)".to_string(),
            ));
        }

        let session = self.get_session(session_id).await?;
        let (ssh_handle, ai_handle, ai_separate, ai_error) = match &session.backend {
            SessionBackend::Local { home_dir } => {
                return local::exec_local_command(command, home_dir, on_output).await;
            }
            SessionBackend::Ssh {
                ssh_handle,
                ai_handle,
                ai_separate,
                ai_error,
                ..
            } => (ssh_handle, ai_handle, *ai_separate, ai_error),
        };
        let handle = if ai_separate {
            ai_handle.as_ref().ok_or_else(|| {
                AppError::Ssh(
                    ai_error
                        .clone()
                        .unwrap_or_else(|| "AI account is not connected".to_string()),
                )
            })?
        } else {
            ssh_handle
        };
        let mut channel = handle
            .channel_open_session()
            .await
            .map_err(|e| AppError::Ssh(e.to_string()))?;
        channel
            .exec(true, command.as_bytes().to_vec())
            .await
            .map_err(|e| AppError::Ssh(e.to_string()))?;

        let mut stdout: Vec<u8> = Vec::new();
        let mut stderr: Vec<u8> = Vec::new();
        let mut exit_code: Option<i64> = None;
        let mut truncated = false;

        let read = async {
            loop {
                match channel.wait().await {
                    Some(ChannelMsg::Data { data }) => {
                        let added = append_capped(&mut stdout, &data, &mut truncated);
                        if !added.is_empty() {
                            if let Some(ch) = &on_output {
                                let _ = ch.send(ExecOutputEvent::Stdout {
                                    text: String::from_utf8_lossy(added).into_owned(),
                                });
                            }
                        }
                    }
                    Some(ChannelMsg::ExtendedData { data, .. }) => {
                        let added = append_capped(&mut stderr, &data, &mut truncated);
                        if !added.is_empty() {
                            if let Some(ch) = &on_output {
                                let _ = ch.send(ExecOutputEvent::Stderr {
                                    text: String::from_utf8_lossy(added).into_owned(),
                                });
                            }
                        }
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => {
                        exit_code = Some(i64::from(exit_status));
                    }
                    Some(ChannelMsg::ExitSignal { signal_name, .. }) => {
                        // Report a signal death like a shell does (128 + signal number)
                        exit_code = exit_code.or_else(|| signal_number(&signal_name).map(|n| 128 + i64::from(n)));
                    }
                    Some(ChannelMsg::Failure) => {
                        return Err(AppError::Ssh(
                            "Server rejected the exec request".to_string(),
                        ))
                    }
                    Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break,
                    _ => {}
                }
            }
            Ok(())
        };

        let mut timed_out = false;
        match tokio::time::timeout(EXEC_TIMEOUT, read).await {
            Ok(result) => result?,
            Err(_) => {
                timed_out = true;
                let _ = channel.close().await;
            }
        }

        Ok(ExecResult {
            stdout: String::from_utf8_lossy(&stdout).into_owned(),
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
            exit_code,
            truncated,
            timed_out,
        })
    }
}

/// Appends channel output until the cap is reached, returning the newly appended slice.
fn append_capped<'a>(buffer: &mut Vec<u8>, data: &'a [u8], truncated: &mut bool) -> &'a [u8] {
    let remaining = MAX_EXEC_OUTPUT.saturating_sub(buffer.len());
    if remaining == 0 {
        *truncated = true;
        return &[];
    }
    if data.len() > remaining {
        let slice = &data[..remaining];
        buffer.extend_from_slice(slice);
        *truncated = true;
        slice
    } else {
        buffer.extend_from_slice(data);
        data
    }
}

/// Conventional POSIX signal numbers, used to build a shell-style exit code.
fn signal_number(signal: &russh::Sig) -> Option<u8> {
    use russh::Sig;
    Some(match signal {
        Sig::HUP => 1,
        Sig::INT => 2,
        Sig::QUIT => 3,
        Sig::ILL => 4,
        Sig::ABRT => 6,
        Sig::FPE => 8,
        Sig::KILL => 9,
        Sig::USR1 => 10,
        Sig::SEGV => 11,
        Sig::PIPE => 13,
        Sig::ALRM => 14,
        Sig::TERM => 15,
        Sig::Custom(_) => return None,
    })
}


fn connection_config() -> client::Config {
    let mut config = client::Config::default();
    config.nodelay = true;
    config.keepalive_interval = Some(Duration::from_secs(20));
    config.keepalive_max = 3;
    config.inactivity_timeout = None;
    config.window_size = 8 * 1024 * 1024;
    config.maximum_packet_size = 65536;
    config
}

/// Opens a second SSH connection with the dedicated AI account. No PTY or
/// SFTP is requested: it is only used for `exec` channels.
async fn connect_ai_account(
    storage: &Arc<Storage>,
    req: &ConnectRequest,
    host: &str,
    port: u16,
) -> Result<russh::client::Handle<ClientHandler>, AppError> {
    let username = req.ai_username.trim();
    let password = match req.ai_password.as_deref().filter(|value| !value.is_empty()) {
        Some(password) => password.to_string(),
        None => {
            let profile_id = req
                .profile_id
                .as_deref()
                .ok_or_else(|| AppError::InvalidInput("AI password is required".to_string()))?;
            load_saved_ai_secret(storage, profile_id)
                .await?
                .ok_or_else(|| AppError::InvalidInput("AI password is not saved".to_string()))?
        }
    };

    let host_key_error = Arc::new(Mutex::new(None));
    let handler = ClientHandler {
        storage: storage.clone(),
        host: host.to_string(),
        port,
        trusted_fingerprint: req.trusted_fingerprint.clone(),
        replace_host_key: req.replace_host_key,
        host_key_error: host_key_error.clone(),
        remote_targets: Arc::new(RwLock::new(HashMap::new())),
    };

    let connected = tokio::time::timeout(
        CONNECT_TIMEOUT,
        client::connect(Arc::new(connection_config()), (host, port), handler),
    )
    .await;
    let mut handle = match connected {
        Ok(result) => result.map_err(|err| {
            if let Some(hk_err) = host_key_error.lock().unwrap().take() {
                hk_err
            } else {
                AppError::Ssh(err.to_string())
            }
        })?,
        Err(_) => {
            return Err(AppError::ConnectTimeout {
                host: host.to_string(),
                port,
                seconds: CONNECT_TIMEOUT.as_secs(),
            })
        }
    };

    let auth_res = handle
        .authenticate_password(username, password)
        .await
        .map_err(|err| AppError::Ssh(err.to_string()))?;
    if !auth_res.success() {
        return Err(AppError::AuthFailed(AuthFailure::InvalidCredentials));
    }
    Ok(handle)
}

async fn load_saved_ai_secret(
    storage: &Arc<Storage>,
    profile_id: &str,
) -> Result<Option<String>, AppError> {
    let storage = Arc::clone(storage);
    let profile_id = profile_id.to_string();
    tokio::task::spawn_blocking(move || storage.get_ai_secret(&profile_id))
        .await
        .map_err(|err| AppError::Keychain(err.to_string()))?
}

/// Authenticates on an established connection using the request's credentials,
/// falling back to the profile's saved secret when none was supplied.
async fn authenticate(
    handle: &mut russh::client::Handle<ClientHandler>,
    req: &ConnectRequest,
    storage: &Arc<Storage>,
) -> Result<(), AppError> {
    let username = req.username.trim();
    match req.auth_type {
        AuthType::Password => {
            let secret = match req.password.as_deref().filter(|s| !s.is_empty()) {
                Some(pw) => pw.to_string(),
                None => {
                    let profile_id = req
                        .profile_id
                        .as_deref()
                        .ok_or(AuthFailure::PasswordRequired)?;
                    load_saved_secret(storage, profile_id)
                        .await?
                        .ok_or(AuthFailure::NoSavedPassword)?
                }
            };
            let auth_res = handle
                .authenticate_password(username, secret)
                .await
                .map_err(|e| AppError::Ssh(e.to_string()))?;
            if !auth_res.success() {
                return Err(AppError::AuthFailed(AuthFailure::InvalidCredentials));
            }
        }
        AuthType::PrivateKey => {
            let key_path = req
                .private_key_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or(AuthFailure::PrivateKeyPathRequired)?
                .to_string();

            let passphrase = match req.passphrase.as_deref().filter(|s| !s.is_empty()) {
                Some(p) => Some(p.to_string()),
                None => match req.profile_id.as_deref() {
                    Some(id) => load_saved_secret(storage, id).await.ok().flatten(),
                    None => None,
                },
            };

            let secret_key = tokio::task::spawn_blocking(move || {
                load_secret_key(&key_path, passphrase.as_deref())
            })
            .await
            .map_err(|e| AppError::Ssh(e.to_string()))?
            .map_err(|e| AuthFailure::PrivateKeyLoadFailed(e.to_string()))?;

            let rsa_hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(|e| AppError::Ssh(e.to_string()))?
                .flatten();
            let key_with_alg = PrivateKeyWithHashAlg::new(Arc::new(secret_key), rsa_hash);

            let auth_res = handle
                .authenticate_publickey(username, key_with_alg)
                .await
                .map_err(|e| AppError::Ssh(e.to_string()))?;
            if !auth_res.success() {
                return Err(AppError::AuthFailed(AuthFailure::PublicKeyRejected));
            }
        }
    }
    Ok(())
}

/// Reads a profile's saved secret off the async worker threads: it may reach
/// the OS keychain, which blocks.
async fn load_saved_secret(
    storage: &Arc<Storage>,
    profile_id: &str,
) -> Result<Option<String>, AppError> {
    let storage = Arc::clone(storage);
    let profile_id = profile_id.to_string();
    tokio::task::spawn_blocking(move || storage.get_secret(&profile_id))
        .await
        .map_err(|e| AppError::Keychain(e.to_string()))?
}

/// Opens an interactive PTY shell channel, kept intact so window changes work.
async fn open_pty(
    handle: &russh::client::Handle<ClientHandler>,
    cols: u32,
    rows: u32,
) -> Result<russh::Channel<client::Msg>, AppError> {
    let channel = handle
        .channel_open_session()
        .await
        .map_err(|e| AppError::Ssh(e.to_string()))?;
    channel
        .request_pty(true, TERMINAL_TYPE, cols.max(20), rows.max(5), 0, 0, &[])
        .await
        .map_err(|e| AppError::Ssh(e.to_string()))?;
    channel
        .request_shell(true)
        .await
        .map_err(|e| AppError::Ssh(e.to_string()))?;
    Ok(channel)
}

/// Opens the SFTP subsystem on the same multiplexed SSH connection, returning
/// the handle and the remote home directory. SFTP is optional: servers without
/// the subsystem still get a working terminal.
async fn open_sftp(
    handle: &russh::client::Handle<ClientHandler>,
) -> Option<(Arc<SftpHandle>, String)> {
    let session = async {
        let channel = handle
            .channel_open_session()
            .await
            .map_err(|e| e.to_string())?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| e.to_string())?;
        SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| e.to_string())
    }
    .await
    .ok()?;

    let sftp = Arc::new(SftpHandle::new(session));
    let home_dir = sftp
        .canonicalize(".")
        .await
        .unwrap_or_else(|_| "/".to_string());
    Some((sftp, home_dir))
}

/// Authenticates and opens the initial PTY and SFTP channels on a fresh
/// connection. The caller tears the connection down if this fails or times out.
async fn open_session_resources(
    handle: &mut russh::client::Handle<ClientHandler>,
    req: &ConnectRequest,
    storage: &Arc<Storage>,
    on_terminal_event: EventSink<TerminalEvent>,
) -> Result<SessionResources, AppError> {
    authenticate(handle, req, storage).await?;

    let pty_channel = open_pty(handle, req.cols, req.rows).await?;
    let (sftp, home_dir) = open_sftp(handle)
        .await
        .map_or((None, String::new()), |(sftp, home)| (Some(sftp), home));

    let (shell_tx, shell_rx) = mpsc::channel::<ShellCmd>(256);
    tokio::spawn(run_pty_loop(pty_channel, shell_rx, on_terminal_event));

    Ok(SessionResources {
        terminal_id: Uuid::new_v4().to_string(),
        shell_tx,
        sftp,
        home_dir,
    })
}

async fn run_pty_loop(
    mut channel: russh::Channel<client::Msg>,
    mut cmd_rx: mpsc::Receiver<ShellCmd>,
    on_event: EventSink<TerminalEvent>,
) {
    let mut pending_out: Vec<u8> = Vec::with_capacity(PTY_COALESCE_BYTES);
    let mut flush_deadline: Option<Instant> = None;

    let flush = |buf: &mut Vec<u8>, deadline: &mut Option<Instant>| {
        if !buf.is_empty() {
            let encoded = BASE64.encode(&buf[..]);
            buf.clear();
            let _ = on_event.send(TerminalEvent::Data { data_b64: encoded });
        }
        *deadline = None;
    };

    loop {
        tokio::select! {
            msg = channel.wait() => {
                match msg {
                    Some(ChannelMsg::Data { data }) => {
                        pending_out.extend_from_slice(&data);
                        if pending_out.len() >= PTY_COALESCE_BYTES {
                            flush(&mut pending_out, &mut flush_deadline);
                        } else if flush_deadline.is_none() {
                            flush_deadline = Some(Instant::now() + PTY_COALESCE_WINDOW);
                        }
                    }
                    Some(ChannelMsg::ExtendedData { data, .. }) => {
                        pending_out.extend_from_slice(&data);
                        if pending_out.len() >= PTY_COALESCE_BYTES {
                            flush(&mut pending_out, &mut flush_deadline);
                        } else if flush_deadline.is_none() {
                            flush_deadline = Some(Instant::now() + PTY_COALESCE_WINDOW);
                        }
                    }
                    Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => {
                        flush(&mut pending_out, &mut flush_deadline);
                        let _ = on_event.send(TerminalEvent::Closed {
                            reason: TerminalCloseReason::RemoteClosed,
                            cause: None,
                        });
                        break;
                    }
                    _ => {}
                }
            }
            cmd = cmd_rx.recv() => {
                match cmd {
                    Some(ShellCmd::Input(bytes)) => {
                        if let Err(err) = channel.data_bytes(bytes).await {
                            flush(&mut pending_out, &mut flush_deadline);
                            let _ = on_event.send(TerminalEvent::Closed {
                                reason: TerminalCloseReason::WriteFailed,
                                cause: Some(err.to_string()),
                            });
                            break;
                        }
                    }
                    Some(ShellCmd::Resize { cols, rows }) => {
                        let _ = channel.window_change(cols, rows, 0, 0).await;
                    }
                    Some(ShellCmd::Close) | None => {
                        flush(&mut pending_out, &mut flush_deadline);
                        let _ = channel.eof().await;
                        let _ = channel.close().await;
                        break;
                    }
                }
            }
            _ = async {
                if let Some(deadline) = flush_deadline {
                    tokio::time::sleep_until(deadline).await;
                } else {
                    std::future::pending::<()>().await;
                }
            } => {
                flush(&mut pending_out, &mut flush_deadline);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Port forwarding helpers
// ---------------------------------------------------------------------------

async fn open_direct_tcpip(
    session: &Arc<ActiveSession>,
    target_host: &str,
    target_port: u16,
    peer: Option<std::net::SocketAddr>,
) -> Result<russh::Channel<client::Msg>, AppError> {
    let SessionBackend::Ssh { ssh_handle, .. } = &session.backend else {
        return Err(AppError::InvalidInput(
            "Port forwarding is not supported for local sessions".to_string(),
        ));
    };
    let (origin_host, origin_port) = peer
        .map(|address| (address.ip().to_string(), address.port() as u32))
        .unwrap_or_else(|| ("127.0.0.1".to_string(), 0));
    ssh_handle
        .channel_open_direct_tcpip(
            target_host.to_string(),
            target_port as u32,
            origin_host,
            origin_port,
        )
        .await
        .map_err(|err| AppError::Ssh(err.to_string()))
}

async fn run_local_forward(
    listener: TcpListener,
    session: Arc<ActiveSession>,
    target_host: String,
    target_port: u16,
    token: CancellationToken,
) {
    loop {
        tokio::select! {
            _ = token.cancelled() => break,
            accepted = listener.accept() => {
                let Ok((stream, peer)) = accepted else { break };
                let session = session.clone();
                let target_host = target_host.clone();
                let token = token.clone();
                tokio::spawn(async move {
                    if let Ok(channel) =
                        open_direct_tcpip(&session, &target_host, target_port, Some(peer)).await
                    {
                        bridge_channel(channel, stream, token).await;
                    }
                });
            }
        }
    }
}

async fn run_socks_forward(
    listener: TcpListener,
    session: Arc<ActiveSession>,
    token: CancellationToken,
) {
    loop {
        tokio::select! {
            _ = token.cancelled() => break,
            accepted = listener.accept() => {
                let Ok((mut stream, peer)) = accepted else { break };
                let session = session.clone();
                let token = token.clone();
                tokio::spawn(async move {
                    let Ok((host, port)) = socks5_target(&mut stream).await else {
                        return;
                    };
                    if let Ok(channel) =
                        open_direct_tcpip(&session, &host, port, Some(peer)).await
                    {
                        bridge_channel(channel, stream, token).await;
                    }
                });
            }
        }
    }
}

async fn socks5_target<S>(stream: &mut S) -> std::io::Result<(String, u16)>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut greeting = [0u8; 2];
    stream.read_exact(&mut greeting).await?;
    if greeting[0] != 0x05 {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Unsupported SOCKS version",
        ));
    }
    let mut methods = vec![0u8; greeting[1] as usize];
    stream.read_exact(&mut methods).await?;
    if !methods.contains(&0x00) {
        let _ = stream.write_all(&[0x05, 0xFF]).await;
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "SOCKS client does not support no-auth",
        ));
    }
    stream.write_all(&[0x05, 0x00]).await?;

    let mut request = [0u8; 4];
    stream.read_exact(&mut request).await?;
    if request[0] != 0x05 || request[1] != 0x01 {
        // Only CONNECT is implemented.
        let _ = stream
            .write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await;
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "Only SOCKS CONNECT is supported",
        ));
    }

    let host = match request[3] {
        0x01 => {
            let mut bytes = [0u8; 4];
            stream.read_exact(&mut bytes).await?;
            std::net::Ipv4Addr::from(bytes).to_string()
        }
        0x04 => {
            let mut bytes = [0u8; 16];
            stream.read_exact(&mut bytes).await?;
            std::net::Ipv6Addr::from(bytes).to_string()
        }
        0x03 => {
            let mut length = [0u8; 1];
            stream.read_exact(&mut length).await?;
            let mut bytes = vec![0u8; length[0] as usize];
            stream.read_exact(&mut bytes).await?;
            String::from_utf8(bytes).map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, "Invalid domain name")
            })?
        }
        _ => {
            let _ = stream
                .write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
                .await;
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "Unsupported address type",
            ));
        }
    };

    let mut port_bytes = [0u8; 2];
    stream.read_exact(&mut port_bytes).await?;
    let port = u16::from_be_bytes(port_bytes);
    stream
        .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        .await?;
    Ok((host, port))
}

async fn bridge_channel(
    mut channel: russh::Channel<client::Msg>,
    stream: TcpStream,
    token: CancellationToken,
) {
    let (mut reader, mut writer) = stream.into_split();
    let mut buffer = vec![0u8; 32 * 1024];

    loop {
        tokio::select! {
            _ = token.cancelled() => break,
            read = reader.read(&mut buffer) => {
                match read {
                    Ok(0) => {
                        let _ = channel.eof().await;
                        break;
                    }
                    Ok(n) => {
                        if channel.data_bytes(buffer[..n].to_vec()).await.is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
            message = channel.wait() => {
                match message {
                    Some(ChannelMsg::Data { data }) => {
                        if writer.write_all(&data).await.is_err() {
                            break;
                        }
                    }
                    Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break,
                    _ => {}
                }
            }
        }
    }

    let _ = channel.close().await;
    let _ = writer.shutdown().await;
}

#[cfg(test)]
mod forwarding_tests {
    use super::*;

    #[tokio::test]
    async fn socks5_target_parses_ipv4_connect() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        let task = tokio::spawn(async move { socks5_target(&mut server).await });
        client.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
        let mut greeting_reply = [0u8; 2];
        client.read_exact(&mut greeting_reply).await.unwrap();
        assert_eq!(greeting_reply, [0x05, 0x00]);

        client
            .write_all(&[0x05, 0x01, 0x00, 0x01, 127, 0, 0, 1, 0, 80])
            .await
            .unwrap();
        let mut connect_reply = [0u8; 10];
        client.read_exact(&mut connect_reply).await.unwrap();
        assert_eq!(connect_reply[0], 0x05);
        assert_eq!(connect_reply[1], 0x00);

        let target = task.await.unwrap().unwrap();
        assert_eq!(target, ("127.0.0.1".to_string(), 80));
    }

    #[tokio::test]
    async fn socks5_target_parses_domain_connect() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        let task = tokio::spawn(async move { socks5_target(&mut server).await });
        client.write_all(&[0x05, 0x01, 0x02]).await.unwrap();
        let mut greeting_reply = [0u8; 2];
        client.read_exact(&mut greeting_reply).await.unwrap();
        assert_eq!(greeting_reply, [0x05, 0xFF]);

        assert!(task.await.unwrap().is_err());
    }

    #[tokio::test]
    async fn socks5_target_parses_domain_name() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        let task = tokio::spawn(async move { socks5_target(&mut server).await });
        client.write_all(&[0x05, 0x01, 0x00]).await.unwrap();
        let mut greeting_reply = [0u8; 2];
        client.read_exact(&mut greeting_reply).await.unwrap();
        assert_eq!(greeting_reply, [0x05, 0x00]);

        let mut request = vec![0x05, 0x01, 0x00, 0x03, 9];
        request.extend_from_slice(b"localhost");
        request.extend_from_slice(&443u16.to_be_bytes());
        client.write_all(&request).await.unwrap();
        let mut connect_reply = [0u8; 10];
        client.read_exact(&mut connect_reply).await.unwrap();
        assert_eq!(connect_reply[1], 0x00);

        let target = task.await.unwrap().unwrap();
        assert_eq!(target, ("localhost".to_string(), 443));
    }
}
