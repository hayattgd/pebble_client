#!/usr/bin/env python3
"""
Pebble Protocol MITM Proxy (TCP level)

Listens on 127.0.0.1:28443 and proxies TCP traffic to local fallback server.
Captures length-prefixed JSON frames both directions for protocol analysis.

Protocol framing: 4-byte big-endian length prefix + UTF-8 JSON (max 16KB)

Usage:
    python proxy_server.py &
    # Then run your Pebble client connecting to tls://127.0.1:28443
"""

import socket
import struct
from datetime import datetime


SERVER_ADDR = "127.0.0.1"
SERVER_PORT = 28080  # Fallback port for local testing
LOCAL_HOST = "127.0.0.1"
LOCAL_PORT = 28443

MAX_FRAME_SIZE = 16 * 1024  # 16KB max frame size


def parse_length_preamble(data: bytes) -> int | None:
    """Parse 4-byte big-endian length prefix."""
    if len(data) < 4:
        return None
    try:
        return int.from_bytes(data[:4], byteorder='big')
    except ValueError:
        return None


def serialize_length_preamble(length: int) -> bytes:
    """Serialize length as 4-byte big-endian."""
    return length.to_bytes(4, byteorder='big')


def handle_client(conn):
    """Handle a single client connection and proxy to upstream."""
    try:
        addr = conn.getsockname()
        print(f"\n[{addr}] Client connected")
        
        # Connect to upstream Pebble server
        upstream = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        upstream.connect((SERVER_ADDR, SERVER_PORT))
        addr = upstream.getsockname()
        print(f"Connected to upstream: {addr}")
        
        # Proxy in both directions
        while True:
            try:
                # Read from client
                client_data = conn.recv(MAX_FRAME_SIZE)
                if not client_data:
                    break
                
                # Parse frame from client
                if len(client_data) >= 4:
                    length = parse_length_preamble(client_data[:4])
                    if length is not None and len(client_data) == 4 + length:
                        payload = client_data[4:]
                        
                        # Forward to upstream with framing
                        try:
                            upstream.send(serialize_length_preamble(length) + payload)
                        except BrokenPipeError:
                            print("[CLIENT] Upstream disconnected")
                            break
                    else:
                        continue
                else:
                    continue
                
            except Exception as e:
                print(f"[CLIENT] Error reading: {e}")
                break
            
            try:
                # Read from upstream
                upstream_data = upstream.recv(MAX_FRAME_SIZE)
                if not upstream_data:
                    break
                
                # Parse frame from upstream
                if len(upstream_data) >= 4:
                    length = parse_length_preamble(upstream_data[:4])
                    if length is not None and len(upstream_data) == 4 + length:
                        payload = upstream_data[4:]
                        
                        # Forward to client with framing
                        try:
                            conn.send(serialize_length_preamble(length) + payload)
                        except BrokenPipeError:
                            print("[CLIENT] Client disconnected")
                            break
                    else:
                        continue
                else:
                    continue
                    
            except Exception as e:
                print(f"[UPSTREAM] Error reading: {e}")
                break
        
        conn.close()
    except Exception as e:
        print(f"[ERROR] Client handler error: {e}")


def main():
    """Main proxy server loop."""
    print("=" * 60)
    print("Pebble Protocol MITM Proxy")
    print("=" * 60)
    print(f"Listening on: {LOCAL_HOST}:{LOCAL_PORT}")
    print(f"Upstream target: {SERVER_ADDR}:{SERVER_PORT}")
    print("Protocol framing: 4-byte BE length + UTF-8 JSON (max 16KB)")
    print("Connect your client to: tls://127.0.0.1:28443")
    print("=" * 60)
    
    server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    server.bind((LOCAL_HOST, LOCAL_PORT))
    server.listen(5)
    
    print("Server started and listening...")
    print("-" * 60)
    
    while True:
        try:
            client_sock, addr = server.accept()
            handle_client(client_sock)
        except Exception as e:
            if "accept" in str(e).lower():
                print(f"Accept error (expected): {e}")


if __name__ == "__main__":
    main()
