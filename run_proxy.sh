#!/bin/bash
# Run MITM proxy for Pebble protocol analysis using socat

echo "Starting Pebble Protocol Proxy..."
echo "================================"
echo ""
echo "This will:"
echo "  - Listen on 127.0.0.1:28443 (TCP/TLS bridge)"
echo "  - Forward to pebbleworlds.com:28443 via TLS"
echo "  - Log frames in the format:"
echo "      [IN]  size bytes + JSON payload"
echo "      [DOWN] size bytes + JSON payload"
echo ""
echo "Connect your Pebble client to: tls://127.0.0.1:28443"
echo ""
echo "Press Ctrl+C to stop."
echo ""

# Start Python proxy server in background
python3 /home/hayattgd/Development/Rust/pebble_client/proxy_server.py &
PROXY_PID=$!

echo "[OK] Proxy server started (PID: $PROXY_PID)"

# Keep running until interrupted
wait $PROXY_PID
