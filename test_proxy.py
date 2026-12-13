#!/usr/bin/env python3
"""
Simple client simulator for testing Pebble TCP proxy.
Sends test messages with the expected framing format.
Protocol: 4-byte big-endian length + UTF-8 JSON
"""

import socket
import json
import time
import sys

# Our TCP proxy is running on this server
PROXY_HOST = "127.0.0.1"
PROXY_PORT = 28443

# Upstream Pebble server address
PEBBLE_HOST = "pebbleworlds.com"
PEBBLE_PORT = 28443


def create_framed_message(payload: str) -> bytes:
    """Create a length-prefixed frame."""
    data = json.dumps(payload).encode('utf-8')
    length = len(data)
    return (length.to_bytes(4, byteorder='big') + data)


async def send_frame(conn: socket.socket, payload: dict) -> bool:
    """Send a single framed message to the proxy."""
    try:
        frame = create_framed_message(payload)
        conn.sendall(frame)
        print(f"[SENT] {json.dumps(payload)}")
        return True
    except Exception as e:
        print(f"[ERROR] Send error: {e}")
        return False


async def recv_frame(conn: socket.socket) -> tuple:
    """Receive and parse a single framed message from the proxy."""
    try:
        # Read length prefix (4 bytes)
        data = b''
        while len(data) < 4:
            chunk = conn.recv(4)
            if not chunk:
                return None, "Connection closed"
            data += chunk
        
        if not data:
            return None, "No data"
        
        # Parse length
        length = int.from_bytes(data[:4], byteorder='big')
        
        # Read payload matching the declared length
        payload_data = b''
        received = 0
        while received < length:
            chunk = conn.recv(length - received)
            if not chunk:
                return None, "Connection closed"
            payload_data += chunk
            received += len(chunk)
        
        return (length, payload_data.decode('utf-8'))
    except Exception as e:
        print(f"[ERROR] Receive error: {e}")
        return None, str(e)


async def main():
    """Main loop sending test traffic."""
    print("Connecting to proxy on {}".format(PROXY_HOST))
    
    try:
        # Connect to our TCP proxy (no TLS for now)
        conn = socket.create_connection((PROXY_HOST, PROXY_PORT), timeout=5)
        print("[OK] Connected to proxy")
        
        # Test 1: Send invite-like token
        print("\n--- Test: Sending invite token ---")
        success = await send_frame(conn, {
            "type": "auth",
            "token": "pb_0" + "a" * 63,  # Format: pb_<64 hex chars>
            "action": "invite"
        })
        
        if not success:
            return
        
        # Receive response
        length, msg = await recv_frame(conn)
        if length and msg:
            print(f"[RECV] {length} bytes: {json.dumps(json.loads(msg), indent=2)}")
        else:
            print("[RECV] No response or error")
        
        # Test 2: Send heartbeat
        print("\n--- Test: Sending heartbeat ---")
        success = await send_frame(conn, {
            "type": "heartbeat",
            "timestamp": int(time.time() * 1000),
            "client_info": {
                "version": "0.1.0",
                "platform": "linux"
            }
        })
        
        if not success:
            return
        
        # Receive response  
        length, msg = await recv_frame(conn)
        if length and msg:
            print(f"[RECV] {length} bytes: {json.dumps(json.loads(msg), indent=2)}")
        else:
            print("[RECV] No response or error")
        
    except ConnectionRefusedError:
        print("\n[ERROR] Proxy connection refused - is it running?")
        sys.exit(1)
    except Exception as e:
        print(f"\n[ERROR] {e}")


if __name__ == "__main__":
    import asyncio
    asyncio.run(main())
