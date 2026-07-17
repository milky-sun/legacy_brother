#!/usr/bin/env python3
"""TLS 中継（implement/12・N2 用）: localhost:8443 への TCP を実サーバ:443 へ素通しする。

実機は Wi-Fi 不可のため adb reverse tcp:8443 tcp:8443 と組み合わせて使う。
TLS はエンドツーエンド（実機の rustls ⇔ 実サーバ）で張られ、本スクリプトは
暗号化済みバイト列を転送するだけ（検証の主体は実機側コード）。
"""
import socket
import sys
import threading

TARGET_HOST = sys.argv[1] if len(sys.argv) > 1 else "letsencrypt.org"
TARGET_PORT = 443
LISTEN_PORT = 8443


def pump(src: socket.socket, dst: socket.socket) -> None:
    try:
        while True:
            data = src.recv(65536)
            if not data:
                break
            dst.sendall(data)
    except OSError:
        pass
    finally:
        try:
            dst.shutdown(socket.SHUT_WR)
        except OSError:
            pass


def handle(client: socket.socket, peer) -> None:
    try:
        upstream = socket.create_connection((TARGET_HOST, TARGET_PORT), timeout=15)
    except OSError as e:
        print(f"[relay] upstream connect failed: {e}", flush=True)
        client.close()
        return
    print(f"[relay] {peer} -> {TARGET_HOST}:{TARGET_PORT}", flush=True)
    t = threading.Thread(target=pump, args=(upstream, client), daemon=True)
    t.start()
    pump(client, upstream)
    t.join(timeout=30)
    client.close()
    upstream.close()


def main() -> None:
    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", LISTEN_PORT))
    srv.listen(4)
    print(f"[relay] listening 127.0.0.1:{LISTEN_PORT} -> {TARGET_HOST}:{TARGET_PORT}", flush=True)
    while True:
        client, peer = srv.accept()
        threading.Thread(target=handle, args=(client, peer), daemon=True).start()


if __name__ == "__main__":
    main()
