use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::time::Instant;

use anyhow::{Context, bail};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::{Value, json};

use crate::inventory::Inventory;
use crate::protocol::codec::PacketCodec;

use super::wire::{
    CHAT_LOOK, ProgressBuffer, ProgressOutcome, chat_packet, edit_packet, pose_packet, translate,
};
use super::{
    HANDSHAKE_READ_TIMEOUT, NetCommand, NetEvent, PING_INTERVAL, RealmBounds, SERVER_HOST,
    SERVER_PORT, WRITE_TIMEOUT,
};

pub(crate) type LiveStream = StreamOwned<ClientConnection, TcpStream>;

pub(crate) fn tls_connect() -> anyhow::Result<LiveStream> {
    let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots)
    .with_no_client_auth();

    let tcp = TcpStream::connect((SERVER_HOST, SERVER_PORT)).context("connecting to server")?;
    tcp.set_read_timeout(Some(HANDSHAKE_READ_TIMEOUT))?;
    tcp.set_write_timeout(Some(WRITE_TIMEOUT))?;

    let server_name = SERVER_HOST.to_owned().try_into()?;
    let connection = ClientConnection::new(Arc::new(config), server_name)?;
    Ok(StreamOwned::new(connection, tcp))
}

pub(crate) fn send(stream: &mut LiveStream, packet: &Value) -> anyhow::Result<()> {
    let encoded = PacketCodec::encode(packet).map_err(|err| anyhow::anyhow!("{err:?}"))?;
    // `write_all` can surface WouldBlock while rustls reads handshake or
    // key-update data internally; retry until the deadline.
    let deadline = Instant::now() + WRITE_TIMEOUT;
    loop {
        match stream.write_all(&encoded) {
            Ok(()) => return Ok(()),
            Err(err) if is_timeout(&err) => {
                if Instant::now() >= deadline {
                    return Err(err).context("sending packet");
                }
            }
            Err(err) => return Err(err).context("sending packet"),
        }
    }
}

pub(crate) fn is_timeout(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
    )
}

pub(crate) struct Worker {
    /// Realm for outbound requests; refreshed from the server's `joined` echo.
    pub(crate) realm: Value,
    /// Our player id, used to build the `home` realm object for `/dim home`.
    pub(crate) player_id: String,
    pub(crate) joined: bool,
    /// Coordinate bounds of the joined realm (supplied by the caller).
    pub(crate) bounds: RealmBounds,
    /// `progress` pages accumulated across reads.
    pub(crate) progress: ProgressBuffer,
}

impl Worker {
    pub(crate) fn run(
        mut self,
        mut stream: LiveStream,
        mut codec: PacketCodec,
        commands: Receiver<NetCommand>,
        events: Sender<NetEvent>,
    ) {
        match self.session(&mut stream, &mut codec, &commands, &events) {
            Ok(()) => {}
            Err(err) => {
                let _ = events.send(NetEvent::Disconnected(format!("{err:#}")));
            }
        }
    }

