#!/usr/bin/env python3
"""MITM recorder for Pebble with a client-side game-mode override.

Usage:  python3 tools/proxy.py [options]
Then:   PEBBLE_SERVER=127.0.0.1:28443 Pebble.exe   (no tls:// scheme)

Plain TCP on 127.0.0.1:28443, TLS to the real server. Every frame that
crosses the wire is written to the output stream (stdout by default, or
``--output FILE``) as a hex dump (same format as before, so
tools/parse_log.py keeps working) and the JSON payloads are inspected:

- after each ``welcome``/``joined`` it injects ``{"type":"operator",
  "op":true}`` plus the forced ``game_mode``;
- C->S ``set_game_mode`` and chat commands ``/creative``, ``/survival``,
  ``/spectator``, ``/gamemode <mode>``, ``/gm <mode>`` are eaten and
  answered with a ``game_mode`` frame (the server never sees them);
  use ``--no-swallow-commands`` to let chat commands through
- every S->C ``game_mode`` is rewritten to the forced mode, and
  ``operator op:false`` becomes ``op:true``;
- with ``--extract-token`` the proxy writes the welcome's ``reconnect``
  token to ``reconnect_token`` (override with ``--reconnect-token``) and
  exits, without injecting operator/game_mode.

The initial mode comes from ``--force-mode`` (creative|survival|spectator,
default creative; ``off`` = don't rewrite or inject game_mode, though the
commands above still switch forcing on for the session).

Use ``--eat-save-progress`` to swallow C->S ``save_progress`` frames:
the server has been answering them with ``progress_rejected: invalid
account checkpoint`` on a retry loop (2026-12-14), and a client that never
saves is fine — our Rust client never sends it either. Local profile files
are untouched; only the upload is dropped.

``--json`` emits captured frames as one JSON object per line instead of
the hex dump (and action logs as JSON lines on stderr). Action logs always
go to stderr; the output stream only ever contains what actually hit the
wire. Every option falls back to its old environment variable when not
passed on the command line.
"""
import argparse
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

MODES = ("creative", "survival", "spectator")

DEFAULT_DUMP_FILE = "-"  # stdout

# Set from argparse in main(); kept global so packet transforms can use them.
EAT_SAVE_PROGRESS = False
SWALLOW_COMMANDS = True
EXTRACT_RECONNECT = False
RECONNECT_TOKEN_FILE = "./reconnect_token"
FORCED_MODE = "creative"
JSON_OUTPUT = False
OUTPUT_STREAM = sys.stdout


def env_flag(name):
    return os.environ.get(name, "") == "1"


def log(msg):
    stamp = datetime.datetime.now().strftime("%H:%M:%S.%f")[:-3]
    if JSON_OUTPUT:
        record = {"time": stamp, "event": "log", "message": msg}
        print(json.dumps(record, separators=(",", ":")), file=sys.stderr, flush=True)
    else:
        print(f"[{stamp}] {msg}", file=sys.stderr, flush=True)


def write_output(text):
    OUTPUT_STREAM.write(text)
    OUTPUT_STREAM.flush()


def dump_packet(direction, data):
    if JSON_OUTPUT:
        return
    timestamp = datetime.datetime.now().strftime("%H:%M:%S.%f")

    lines = [f"\n[{timestamp}] {direction} ({len(data)} bytes)\n"]
    for i in range(0, len(data), 16):
        chunk = data[i:i + 16]
        hex_part = " ".join(f"{b:02X}" for b in chunk)
        ascii_part = "".join(
            chr(b) if 32 <= b < 127 else "." for b in chunk
        )
        lines.append(f"{i:08X}  {hex_part:<48}  {ascii_part}\n")
    write_output("".join(lines))


def dump_json_payload(direction, payload):
    timestamp = datetime.datetime.now().strftime("%H:%M:%S.%f")
    rec = {"dir": direction, "ts": timestamp, "len": len(payload)}
    try:
        rec["json"] = json.loads(payload)
    except (ValueError, UnicodeDecodeError):
        rec["raw_hex"] = payload.hex()
    write_output(json.dumps(rec, separators=(",", ":")) + "\n")


def dump_incomplete(direction, data):
    if not data:
        return
    if JSON_OUTPUT:
        timestamp = datetime.datetime.now().strftime("%H:%M:%S.%f")
        rec = {
            "dir": direction,
            "ts": timestamp,
            "len": len(data),
            "incomplete_hex": data.hex(),
        }
        write_output(json.dumps(rec, separators=(",", ":")) + "\n")
    else:
        dump_packet(direction, data)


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
    """Write the S->C `reconnect` token and exit (--extract-token)."""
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
    OUTPUT_STREAM.flush()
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
        log("save_progress eaten (--eat-save-progress)")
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
                    if JSON_OUTPUT:
                        for p in replies:
                            dump_json_payload(reply_direction, p)
                    else:
                        dump_packet(reply_direction, out)
                    reply_writer.write(out)
                    await reply_writer.drain()
                if forward:
                    out = b"".join(frame(p) for p in forward)
                    if JSON_OUTPUT:
                        for p in forward:
                            dump_json_payload(direction, p)
                    else:
                        dump_packet(direction, out)
                    writer.write(out)
                    await writer.drain()
        if buf:  # connection died mid-frame: keep the partial bytes for the log
            dump_incomplete(direction, bytes(buf))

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
        log(f"Connection error: {e}")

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


