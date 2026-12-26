"""Regression tests for the browser-login / infinite-loading fixes.

Runs on Linux too: Windows-only backend modules are stubbed before import.
"""
import socket
import sys
import threading
import types
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))

_clash = types.ModuleType("backend.clash")
_clash.mihomo_port = lambda proxy, clash: None
_store = types.ModuleType("backend.store")
_store.unseal = lambda secret: ("", "")
_stubbed = []
for _name, _module in (("backend.clash", _clash), ("backend.store", _store)):
    if _name not in sys.modules:
        sys.modules[_name] = _module
        _stubbed.append(_name)

from backend.proxy import Relay, relay_for  # noqa: E402

# Do not leak stubs into other test modules during unittest discovery.
for _name in _stubbed:
    del sys.modules[_name]


def _serve_once(listener, handler):
    def run():
        conn, _ = listener.accept()
        with conn:
            handler(conn)

    thread = threading.Thread(target=run, daemon=True)
    thread.start()
    return thread


def _read_headers(conn):
    data = b""
    while b"\r\n\r\n" not in data:
        chunk = conn.recv(4096)
        if not chunk:
            break
        data += chunk
    return data


class FakeConnectProxy:
    """Minimal upstream HTTP CONNECT proxy that tunnels to the real target."""

    def __init__(self):
        self.listener = socket.socket()
        self.listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.listener.bind(("127.0.0.1", 0))
        self.listener.listen(16)
        self.port = self.listener.getsockname()[1]
        self.thread = threading.Thread(target=self._loop, daemon=True)
        self.thread.start()

    def _loop(self):
        while True:
            try:
                conn, _ = self.listener.accept()
            except OSError:
                return
            threading.Thread(target=self._handle, args=(conn,), daemon=True).start()

    def _handle(self, conn):
        with conn:
            request = _read_headers(conn)
            first = request.split(b"\r\n", 1)[0].decode("iso-8859-1")
            method, target = first.split(" ")[:2]
            assert method == "CONNECT", first
            host, _, port = target.rpartition(":")
            upstream = socket.create_connection((host, int(port)), timeout=5)
            with upstream:
                conn.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")

                def pump(src, dst):
                    try:
                        while chunk := src.recv(65536):
                            dst.sendall(chunk)
                    except OSError:
                        pass
                    finally:
                        try:
                            dst.shutdown(socket.SHUT_WR)
                        except OSError:
                            pass

                t = threading.Thread(target=pump, args=(conn, upstream), daemon=True)
                t.start()
                pump(upstream, conn)
                t.join(timeout=5)

    def close(self):
        self.listener.close()


class RelayLoginFixTests(unittest.TestCase):
    def setUp(self):
        self.fake = FakeConnectProxy()
        self.proxy = {"scheme": "http", "host": "127.0.0.1", "port": self.fake.port, "secret": None}

    def tearDown(self):
        self.fake.close()

    def test_listen_backlog_and_daemon_threads(self):
        # Default backlog 5 drops bursts of parallel page connections.
        self.assertGreaterEqual(Relay.request_queue_size, 128)
        self.assertTrue(Relay.daemon_threads)

    def test_plain_http_is_forwarded_not_501(self):
        origin = socket.socket()
        origin.bind(("127.0.0.1", 0))
        origin.listen(1)
        origin_port = origin.getsockname()[1]
        seen = {}

        def handle(conn):
            seen["request"] = _read_headers(conn)
            conn.sendall(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")

        _serve_once(origin, handle)
        with relay_for(self.proxy) as relay_port:
            with socket.create_connection(("127.0.0.1", relay_port), timeout=5) as client:
                client.sendall(
                    f"GET http://127.0.0.1:{origin_port}/asset.js HTTP/1.1\r\n"
                    f"Host: 127.0.0.1:{origin_port}\r\nConnection: close\r\n\r\n".encode()
                )
                response = b""
                while chunk := client.recv(4096):
                    response += chunk
        origin.close()
        self.assertIn(b"200 OK", response)
        self.assertTrue(response.endswith(b"ok"))
        self.assertIn(b"GET /asset.js", seen["request"])

    def test_connect_tunnel_still_works(self):
        echo = socket.socket()
        echo.bind(("127.0.0.1", 0))
        echo.listen(1)
        echo_port = echo.getsockname()[1]
        _serve_once(echo, lambda conn: conn.sendall(conn.recv(4096)))
        with relay_for(self.proxy) as relay_port:
            with socket.create_connection(("127.0.0.1", relay_port), timeout=5) as client:
                client.sendall(f"CONNECT 127.0.0.1:{echo_port} HTTP/1.1\r\nHost: x\r\n\r\n".encode())
                self.assertIn(b"200", _read_headers(client))
                client.sendall(b"ping")
                self.assertEqual(client.recv(4096), b"ping")
        echo.close()


class DefaultNetworkSourceTests(unittest.TestCase):
    """Direct-by-default: no relay, no forced proxy flags for new accounts."""

    def test_no_proxy_means_no_relay(self):
        browser = (ROOT / "backend/browser.py").read_text(encoding="utf-8")
        views = (ROOT / "backend/account_views.py").read_text(encoding="utf-8")
        self.assertIn("proxy_port(proxy, workspace.get(\"clash\")) if proxy else nullcontext()", browser)
        self.assertEqual(views.count("proxy_port(proxy, clash) if proxy else nullcontext()"), 2)

    def test_default_network_omits_no_proxy_flag(self):
        browser = (ROOT / "backend/browser.py").read_text(encoding="utf-8")
        self.assertIn('elif account.get("forceDirect"):', browser)
        editor = (ROOT / "frontend/src/EditorDialog.tsx").read_text(encoding="utf-8")
        self.assertIn("默认网络（不绑定代理，直接打开 Muse）", editor)
        workspace = (ROOT / "frontend/src/useWorkspace.ts").read_text(encoding="utf-8")
        self.assertIn(": '__system__')", workspace)


class NetworkCheckTests(unittest.TestCase):
    def test_check_host_local_server(self):
        from backend.network_check import check_host, check_muse_network

        listener = socket.socket()
        listener.bind(("127.0.0.1", 0))
        listener.listen(1)
        port = listener.getsockname()[1]
        result = check_host("127.0.0.1", port=port, timeout=2)
        listener.close()
        self.assertTrue(result["ok"])
        summary = check_muse_network(hosts=("127.0.0.1",), timeout=0.2)
        self.assertIn("summary", summary)


if __name__ == "__main__":
    unittest.main()
