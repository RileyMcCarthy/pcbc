#!/usr/bin/env python3
r"""The project file the pinned KiCad (`pcbc_ext::PINNED_KICAD`) writes for a new board, made by KiCad itself: the
fixture `pcbc_verify::severities` and `pcbc_verify::project`'s `Default` class are pinned against
(docs/rust-architecture.md §25.9.3, §34.11.3). Python's standard library alone, KiCad a separate process (KiCad is GPL):

    kicad-default.make.py <run directory> && cp <run directory>/p/new.kicad_pro kicad-default.kicad_pro

The nightly has no bundled Python and no pcbnew module, so `NewBoard` and `SaveBoard` (how KiCad 10.0.6's fixture was
made) are gone, and `kicad-cli pcb upgrade` and `pcb drc` write no project file. `kicad-cli api-server` does: a board
with no project is opened with every project setting at KiCad's default, and the API's `SaveDocument` saves the board
and its project. So the run writes the smallest board KiCad reads (its version and generator), starts `kicad-cli
api-server` on it with the environment cleared and an empty configuration home (no user setting reaches the defaults),
asks for the board it opened (`GetOpenDocuments`) and sends `SaveDocument` over the server's socket, and stops it.

The client is the smallest one that speaks KiCad's IPC API: NNG's REQ0 through KiCad's own `libnng` (ctypes), and the
three messages it needs encoded by hand, their field numbers those of the pin's protos (`api/proto/common/envelope.proto`,
`commands/editor_commands.proto`, `types/base_types.proto` at `0ef63a79e8`).
"""
import ctypes
import os
import shutil
import signal
import subprocess
import sys
import time

PINNED = "10.99.0-6353-g0ef63a79e8"
APP = "/Applications/KiCad/KiCad.app/Contents"
KICAD_CLI = os.environ.get("PCBC_KICAD_CLI") or os.path.join(APP, "MacOS", "kicad-cli")
NNG = os.path.join(APP, "Frameworks", "libnng.1.11.0.dylib")
DOCTYPE_PCB = 3  # kiapi.common.types.DocumentType
AS_OK = 1


def varint(n):
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        out.append(b | (0x80 if n else 0))
        if not n:
            return bytes(out)


def field(number, value):
    """A field: a length-delimited one for bytes or str, a varint for an int."""
    if isinstance(value, int):
        return varint(number << 3) + varint(value)
    if isinstance(value, str):
        value = value.encode()
    return varint(number << 3 | 2) + varint(len(value)) + value


def fields(data):
    """Every field of a message: number → list of values (bytes or int)."""
    out, i = {}, 0

    def read_varint():
        nonlocal i
        n, shift = 0, 0
        while True:
            b = data[i]
            i += 1
            n |= (b & 0x7F) << shift
            shift += 7
            if not b & 0x80:
                return n

    while i < len(data):
        key = read_varint()
        number, wire = key >> 3, key & 7
        if wire == 0:
            value = read_varint()
        elif wire == 2:
            size = read_varint()
            value, i = data[i : i + size], i + size
        else:
            raise ValueError(f"wire type {wire} is not one these messages use")
        out.setdefault(number, []).append(value)
    return out


class Client:
    def __init__(self, socket):
        class Sock(ctypes.Structure):
            _fields_ = [("id", ctypes.c_uint32)]

        self.lib = ctypes.CDLL(NNG)
        self.lib.nng_req0_open.argtypes = [ctypes.POINTER(Sock)]
        self.lib.nng_dial.argtypes = [Sock, ctypes.c_char_p, ctypes.c_void_p, ctypes.c_int]
        self.lib.nng_send.argtypes = [Sock, ctypes.c_void_p, ctypes.c_size_t, ctypes.c_int]
        self.lib.nng_recv.argtypes = [Sock, ctypes.c_void_p, ctypes.POINTER(ctypes.c_size_t), ctypes.c_int]
        self.lib.nng_free.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
        self.lib.nng_socket_set_ms.argtypes = [Sock, ctypes.c_char_p, ctypes.c_int32]
        self.sock = Sock()
        assert self.lib.nng_req0_open(ctypes.byref(self.sock)) == 0
        for opt in (b"recv-timeout", b"send-timeout"):
            assert self.lib.nng_socket_set_ms(self.sock, opt, 20000) == 0
        assert self.lib.nng_dial(self.sock, ("ipc://" + socket).encode(), None, 0) == 0

    def call(self, name, body=b""):
        """Send `kiapi.common.commands.<name>`; give the response's status, error message and message bytes."""
        header = field(2, "pcbc-kicad-default")
        any_ = field(1, f"type.googleapis.com/kiapi.common.commands.{name}") + field(2, body)
        request = field(1, header) + field(2, any_)
        buf = ctypes.create_string_buffer(request, len(request))
        assert self.lib.nng_send(self.sock, buf, len(request), 0) == 0, name
        p, n = ctypes.c_void_p(), ctypes.c_size_t()
        assert self.lib.nng_recv(self.sock, ctypes.byref(p), ctypes.byref(n), 1) == 0, name
        data = ctypes.string_at(p, n.value)
        self.lib.nng_free(p, n.value)
        response = fields(data)
        status = fields(response.get(2, [b""])[0])
        message = fields(response[3][0]).get(2, [b""])[0] if 3 in response else b""
        return status.get(1, [0])[0], status.get(2, [b""])[0].decode(), message


if __name__ == "__main__":
    run = os.path.abspath(sys.argv[1])
    about = subprocess.run([KICAD_CLI, "version", "--format", "about"], capture_output=True, text=True).stdout
    if f"Version: {PINNED}," not in about:
        sys.exit(f"not the pinned kicad-cli {PINNED}: {about.strip()[:200]}")
    shutil.rmtree(run, ignore_errors=True)
    for d in ("p", "home", "tmp"):
        os.makedirs(os.path.join(run, d))
    board = os.path.join(run, "p", "new.kicad_pcb")
    with open(board, "w") as f:
        f.write('(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99"))\n')
    socket = os.path.join(run, "api.sock")
    env = {"PATH": "/usr/bin:/bin", "HOME": os.path.join(run, "home"),
           "KICAD_CONFIG_HOME": os.path.join(run, "home", "kicad"), "TMPDIR": os.path.join(run, "tmp")}
    server = subprocess.Popen([KICAD_CLI, "api-server", "--socket", socket, board], env=env, cwd=os.path.join(run, "p"),
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        deadline = time.time() + 60
        while not os.path.exists(socket):
            assert time.time() < deadline and server.poll() is None, "the api-server did not start"
            time.sleep(0.05)
        client = Client(socket)
        while client.call("Ping")[0] != AS_OK:
            assert time.time() < deadline, "the api-server did not answer"
            time.sleep(0.05)
        status, error, opened = client.call("GetOpenDocuments", field(1, DOCTYPE_PCB))
        assert status == AS_OK, f"GetOpenDocuments: {status} {error}"
        (document,) = fields(opened)[1]
        status, error, _ = client.call("SaveDocument", field(1, document))
        assert status == AS_OK, f"SaveDocument: {status} {error}"
    finally:
        server.send_signal(signal.SIGTERM)
        server.wait(timeout=30)
    project = os.path.join(run, "p", "new.kicad_pro")
    assert os.path.exists(project), f"no project written: {os.listdir(os.path.join(run, 'p'))}"
    print(f"{project}: written by kicad-cli {PINNED}")
