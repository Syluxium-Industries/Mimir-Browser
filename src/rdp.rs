// Copyright (c) 2026 Syluxium Industries
// SPDX-License-Identifier: MPL-2.0

use std::sync::{Arc, Mutex};

use ironrdp::cliprdr::backend::CliprdrBackend;
use ironrdp::cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest, FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId, OwnedFormatDataResponse,
};
use ironrdp::cliprdr::{Cliprdr, CliprdrClient};
use ironrdp::connector::connection_activation::ConnectionActivationState;
use ironrdp::connector::{self, ConnectorErrorKind, Credentials, ServerName};
use ironrdp::displaycontrol::client::DisplayControlClient;
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::input::{Database, MouseButton, MousePosition, Operation, Scancode, WheelRotations};
use ironrdp::pdu::gcc::KeyboardType;
use ironrdp::pdu::rdp::capability_sets::MajorPlatformType;
use ironrdp::pdu::rdp::client_info::{PerformanceFlags, TimezoneInfo};
use ironrdp::session::image::DecodedImage;
use ironrdp::session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput};
use ironrdp_tokio::{FramedWrite, NetworkClient, TokioFramed};
use tokio::sync::mpsc;

use crate::desktop::{Command, Input, Note, Sink, Start};
use crate::remote::{Ask, Profile};

struct NoNetwork;

impl NetworkClient for NoNetwork {
    async fn send(&mut self, _request: &ironrdp::connector::sspi::generator::NetworkRequest) -> connector::ConnectorResult<Vec<u8>> {
        Err(connector::general_err!("Kerberos sign-in is not available"))
    }
}

enum Failure {
    Auth(String),
    Other(String),
}

#[derive(Debug, Default)]
struct ClipState {
    remote_text: bool,
    requested: Vec<ClipboardFormatId>,
    received: Option<String>,
    format_list_wanted: bool,
}

#[derive(Debug)]
struct Backend {
    state: Arc<Mutex<ClipState>>,
}

ironrdp::core::impl_as_any!(Backend);

impl CliprdrBackend for Backend {
    fn temporary_directory(&self) -> &str {
        ".cliprdr"
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
    }

    fn on_ready(&mut self) {}

    fn on_request_format_list(&mut self) {
        if let Ok(mut state) = self.state.lock() {
            state.format_list_wanted = true;
        }
    }

    fn on_process_negotiated_capabilities(&mut self, _capabilities: ClipboardGeneralCapabilityFlags) {}

    fn on_remote_copy(&mut self, available_formats: &[ClipboardFormat]) {
        let text = available_formats.iter().any(|format| format.id() == ClipboardFormatId::CF_UNICODETEXT || format.id() == ClipboardFormatId::CF_TEXT);
        if let Ok(mut state) = self.state.lock() {
            state.remote_text = text;
        }
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        if let Ok(mut state) = self.state.lock() {
            state.requested.push(request.format);
        }
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if response.is_error() {
            return;
        }
        let text = response.to_unicode_string().ok().or_else(|| response.to_string().ok());
        if let (Some(text), Ok(mut state)) = (text, self.state.lock()) {
            state.received = Some(text.trim_end_matches('\0').replace("\r\n", "\n"));
        }
    }

    fn on_file_contents_request(&mut self, _request: FileContentsRequest) {}

