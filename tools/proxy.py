#!/usr/bin/env python3
"""MITM recorder for Pebble with a client-side game-mode override.

Usage:  python3 tools/proxy.py
Then:   PEBBLE_SERVER=127.0.0.1:28443 Pebble.exe   (no tls:// scheme)

Plain TCP on 127.0.0.1:28443, TLS to the real server. Every frame that
crosses the wire is hex-dumped to packets.log (same format as before, so
tools/parse_log.py keeps working) and the JSON payloads are inspected:

- after each ``welcome``/``joined`` it injects ``{"type":"operator",
  "op":true}`` plus the forced ``game_mode``;
- C->S ``set_game_mode`` and chat commands ``/creative``, ``/survival``,
  ``/spectator``, ``/gamemode <mode>``, ``/gm <mode>`` are eaten and
  answered with a ``game_mode`` frame (the server never sees them);
  set ``PEBBLE_SWALLOW_COMMANDS=0`` to let chat commands through
- every S->C ``game_mode`` is rewritten to the forced mode, and
  ``operator op:false`` becomes ``op:true``;
- with ``PEBBLE_EXTRACT_TOKEN=1`` the proxy writes the welcome's
  ``reconnect`` token to ``reconnect_token`` (override with
  ``RECONNECT_TOKEN``) and exits, without injecting operator/game_mode.

The initial mode comes from PEBBLE_FORCE_MODE (creative|survival|spectator,
default creative; ``off`` = don't rewrite or inject game_mode, though the
commands above still switch forcing on for the session).

Set PEBBLE_EAT_SAVE_PROGRESS=1 to swallow C->S ``save_progress`` frames:
the server has been answering them with ``progress_rejected: invalid
account checkpoint`` on a retry loop (2026-12-14), and a client that never
saves is fine — our Rust client never sends it either. Local profile files
are untouched; only the upload is dropped.

Actions are printed to stdout; packets.log only ever contains what actually
hit the wire.
"""
import asyncio
import binascii
import datetime
import json
import os
import ssl
import struct
import sys

LISTEN_HOST = "127.0.0.1"
LISTEN_PORT = 28443

UPSTREAM_HOST = "pebbleworlds.com"
UPSTREAM_PORT = 28443

DUMP_FILE = "packets.log"

MODES = ("creative", "survival", "spectator")

EAT_SAVE_PROGRESS = os.environ.get("PEBBLE_EAT_SAVE_PROGRESS", "") == "1"

# PEBBLE_SWALLOW_COMMANDS=1 (default): eat chat commands like /creative.
# Set to 0 to let them through to the server (for capturing their true shape).
SWALLOW_COMMANDS = os.environ.get("PEBBLE_SWALLOW_COMMANDS", "1").strip().lower() not in ("0", "false", "no")

# PEBBLE_EXTRACT_TOKEN=1: capture the S->C reconnect token, save it, exit.
EXTRACT_RECONNECT = os.environ.get("PEBBLE_EXTRACT_TOKEN", "") == "1"
RECONNECT_TOKEN_FILE = os.environ.get("RECONNECT_TOKEN", "./reconnect_token")

FORCED_MODE = os.environ.get("PEBBLE_FORCE_MODE", "creative").strip().lower()
if FORCED_MODE != "off" and FORCED_MODE not in MODES:
    print(f"unknown PEBBLE_FORCE_MODE={FORCED_MODE!r}, using creative")
    FORCED_MODE = "creative"


def log(msg):
    stamp = datetime.datetime.now().strftime("%H:%M:%S.%f")[:-3]
    print(f"[{stamp}] {msg}", flush=True)


def dump_packet(direction, data):
    timestamp = datetime.datetime.now().strftime("%H:%M:%S.%f")

    with open(DUMP_FILE, "a") as f:
        f.write(f"\n[{timestamp}] {direction} ({len(data)} bytes)\n")

        for i in range(0, len(data), 16):
            chunk = data[i:i + 16]
            hex_part = " ".join(f"{b:02X}" for b in chunk)
            ascii_part = "".join(
                chr(b) if 32 <= b < 127 else "." for b in chunk
            )

            f.write(f"{i:08X}  {hex_part:<48}  {ascii_part}\n")


def frame(payload):
    """Length-prefix a payload the way the wire does."""
    return struct.pack(">I", len(payload)) + payload


def game_mode_frame(mode):
    return json.dumps(
        {"type": "game_mode", "mode": mode}, separators=(",", ":")
    ).encode()


def operator_frame():
    return json.dumps({"type": "operator", "op": True}, separators=(",", ":")).encode()


def save_reconnect_token(token):
    """Write the S->C `reconnect` token and exit (PEBBLE_EXTRACT_TOKEN=1)."""
    directory = os.path.dirname(RECONNECT_TOKEN_FILE)
    try:
        if directory:
            os.makedirs(directory, exist_ok=True)
        with open(RECONNECT_TOKEN_FILE, "w") as f:
            f.write(token + "\n")
    except OSError as e:
        print(f"error writing token file: {e}", file=sys.stderr)
        return
    log(f"reconnect token written to {RECONNECT_TOKEN_FILE}; exiting")
    sys.stdout.flush()
    sys.stderr.flush()
    os._exit(0)


def mode_from_command(text):
    """`/creative`, `/gamemode creative`, `/gm c` -> mode name, else None."""
    parts = text.strip().split()
    if not parts:
        return None
    cmd = parts[0].lstrip("/").lower()
    if cmd in MODES:
        return cmd
    if cmd in ("gamemode", "gm") and len(parts) >= 2:
        arg = parts[1].lower()
        if arg in MODES:
            return arg
        for mode in MODES:  # short form: /gm c
            if mode.startswith(arg):
                return mode
    return None