    fn session(
        &mut self,
        stream: &mut LiveStream,
        codec: &mut PacketCodec,
        commands: &Receiver<NetCommand>,
        events: &Sender<NetEvent>,
    ) -> anyhow::Result<()> {
        let mut buffer = [0u8; 16 * 1024];
        let mut ping_nonce = 0u64;
        let mut last_ping = Instant::now();

        loop {
            // Outbound: drain everything the game has queued.
            loop {
                match commands.try_recv() {
                    Ok(NetCommand::Edit { position, state }) => {
                        if self.joined {
                            // y outside the realm's cap has no wire
                            // representation; drop the upload rather than
                            // sending it to a different cell.
                            if let Some(wire) = self.bounds.to_wire(position) {
                                send(stream, &edit_packet(&self.realm, wire, state))?;
                            }
                        }
                    }
                    Ok(NetCommand::Pose {
                        position,
                        yaw,
                        motion,
                    }) => {
                        if self.joined {
                            let wire = self.bounds.pose_to_wire(position);
                            send(stream, &pose_packet(wire, yaw, motion))?;
                        }
                    }
                    Ok(NetCommand::Chat { text }) => {
                        // Chat works in the lobby realm too, so this is not
                        // gated on `joined`.
                        send(stream, &chat_packet(&text, CHAT_LOOK))?;
                    }
                    Ok(NetCommand::Raw(packet)) => {
                        // Verbatim packet from a Lua mod; already validated as
                        // a JSON object by `pebble.send_packet`.
                        send(stream, &packet)?;
                    }
                    Ok(NetCommand::JoinRealm(realm)) => {
                        let wire = realm.packet(&self.player_id);
                        send(stream, &json!({ "type": "join", "realm": wire }))?;
                        self.realm = wire;
                        // Wait for the new `joined` before sending poses.
                        self.joined = false;
                    }
                    Ok(NetCommand::JoinRealmKey(key)) => {
                        let wire = json!({ "kind": "dimension", "key": key });
                        send(stream, &json!({ "type": "join", "realm": wire }))?;
                        self.realm = wire;
                        self.joined = false;
                    }
                    Ok(NetCommand::RequestProgress) => {
                        send(stream, &json!({ "type": "get_progress" }))?;
                    }
                    Ok(NetCommand::Leave) | Ok(NetCommand::Shutdown) => {
                        let _ = send(stream, &json!({ "type": "leaving", "why": "title" }));
                        return Ok(());
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        // The game dropped its handle: this is a shutdown.
                        let _ = send(stream, &json!({ "type": "leaving", "why": "title" }));
                        return Ok(());
                    }
                }
            }

            // Inbound: one read, then drain every complete frame.
            match stream.read(&mut buffer) {
                Ok(0) => bail!("server closed the connection"),
                Ok(read) => codec.feed(&buffer[..read]),
                Err(err) if is_timeout(&err) => {}
                Err(err) => return Err(err).context("reading from server"),
            }
            while let Some(packet) = codec
                .decode::<Value>()
                .map_err(|err| anyhow::anyhow!("{err:?}"))?
            {
                self.on_packet(&packet, stream, events)?;
            }

            // Keepalive. Captured clients ping well under this interval;
            // five seconds of idle is safe and cheap.
            if last_ping.elapsed() >= PING_INTERVAL {
                ping_nonce = ping_nonce.wrapping_add(1);
                send(stream, &json!({ "type": "ping", "nonce": ping_nonce }))?;
                last_ping = Instant::now();
            }
        }
    }

    fn on_packet(
        &mut self,
        packet: &Value,
        stream: &mut LiveStream,
        events: &Sender<NetEvent>,
    ) -> anyhow::Result<()> {
        match packet["type"].as_str() {
            Some("joined") => {
                if let Some(realm) = packet.get("realm") {
                    self.realm = realm.clone();
                }
                self.joined = true;
                send(
                    stream,
                    &json!({ "type": "get_block_snapshot", "realm": self.realm }),
                )?;
                // The official client also asks for its profile around this
                // point; the pages carry the inventory (PROTOCOL.md).
                send(stream, &json!({ "type": "get_progress" }))?;
                if let Some(event) = translate(packet, self.bounds) {
                    let _ = events.send(event);
                }
            }
            Some("progress") => {
                let event = match self.progress.push(packet) {
                    ProgressOutcome::Pending => return Ok(()),
                    ProgressOutcome::Empty => NetEvent::InventoryEmpty,
                    ProgressOutcome::Complete(Ok(profile)) => {
                        match Inventory::from_profile(&profile) {
                            Some(inventory) => NetEvent::Inventory(inventory),
                            None => NetEvent::Error(
                                "progress profile carries no inventory object".to_owned(),
                            ),
                        }
                    }
                    ProgressOutcome::Complete(Err(err)) => {
                        NetEvent::Error(format!("progress decode failed: {err}"))
                    }
                };
                let _ = events.send(event);
            }
            Some("update_required") => {
                bail!("server requires another build: {packet}")
            }
            _ => {
                if let Some(event) = translate(packet, self.bounds) {
                    let _ = events.send(event);
                }
            }
        }
        Ok(())
    }
}