    fn on_file_contents_response(&mut self, _response: FileContentsResponse<'_>) {}

    fn on_lock(&mut self, _data_id: LockDataId) {}

    fn on_unlock(&mut self, _data_id: LockDataId) {}
}

#[expect(deprecated, reason = "a Config literal names every field, the deprecated one too")]
fn config(profile: &Profile, user: &str, password: &str, width: u16, height: u16) -> connector::Config {
    let domain = profile.extra.domain.trim();
    connector::Config {
        credentials: Credentials::UsernamePassword { username: user.to_string(), password: password.to_string() },
        domain: (!domain.is_empty()).then(|| domain.to_string()),
        enable_tls: true,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        keyboard_type: KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_layout: 0,
        keyboard_functional_keys_count: 12,
        connection_type: ironrdp::pdu::gcc::ConnectionType::Lan,
        ime_file_name: String::new(),
        dig_product_id: String::new(),
        desktop_size: connector::DesktopSize { width, height },
        monitor_layout: None,
        bitmap: None,
        client_build: 0,
        client_name: "mimir".to_owned(),
        client_dir: "C:\\Windows\\System32\\mstscax.dll".to_owned(),
        platform: if cfg!(windows) {
            MajorPlatformType::WINDOWS
        } else if cfg!(target_os = "macos") {
            MajorPlatformType::MACINTOSH
        } else {
            MajorPlatformType::UNIX
        },
        enable_server_pointer: false,
        request_data: None,
        autologon: true,
        enable_audio_playback: false,
        enable_audio_capture: false,
        redirect_multiple_audio_devices: false,
        audio_playback_mode: None,
        compression_type: None,
        pointer_software_rendering: true,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
        rdp_version: ironrdp::pdu::gcc::RdpVersion::V5_PLUS,
        performance_flags: PerformanceFlags::default(),
        desktop_scale_factor: 0,
        desktop_physical_size: None,
        desktop_orientation: None,
        device_scale_factor: None,
        monitor_extended_layout: None,
        relative_mouse_input: false,
        hardware_id: None,
        license_cache: None,
        timezone_info: TimezoneInfo::default(),
        dynamic_time_zone: None,
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: ironrdp::pdu::rdp::capability_sets::RailSupportLevel::empty(),
    }
}

fn describe(error: &connector::ConnectorError) -> Failure {
    let report = format!("{}", error.report());
    let lower = report.to_lowercase();
    match error.kind() {
        ConnectorErrorKind::Credssp(_) | ConnectorErrorKind::AccessDenied => Failure::Auth(clean_reason(&report)),
        ConnectorErrorKind::Negotiation(failure) => Failure::Other(format!("The server would not agree on a security method: {failure}. Mimir needs TLS or Network Level Authentication (NLA).")),
        _ if lower.contains("credssp") || lower.contains("logon") || lower.contains("ntlm") => Failure::Auth(clean_reason(&report)),
        _ if lower.contains("connection reset") || lower.contains("unexpected eof") || lower.contains("early eof") => Failure::Other("The remote computer closed the connection while connecting.".into()),
        _ => Failure::Other(format!("The remote desktop connection failed: {}", clean_reason(&report))),
    }
}

fn clean_reason(report: &str) -> String {
    let text = report.lines().next().unwrap_or(report).trim();
    if text.chars().count() > 300 { format!("{}...", text.chars().take(300).collect::<String>()) } else { text.to_string() }
}

pub async fn run(start: Start) {
    let Start { profile, password, sink, mut commands, screen } = start;
    let host = crate::sitecfg::clean_host(&profile.host);
    let mut user = profile.user.trim().to_string();
    let mut typed = password.filter(|password| !password.is_empty());
    let mut from_keyring = false;
    if typed.is_none() {
        typed = crate::desktop::saved_password(&profile);
        from_keyring = typed.is_some();
    }
    let mut attempts = 0;
    let mut trusted_once: Option<String> = None;
    let result = loop {
        if user.is_empty() {
            match sink.ask(Ask::Secret { title: "User name".into(), prompt: format!("Which account should Mimir sign in to on {host}?"), echo: true }).await {
                Some(name) if !name.trim().is_empty() => user = name.trim().to_string(),
                _ => break Err("Sign-in was cancelled.".to_string()),
            }
        }
        let password = match typed.clone() {
            Some(password) => password,
            None => match sink.ask(Ask::Secret { title: "Password".into(), prompt: format!("Password for {user} on {host}"), echo: false }).await {
                Some(password) => password,
                None => break Err("Sign-in was cancelled.".to_string()),
            },
        };
        let (trusted, outcome) = connect(profile.clone(), host.clone(), user.clone(), password.clone(), sink.clone(), trusted_once.take()).await;
        trusted_once = trusted;
        match outcome {
            Ok((result, framed)) => {
                if !from_keyring {
                    crate::desktop::keep_password(&profile, &password);
                }
                sink.send(Note::Accepted(Some(user.clone()), password.clone()));
                break session(result, framed, &sink, &mut commands, &screen).await;
            },
            Err(Failure::Auth(reason)) => {
                attempts += 1;
                from_keyring = false;
                if attempts >= 3 {
                    let detail = if reason.contains("LOGON_FAILURE") || reason.contains("CredSSP") { String::new() } else { format!(" ({reason})") };
                    break Err(format!("{host} did not accept the user name or password{detail}."));
                }
                match sink.ask(Ask::Secret { title: "Wrong password".into(), prompt: format!("{host} did not accept the password for {user}. Type it again."), echo: false }).await {
                    Some(password) => typed = Some(password),
                    None => break Err("Sign-in was cancelled.".to_string()),
                }
            },
            Err(Failure::Other(error)) => break Err(error),
        }
    };
    sink.send(Note::Closed(result.err()));
}

type Tls = ironrdp_tls::TlsStream<tokio::net::TcpStream>;

fn fingerprint(der: &[u8]) -> String {
    use sha2::Digest as _;
    sha2::Sha256::digest(der).iter().map(|byte| format!("{byte:02X}")).collect::<Vec<_>>().join(":")
}

fn problem_text(error: &str) -> String {
    if error.contains("UnknownIssuer") || error.contains("CaUsedAsEndEntity") || error.contains("SelfSigned") {
        "it is self-signed or signed by an authority this computer does not trust.".into()
    } else if error.contains("NotValidForName") {
        "it was issued for a different host name.".into()
    } else if error.contains("Expired") {
        "it has expired.".into()
    } else if error.contains("NotValidYet") {
        "it is not valid yet.".into()
    } else {
        error.to_string()
    }
}

async fn connect(profile: Profile, host: String, user: String, password: String, sink: Sink, mut trusted_once: Option<String>) -> (Option<String>, Result<(connector::ConnectionResult, TokioFramed<Tls>), Failure>) {
    let result = connect_inner(&profile, &host, &user, &password, &sink, &mut trusted_once).await;
    (trusted_once, result)
}

async fn connect_inner(profile: &Profile, host: &str, user: &str, password: &str, sink: &Sink, trusted_once: &mut Option<String>) -> Result<(connector::ConnectionResult, TokioFramed<Tls>), Failure> {
    sink.status(format!("Connecting to {host}..."));
    let stream = crate::desktop::open_tcp(host, profile.port).await.map_err(Failure::Other)?;
    let client_addr = stream.local_addr().map_err(|error| Failure::Other(error.to_string()))?;
    let mut framed = TokioFramed::new(stream);
    let drdynvc = ironrdp::dvc::DrdynvcClient::new().with_dynamic_channel(DisplayControlClient::new(|_| Ok(Vec::new())));
    let clip_state = Arc::new(Mutex::new(ClipState::default()));
    let cliprdr = Cliprdr::new(Box::new(Backend { state: clip_state }));
    let mut connector = connector::ClientConnector::new(config(profile, user, password, 1280, 800), client_addr).with_static_channel(drdynvc).with_static_channel(cliprdr);
    let should_upgrade = match tokio::time::timeout(std::time::Duration::from_secs(20), ironrdp_tokio::connect_begin(&mut framed, &mut connector)).await {
        Ok(Ok(upgrade)) => upgrade,
        Ok(Err(error)) => {
            return Err(match describe(&error) {
                Failure::Auth(reason) => Failure::Other(reason),
                other => other,
            });
        },
        Err(_) => return Err(Failure::Other(format!("{host} did not answer like a remote desktop server."))),
    };
    let stream = framed.into_inner_no_leftover();
    sink.status("Checking the server's certificate...");
    let seen: Arc<Mutex<Option<(String, String)>>> = Arc::new(Mutex::new(None));
    let record = seen.clone();
    let callback: ironrdp_tls::CertificateValidationCallback = Arc::new(move |der: &[u8], _endpoint: &str, error: &str| {
        if let Ok(mut slot) = record.lock() {
            *slot = Some((fingerprint(der), problem_text(error)));
        }
        true
    });
    let server_name = host.trim_start_matches('[').trim_end_matches(']').to_string();
    let (tls, certificate) = ironrdp_tls::upgrade_with_certificate_validation_callback(stream, &server_name, callback)
        .await
        .map_err(|error| Failure::Other(format!("The secure connection to {host} failed: {error}")))?;
    let problem = seen.lock().ok().and_then(|slot| slot.clone());
    if let Some((print, problem)) = problem {
        let site = format!("{host}:{}", profile.port);
        let pinned = crate::remotefs::load_pin(&site);
        if pinned.as_deref() != Some(print.as_str()) && trusted_once.as_deref() != Some(print.as_str()) {
            let problem = if pinned.is_some() { format!("it is not the certificate you trusted before; {problem}") } else { problem };
            match sink.ask(Ask::Certificate { host: site.clone(), fingerprint: print.clone(), problem }).await.as_deref() {
                Some("save") => {
                    if crate::instance::private() {
                        *trusted_once = Some(print);
                    } else {
                        crate::remotefs::save_pin(&site, &print);
                    }
                },
                _ => return Err(Failure::Other("The certificate was not trusted, so Mimir did not connect.".into())),
            }
        }
    }
    let public_key = ironrdp_tls::extract_tls_server_public_key(&certificate).map(|key| key.to_vec()).ok_or_else(|| Failure::Other("The server's certificate has no usable public key.".into()))?;
    let upgraded = ironrdp_tokio::mark_as_upgraded(should_upgrade, &mut connector);
    let mut framed = TokioFramed::new(tls);
    sink.status("Signing in...");
    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(40),
        ironrdp_tokio::connect_finalize(upgraded, connector, &mut framed, &mut NoNetwork, ServerName::new(server_name), public_key, None),
    )
    .await
    .map_err(|_| Failure::Other(format!("{host} took too long to sign in.")))?;
    let result = outcome.and_then(connector::ConnectionOutcome::into_connected).map_err(|error| describe(&error))?;
    Ok((result, framed))
}

