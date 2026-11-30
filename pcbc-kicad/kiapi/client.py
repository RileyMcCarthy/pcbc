# SPDX-License-Identifier: GPL-3.0-or-later
"""The KiCad API client: one REQ0 socket on the API's nng transport (pynng), a request the envelope
`ApiRequest{header{kicad_token, client_name}, Any(command)}` and a reply `ApiResponse{status, Any}`
(`kiapi/proto/common/envelope.proto`). Written on the model of kipy's KiCadClient (MIT).

A reply other than AS_OK is a `Refused`, carrying KiCad's status name and message; no reply at all (no server on the
socket, or none within the timeout) is `Unanswered`; nothing is retried here."""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
GEN = os.path.join(HERE, "gen")
if GEN not in sys.path:
    sys.path.insert(0, GEN)

import importlib  # noqa: E402

import pynng  # noqa: E402
from google.protobuf import descriptor_pool, empty_pb2, message_factory  # noqa: E402


def _modules():
    """Every generated module, imported once, so a reply's type is found by its name."""
    out = {}
    for root, _, files in os.walk(GEN):
        for f in sorted(files):
            if f.endswith("_pb2.py"):
                rel = os.path.relpath(os.path.join(root, f[:-3]), GEN)
                out[rel.replace(os.sep, ".")] = importlib.import_module(rel.replace(os.sep, "."))
    return out


PB = _modules()
envelope_pb2 = PB["common.envelope_pb2"]

# The socket KiCad opens on macOS when KICAD_API_SOCKET names none (`api_server.cpp`).
DEFAULT_SOCKET = "/tmp/kicad/api.sock"
# How long one call waits for KiCad's reply: an owner preference (§37.3), headroom over the slowest call measured on
# the pin (`OpenDocument` of a board, 0.16-1.13 s, §34.15).
TIMEOUT_MS = 30000
CLIENT_NAME = "org.pcbc.physics"


class Refused(Exception):
    """KiCad answered with a status other than AS_OK."""

    def __init__(self, command, status, message):
        super().__init__(f"{command}: {status} {message}".strip())
        self.command = command
        self.status = status
        self.message = message


class Unanswered(Exception):
    """KiCad's API gave no reply: no server on the socket, or none within the client's timeout."""

    def __init__(self, command, url, error):
        super().__init__(f"KiCad's API at {url} did not answer {command}: {error}")
        self.command = command


def status_name(code):
    return envelope_pb2.ApiStatusCode.Name(code)


class Client:
    """One connection to a KiCad instance's API server."""

    def __init__(self, socket_path=None, token=None, timeout_ms=TIMEOUT_MS):
        path = socket_path or os.environ.get("KICAD_API_SOCKET") or DEFAULT_SOCKET
        self.url = path if "://" in path else "ipc://" + path
        self.token = os.environ.get("KICAD_API_TOKEN", "") if token is None else token
        self.timeout_ms = timeout_ms
        self.sock = None
        self.calls = []

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()

    def close(self):
        """Close the socket; a call in flight on another thread returns at once, `Unanswered`."""
        sock, self.sock = self.sock, None
        if sock is not None:
            sock.close()

    def _socket(self):
        if self.sock is None:
            self.sock = pynng.Req0(dial=self.url, recv_timeout=self.timeout_ms, send_timeout=self.timeout_ms, block_on_dial=True)
        return self.sock

    def call(self, command):
        """Send one command and return its reply message (none for KiCad's `google.protobuf.Empty`). Every call is recorded in
        `calls` by its command's name, so a caller can tell what was sent."""
        req = envelope_pb2.ApiRequest()
        req.header.kicad_token = self.token
        req.header.client_name = CLIENT_NAME
        req.message.Pack(command)
        name = command.DESCRIPTOR.name
        self.calls.append(name)
        try:
            sock = self._socket()
            sock.send(req.SerializeToString())
            data = sock.recv()
        except pynng.NNGException as e:
            self.close()
            raise Unanswered(name, self.url, e) from None
        rep = envelope_pb2.ApiResponse()
        rep.ParseFromString(data)
        status = status_name(rep.status.status)
        if status != "AS_OK":
            raise Refused(name, status, rep.status.error_message)
        type_name = rep.message.type_url.split("/")[-1]
        if not type_name or type_name == empty_pb2.Empty.DESCRIPTOR.full_name:
            return None
        out = message_factory.GetMessageClass(descriptor_pool.Default().FindMessageTypeByName(type_name))()
        rep.message.Unpack(out)
        return out
