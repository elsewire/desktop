"""Drive the native sign-up form through the real worker and a loopback fixture."""

from http.server import BaseHTTPRequestHandler, HTTPServer
import os
from pathlib import Path
import subprocess
import sys
import threading


def encode(message, fields):
    protocol = Path(__file__).resolve().parents[3] / "protocol"
    return subprocess.check_output(
        ["protoc", f"--encode=elsewire.v1.{message}", "awakening.proto"],
        cwd=protocol, input=fields.encode(),
    )


def registration_steps(port):
    def exchange(request, response):
        return encode("Request", "version: 1 " + request), encode("Response", response)

    def signup(code):
        return (
            'signup { email: "fern@example.invalid" password: "signup fixture" '
            f'code: "{code}" username: "fern" display_name: "Fern 猫" }}'
        )

    discovery = exchange(
        "auth { capabilities {} }",
        'auth { capabilities { instance: "test" '
        f'origin: "http://127.0.0.1:{port}" }} }}',
    )
    token = f'token: "{"x" * 32}" '
    session = (
        f'session {{ {token}'
        'profile { account { instance: "test" id: 9007199254740993 } '
        'username: "fern" display_name: "Fern 猫" } expires_at_ms: 4102444800000 }'
    )
    return [
        discovery,
        exchange('request_code { email: "fern@example.invalid" }', "ok {}"),
        discovery,
        exchange(signup("000999"), 'error { code: "invalid_code" }'),
        discovery,
        exchange(signup("654321"), session),
        exchange(token + "catch_up { limit: 32 }", "batch {}"),
        exchange(token + "logout {}", "ok {}"),
    ]


class Registration(BaseHTTPRequestHandler):
    timeout = 5

    def do_POST(self):
        size = int(self.headers.get("Content-Length", -1))
        if self.path != "/v1" or not 0 < size <= 1024 or not self.server.steps:
            return self.send_error(400)
        request, response = self.server.steps[0]
        if self.rfile.read(size) != request:
            return self.send_error(400)
        self.server.steps.pop(0)
        self.send_response(200)
        self.send_header("Content-Type", "application/x-protobuf")
        self.send_header("Content-Length", str(len(response)))
        self.end_headers()
        self.wfile.write(response)


if __name__ == "__main__":
    with HTTPServer(("127.0.0.1", 0), Registration) as server:
        port = server.server_port
        server.steps = registration_steps(port)
        thread = threading.Thread(target=server.serve_forever)
        thread.start()
        try:
            subprocess.run([sys.argv[1]], check=True, timeout=40,
                           env=dict(os.environ, ELSEWIRE_TEST_PORT=str(port)))
        finally:
            server.shutdown()
            thread.join()
        if server.steps:
            raise RuntimeError(f"Registration fixture has {len(server.steps)} unconsumed requests")