fn blit(screen: &crate::desktop::Shared, image: &DecodedImage, x: usize, y: usize, w: usize, h: usize) {
    let Ok(mut screen) = screen.lock() else {
        return;
    };
    let stride = image.width() as usize * 4;
    screen.copy_rect(image.data(), stride, x, y, w, h);
    let width = screen.width;
    for row in y..(y + h).min(screen.height) {
        for col in x..(x + w).min(width) {
            screen.pixels[(row * width + col) * 4 + 3] = 255;
        }
    }
}

fn reset(screen: &crate::desktop::Shared, image: &DecodedImage) {
    if let Ok(mut screen) = screen.lock() {
        screen.reset(image.width() as usize, image.height() as usize, image.data());
        for pixel in screen.pixels.chunks_exact_mut(4) {
            pixel[3] = 255;
        }
    }
}

fn operations(input: &[Input]) -> Vec<Operation> {
    let mut out = Vec::new();
    for event in input {
        match *event {
            Input::Move(x, y) => out.push(Operation::MouseMove(MousePosition { x, y })),
            Input::Button(index, down) => {
                let button = match index {
                    0 => MouseButton::Left,
                    1 => MouseButton::Middle,
                    _ => MouseButton::Right,
                };
                out.push(if down { Operation::MouseButtonPressed(button) } else { Operation::MouseButtonReleased(button) });
            },
            Input::Wheel(vertical, horizontal) => {
                if vertical != 0 {
                    out.push(Operation::WheelRotations(WheelRotations { is_vertical: true, rotation_units: (vertical.clamp(-100, 100) * 120) as i16 }));
                }
                if horizontal != 0 {
                    out.push(Operation::WheelRotations(WheelRotations { is_vertical: false, rotation_units: (-horizontal.clamp(-100, 100) * 120) as i16 }));
                }
            },
            Input::Key { scancode, down, .. } => {
                let code = Scancode::from_u16(scancode);
                out.push(if down { Operation::KeyPressed(code) } else { Operation::KeyReleased(code) });
            },
            Input::Text(c) => {
                out.push(Operation::UnicodeKeyPressed(c));
                out.push(Operation::UnicodeKeyReleased(c));
            },
        }
    }
    out
}