def parse_args(argv=None):
    parser = argparse.ArgumentParser(
        description=__doc__,
        formatter_class=argparse.RawDescriptionHelpFormatter,
    )
    parser.add_argument(
        "--force-mode",
        choices=("creative", "survival", "spectator", "off"),
        default=None,
        help="initial forced game mode (default: creative; env PEBBLE_FORCE_MODE)",
    )
    parser.add_argument(
        "--swallow-commands",
        action=argparse.BooleanOptionalAction,
        default=None,
        help="eat /creative, /gamemode, ... chat commands locally "
             "(default: on; env PEBBLE_SWALLOW_COMMANDS=0 disables)",
    )
    parser.add_argument(
        "--eat-save-progress",
        action=argparse.BooleanOptionalAction,
        default=None,
        help="drop C->S save_progress frames (env PEBBLE_EAT_SAVE_PROGRESS=1)",
    )
    parser.add_argument(
        "--extract-token",
        action=argparse.BooleanOptionalAction,
        default=None,
        help="save the welcome's reconnect token and exit "
             "(env PEBBLE_EXTRACT_TOKEN=1)",
    )
    parser.add_argument(
        "--reconnect-token",
        metavar="FILE",
        default=None,
        help="where --extract-token writes the token "
             "(default: ./reconnect_token; env RECONNECT_TOKEN)",
    )
    parser.add_argument(
        "-o", "--output",
        metavar="FILE",
        default=DEFAULT_DUMP_FILE,
        help="packet output destination ('-' for stdout, the default)",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="emit captured frames as JSON lines instead of a hex dump",
    )
    args = parser.parse_args(argv)

    if args.force_mode is None:
        mode = os.environ.get("PEBBLE_FORCE_MODE", "creative").strip().lower()
        if mode != "off" and mode not in MODES:
            print(f"unknown PEBBLE_FORCE_MODE={mode!r}, using creative",
                  file=sys.stderr)
            mode = "creative"
        args.force_mode = mode

    if args.swallow_commands is None:
        args.swallow_commands = (
            os.environ.get("PEBBLE_SWALLOW_COMMANDS", "1").strip().lower()
            not in ("0", "false", "no")
        )
    if args.eat_save_progress is None:
        args.eat_save_progress = env_flag("PEBBLE_EAT_SAVE_PROGRESS")
    if args.extract_token is None:
        args.extract_token = env_flag("PEBBLE_EXTRACT_TOKEN")
    if args.reconnect_token is None:
        args.reconnect_token = os.environ.get("RECONNECT_TOKEN", "./reconnect_token")
    return args


async def main(argv=None):
    global EAT_SAVE_PROGRESS, SWALLOW_COMMANDS, EXTRACT_RECONNECT
    global RECONNECT_TOKEN_FILE, FORCED_MODE, JSON_OUTPUT, OUTPUT_STREAM

    args = parse_args(argv)
    EAT_SAVE_PROGRESS = args.eat_save_progress
    SWALLOW_COMMANDS = args.swallow_commands
    EXTRACT_RECONNECT = args.extract_token
    RECONNECT_TOKEN_FILE = args.reconnect_token
    FORCED_MODE = args.force_mode
    JSON_OUTPUT = args.json

    if args.output == "-":
        OUTPUT_STREAM = sys.stdout
    else:
        directory = os.path.dirname(args.output)
        if directory:
            os.makedirs(directory, exist_ok=True)
        OUTPUT_STREAM = open(args.output, "w")
    if not JSON_OUTPUT:
        write_output(f"# force mode: {FORCED_MODE}\n")

    if EXTRACT_RECONNECT:
        log(f"--extract-token: will save the S->C token to "
            f"{RECONNECT_TOKEN_FILE} and exit")

    server = await asyncio.start_server(
        handle_client,
        LISTEN_HOST,
        LISTEN_PORT,
    )

    log(f"Listening on {LISTEN_HOST}:{LISTEN_PORT}")
    log(f"Upstream: {UPSTREAM_HOST}:{UPSTREAM_PORT}")
    log(f"Forced game mode: {FORCED_MODE} (--force-mode to change)")
    log(f"Packet output: {'stdout' if args.output == '-' else args.output}"
        + (" (JSON lines)" if JSON_OUTPUT else ""))
    if EXTRACT_RECONNECT:
        log(f"Extract token: yes ({RECONNECT_TOKEN_FILE})")

    try:
        async with server:
            await server.serve_forever()
    finally:
        if args.output != "-":
            OUTPUT_STREAM.close()


if __name__ == "__main__":
    asyncio.run(main())
