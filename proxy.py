

import asyncio
import binascii
import datetime
import ssl

LISTEN_HOST = "127.0.0.1"
LISTEN_PORT = 28443

UPSTREAM_HOST = "pebbleworlds.com"
UPSTREAM_PORT = 28443

DUMP_FILE = "packets.log"


def dump_packet(direction, data):
    timestamp = datetime.datetime.now().strftime("%H:%M:%S.%f")

    hex_data = binascii.hexlify(data).decode()
    ascii_data = "".join(
        chr(b) if 32 <= b < 127 else "." for b in data
    )

    with open(DUMP_FILE, "a") as f:
        f.write(f"\n[{timestamp}] {direction} ({len(data)} bytes)\n")

        for i in range(0, len(data), 16):
            chunk = data[i:i + 16]
            hex_part = " ".join(f"{b:02X}" for b in chunk)
            ascii_part = "".join(
                chr(b) if 32 <= b < 127 else "." for b in chunk
            )

            f.write(f"{i:08X}  {hex_part:<48}  {ascii_part}\n")


async def pipe(reader, writer, direction):
    try:
        while data := await reader.read(65536):
            dump_packet(direction, data)
            writer.write(data)
            await writer.drain()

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

        await asyncio.gather(
            pipe(client_reader, upstream_writer, "CLIENT -> SERVER"),
            pipe(upstream_reader, client_writer, "SERVER -> CLIENT"),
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


async def main():
    open(DUMP_FILE, "w").close()

    server = await asyncio.start_server(
        handle_client,
        LISTEN_HOST,
        LISTEN_PORT,
    )

    print(f"Listening on {LISTEN_HOST}:{LISTEN_PORT}")
    print(f"Upstream: {UPSTREAM_HOST}:{UPSTREAM_PORT}")
    print(f"Packet dump: {DUMP_FILE}")

    async with server:
        await server.serve_forever()


if __name__ == "__main__":
    asyncio.run(main())