fn clip_frames(stage: &mut ActiveStage, local: &mut Option<String>, offered: &mut bool, sink: &Sink) -> Result<Vec<Vec<u8>>, String> {
    let mut frames = Vec::new();
    let state = stage.get_svc_processor::<CliprdrClient>().and_then(|cliprdr| cliprdr.downcast_backend::<Backend>()).map(|backend| backend.state.clone());
    let Some(state) = state else {
        return Ok(frames);
    };
    let (wanted, requested, remote_text, received) = {
        let Ok(mut state) = state.lock() else {
            return Ok(frames);
        };
        (std::mem::take(&mut state.format_list_wanted), std::mem::take(&mut state.requested), std::mem::take(&mut state.remote_text), state.received.take())
    };
    if let Some(text) = received {
        sink.send(Note::Clipboard(text));
    }
    let ready = stage.get_svc_processor::<CliprdrClient>().is_some_and(|cliprdr| cliprdr.is_ready());
    if wanted || (!*offered && ready && local.is_some()) {
        *offered = true;
        let text = [ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)];
        let formats: &[ClipboardFormat] = if local.is_some() { &text } else { &[] };
        if let Some(cliprdr) = stage.get_svc_processor_mut::<CliprdrClient>() {
            if let Ok(messages) = cliprdr.initiate_copy(formats) {
                frames.push(stage.process_svc_processor_messages(messages).map_err(|error| error.to_string())?);
            }
        }
    }
    for format in requested {
        let response = match (format, local.as_deref()) {
            (ClipboardFormatId::CF_UNICODETEXT, Some(text)) => OwnedFormatDataResponse::new_unicode_string(&text.replace('\n', "\r\n")),
            (ClipboardFormatId::CF_TEXT, Some(text)) => OwnedFormatDataResponse::new_string(&text.replace('\n', "\r\n")),
            _ => OwnedFormatDataResponse::new_error(),
        };
        if let Some(cliprdr) = stage.get_svc_processor::<CliprdrClient>() {
            if let Ok(messages) = cliprdr.submit_format_data(response) {
                frames.push(stage.process_svc_processor_messages(messages).map_err(|error| error.to_string())?);
            }
        }
    }
    if remote_text {
        if let Some(cliprdr) = stage.get_svc_processor_mut::<CliprdrClient>() {
            if let Ok(messages) = cliprdr.initiate_paste(ClipboardFormatId::CF_UNICODETEXT) {
                frames.push(stage.process_svc_processor_messages(messages).map_err(|error| error.to_string())?);
            }
        }
    }
    Ok(frames)
}

