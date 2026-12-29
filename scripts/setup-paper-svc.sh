#!/usr/bin/env bash
set -euo pipefail

# Helper script to prepare a local Paper + Simple Voice Chat test server directory.
# Pin Paper & Simple Voice Chat versions to match Azalea's Minecraft version (26.4.1).

SERVER_DIR="${1:-./test-server}"
mkdir -p "$SERVER_DIR/plugins"

cat <<'EOF' > "$SERVER_DIR/README.txt"
Letakkan jar server Paper yang cocok dengan Minecraft 26.4.1 di folder ini sebagai server.jar,
dan letakkan plugin Simple Voice Chat 2.6.x (compatibility version 20) di folder plugins/.

Catatan:
1. Set eula=true di eula.txt (hanya untuk server uji milik Anda sendiri).
2. Di server.properties: set online-mode=false untuk uji offline lokal.
3. Di plugins/voicechat/voicechat-server.properties: pastikan port=24454 dan voice_host=127.0.0.1.
4. Jalankan server dengan: java -Xmx2G -jar server.jar nogui
EOF

echo "Folder server uji siap di: $SERVER_DIR"
cat "$SERVER_DIR/README.txt"