def client_to_server(payload):
    """C->S transform. Returns (frames_to_upstream, frames_to_client)."""
    global FORCED_MODE
    try:
        msg = json.loads(payload)
    except (ValueError, UnicodeDecodeError):
        return [payload], []
    if not isinstance(msg, dict):
        return [payload], []

    if msg.get("type") == "save_progress" and EAT_SAVE_PROGRESS:
        log("save_progress eaten (PEBBLE_EAT_SAVE_PROGRESS=1)")
        return [], []

    mode = None
    if msg.get("type") == "set_game_mode":
        if isinstance(msg.get("mode"), str):
            mode = msg["mode"]
    elif SWALLOW_COMMANDS:
        text = msg.get("text")
        if isinstance(text, str) and text.lstrip().startswith("/"):
            mode = mode_from_command(text)

    if mode in MODES:
        FORCED_MODE = mode
        log(f"mode command {mode!r} eaten, answered with game_mode")
        return [], [game_mode_frame(mode)]

    return [payload], []


def server_to_client(payload):
    """S->C transform. Returns (frames_to_client, frames_to_upstream)."""
    global FORCED_MODE
    try:
        msg = json.loads(payload)
    except (ValueError, UnicodeDecodeError):
        return [payload], []
    if not isinstance(msg, dict):
        return [payload], []

    kind = msg.get("type")
    if kind == "game_mode" and FORCED_MODE != "off" and msg.get("mode") != FORCED_MODE:
        log(f"server game_mode {msg.get('mode')!r} -> {FORCED_MODE!r}")
        return [game_mode_frame(FORCED_MODE)], []
    if kind == "operator" and msg.get("op") is False:
        log("server operator op:false -> op:true")
        return [operator_frame()], []
    if kind in ("welcome", "joined") and EXTRACT_RECONNECT:
        token = msg.get("reconnect")
        if isinstance(token, str) and token:
            save_reconnect_token(token)
        else:
            log(f"{kind} carried no reconnect token; still forwarding")
        return [payload], []
    if kind in ("welcome", "joined"):
        out = [payload, operator_frame()]
        if FORCED_MODE != "off":
            out.append(game_mode_frame(FORCED_MODE))
            log(f"injected operator + game_mode {FORCED_MODE} after {kind}")
        else:
            log(f"injected operator after {kind}")
        return out, []
    return [payload], []


async def pump(reader, writer, reply_writer, transform, direction, reply_direction):
    """Forward length-prefixed frames through `transform`, dumping the wire.

    `transform(payload)` returns (forward_list, reply_list): forward frames
    go to `writer` in `direction`, reply frames to `reply_writer` in
    `reply_direction`. An empty forward list swallows the frame.
    """
    buf = bytearray()
    try:
        while data := await reader.read(65536):
            buf += data
            while len(buf) >= 4:
                (length,) = struct.unpack_from(">I", buf)
                if len(buf) < 4 + length:
                    break
                payload = bytes(buf[4:4 + length])
                del buf[:4 + length]

                forward, replies = transform(payload)
                if replies:
                    out = b"".join(frame(p) for p in replies)
                    dump_packet(reply_direction, out)
                    reply_writer.write(out)
                    await reply_writer.drain()
                if forward:
                    out = b"".join(frame(p) for p in forward)
                    dump_packet(direction, out)
                    writer.write(out)
                    await writer.drain()
        if buf:  # connection died mid-frame: keep the partial bytes for the log
            dump_packet(direction, bytes(buf))

    except (ConnectionError, asyncio.CancelledError):
        pass

    finally:
        writer.close()


async def handle_client(client_reader, client_writer):
    upstream_writer = None

    try:
        upstream_reader, upstream_writer = await asyncio.open_connection(
            UPSTREAM_HOST,
            UPSTREAM_PORT,
            ssl=ssl.create_default_context(),
            server_hostname=UPSTREAM_HOST,
        )
        log(f"client connected, upstream {UPSTREAM_HOST}:{UPSTREAM_PORT}")

        await asyncio.gather(
            pump(
                client_reader, upstream_writer, client_writer,
                client_to_server, "CLIENT -> SERVER", "SERVER -> CLIENT",
            ),
            pump(
                upstream_reader, client_writer, upstream_writer,
                server_to_client, "SERVER -> CLIENT", "CLIENT -> SERVER",
            ),
        )

    except Exception as e:
        print(f"Connection error: {e}")

    finally:
        client_writer.close()

        if upstream_writer:
            upstream_writer.close()

        await asyncio.gather(
            client_writer.wait_closed(),
            upstream_writer.wait_closed() if upstream_writer else asyncio.sleep(0),
            return_exceptions=True,
        )
        log("client disconnected")


async def main():
    if EXTRACT_RECONNECT:
        log(f"PEBBLE_EXTRACT_TOKEN=1: will save the S->C token to {RECONNECT_TOKEN_FILE} and exit")

    open(DUMP_FILE, "w").close()
    with open(DUMP_FILE, "a") as f:
        f.write(f"# force mode: {FORCED_MODE}\n")

    server = await asyncio.start_server(
        handle_client,
        LISTEN_HOST,
        LISTEN_PORT,
    )

    print(f"Listening on {LISTEN_HOST}:{LISTEN_PORT}")
    print(f"Upstream: {UPSTREAM_HOST}:{UPSTREAM_PORT}")
    print(f"Forced game mode: {FORCED_MODE} (PEBBLE_FORCE_MODE to change)")
    print(f"Packet dump: {DUMP_FILE}")
    if EXTRACT_RECONNECT:
        print(f"Extract token: yes ({RECONNECT_TOKEN_FILE})")

    async with server:
        await server.serve_forever()


if __name__ == "__main__":
    asyncio.run(main())