async fn session(result: connector::ConnectionResult, framed: TokioFramed<Tls>, sink: &Sink, commands: &mut mpsc::UnboundedReceiver<Command>, screen: &crate::desktop::Shared) -> Result<(), String> {
    let activation_factory = result.activation_factory;
    let mut image = DecodedImage::new(PixelFormat::RgbA32, result.desktop_size.width, result.desktop_size.height);
    let mut stage = ActiveStageBuilder {
        static_channels: result.static_channels,
        user_channel_id: result.user_channel_id,
        io_channel_id: result.io_channel_id,
        message_channel_id: result.message_channel_id,
        share_id: result.share_id,
        compression_type: result.compression_type,
        enable_server_pointer: result.enable_server_pointer,
        pointer_software_rendering: result.pointer_software_rendering,
    }
    .build();
    reset(screen, &image);
    sink.send(Note::Connected { name: String::new() });
    let (mut reader, mut writer) = ironrdp_tokio::split_tokio_framed(framed);
    let mut database = Database::new();
    let mut local: Option<String> = None;
    let mut offered = true;
    let mut resizable = false;
    let mut pending_resize: Option<(u32, u32)> = None;
    let lost = |_| "The remote computer closed the connection.".to_string();
    loop {
        let mut frames: Vec<Vec<u8>> = Vec::new();
        tokio::select! {
            pdu = reader.read_pdu() => {
                let (action, payload) = pdu.map_err(lost)?;
                let outputs = stage.process(&mut image, action, &payload, reader.last_read_at()).map_err(|error| format!("The remote desktop sent data Mimir could not read: {error}"))?;
                for output in outputs {
                    match output {
                        ActiveStageOutput::ResponseFrame(frame) => {
                            if !frame.is_empty() {
                                frames.push(frame);
                            }
                        },
                        ActiveStageOutput::GraphicsUpdate(region) => {
                            let x = region.left as usize;
                            let y = region.top as usize;
                            let w = (region.right as usize).saturating_sub(x) + 1;
                            let h = (region.bottom as usize).saturating_sub(y) + 1;
                            blit(screen, &image, x, y, w, h);
                            crate::remote::wake();
                        },
                        ActiveStageOutput::Terminate(reason) => {
                            for frame in frames.drain(..) {
                                let _ = writer.write_all(&frame).await;
                            }
                            return match reason {
                                ironrdp::session::GracefulDisconnectReason::UserInitiated => Ok(()),
                                ironrdp::session::GracefulDisconnectReason::ServerInitiated => Err("The remote computer ended the session.".into()),
                                ironrdp::session::GracefulDisconnectReason::Other(text) => Err(format!("The remote computer ended the session: {text}")),
                            };
                        },
                        ActiveStageOutput::DeactivateAll => {
                            for frame in frames.drain(..) {
                                writer.write_all(&frame).await.map_err(lost)?;
                            }
                            let mut activation = activation_factory.create();
                            let mut buffer = ironrdp::core::WriteBuf::new();
                            loop {
                                let written = ironrdp_tokio::single_sequence_step_read(&mut reader, &mut activation, &mut buffer).await.map_err(|error| format!("The remote desktop could not change its screen: {error}"))?;
                                if written.size().is_some() {
                                    writer.write_all(buffer.filled()).await.map_err(lost)?;
                                }
                                if let ConnectionActivationState::Finalized { desktop_size, share_id, enable_server_pointer, pointer_software_rendering, static_channel_chunk_size, .. } = activation.connection_activation_state() {
                                    image = DecodedImage::new(PixelFormat::RgbA32, desktop_size.width, desktop_size.height);
                                    if !stage.reactivate(activation.io_channel_id(), activation.user_channel_id(), share_id, enable_server_pointer, pointer_software_rendering, static_channel_chunk_size) {
                                        return Err("The remote desktop could not change its screen.".into());
                                    }
                                    reset(screen, &image);
                                    crate::remote::wake();
                                    break;
                                }
                            }
                        },
                        _ => {},
                    }
                }
            },
            command = commands.recv() => {
                match command {
                    None | Some(Command::Close) => {
                        if let Ok(outputs) = stage.graceful_shutdown() {
                            for output in outputs {
                                if let ActiveStageOutput::ResponseFrame(frame) = output {
                                    let _ = writer.write_all(&frame).await;
                                }
                            }
                        }
                        return Ok(());
                    },
                    Some(Command::Input(input)) => {
                        let events = database.apply(operations(&input));
                        if !events.is_empty() {
                            if let Ok(outputs) = stage.process_fastpath_input(&mut image, &events) {
                                for output in outputs {
                                    if let ActiveStageOutput::ResponseFrame(frame) = output {
                                        frames.push(frame);
                                    }
                                }
                            }
                        }
                    },
                    Some(Command::Clipboard(text)) => {
                        local = Some(text);
                        offered = false;
                    },
                    Some(Command::Resize(w, h)) => pending_resize = Some((w, h)),
                }
            },
        }
        let ready = stage.display_control_ready().unwrap_or(false);
        if ready != resizable {
            resizable = ready;
            sink.send(Note::Resizable(ready));
        }
        if let (true, Some((w, h))) = (resizable, pending_resize) {
            pending_resize = None;
            if let Some(Ok(frame)) = stage.encode_resize(w, h, None, None) {
                frames.push(frame);
            }
        }
        frames.extend(clip_frames(&mut stage, &mut local, &mut offered, sink)?);
        for frame in frames {
            writer.write_all(&frame).await.map_err(lost)?;
        }
    }
}
