"""The loopback fake Docker daemon the bench of bollard measures both sides against (see bench/workloads.lua).

    python3 -u server.py        # prints its port on the first line, then serves on 127.0.0.1

One process, one event loop, HTTP/1.1 keep-alive: what a client does with a connection is its own. It speaks the part of
Docker's Engine API the bench uses, with canned bodies in Docker's shapes, with or without the `/v1.44` prefix a client
may put first. Only Python's standard library, and only the loopback address: it is a fixture, not a Docker.
"""

import asyncio
import json
import os

IDLE_SECONDS = 60
CREATED_ID = "c" * 64


def container(i):
    return {
        "Id": "%064x" % i,
        "Names": ["/c%d" % i],
        "Image": "nginx:1.27",
        "State": "running",
        "Status": "Up 2 hours",
        "Labels": {"app": "web", "idx": str(i)},
        "Ports": [{"IP": "0.0.0.0", "PrivatePort": 80, "PublicPort": 8000 + i, "Type": "tcp"}],
    }


def frames(lines):
    out = b""
    for n in range(1, lines + 1):
        data = b"line %d\n" % n
        out += bytes([1, 0, 0, 0]) + len(data).to_bytes(4, "big") + data
    return out


def reply(status, reason, payload, content_type=b"application/json"):
    head = b"HTTP/1.1 %d %s\r\ncontent-type: %s\r\ncontent-length: %d\r\n\r\n"
    return head % (status, reason, content_type, len(payload)) + payload


def js(status, reason, value):
    return reply(status, reason, json.dumps(value).encode())


def route(method, target, payload):
    path, _, query = target.partition("?")
    if path.startswith("/v") and path[2:3].isdigit():
        path = path[path.index("/", 1):]
    params = dict(p.partition("=")[::2] for p in query.split("&") if p)
    if path == "/version":
        return js(200, b"OK", {"Version": "25.0.3", "ApiVersion": "1.44", "Os": "linux"})
    if path == "/_ping":
        return reply(200, b"OK", b"OK", b"text/plain")
    if path == "/containers/json":
        return js(200, b"OK", [container(i) for i in range(1, int(params.get("limit", "2")) + 1)])
    if path == "/containers/web/json":
        return js(200, b"OK", {
            "Id": "aaa111",
            "Name": "/web",
            "State": {"Status": "running", "Running": True},
            "Config": {"Image": "nginx:1.27", "Labels": {"app": "web"}},
        })
    if path == "/containers/web/logs":
        return reply(200, b"OK", frames(200), b"application/vnd.docker.multiplexed-stream")
    if path == "/containers/create" and method == "POST":
        try:
            ok = "Image" in json.loads(payload)
        except ValueError:
            ok = False
        if not ok:
            return js(400, b"Bad Request", {"message": "the body has no Image"})
        return js(201, b"Created", {"Id": CREATED_ID, "Warnings": []})
    if path == "/containers/web/archive" and method == "PUT":
        if not payload:
            return js(400, b"Bad Request", {"message": "the archive is empty"})
        return reply(200, b"OK", b"", b"text/plain")
    return js(404, b"Not Found", {"message": "the fake daemon has no %s %s" % (method.encode(), path.encode())})


async def handle(reader, writer):
    try:
        while True:
            head = await asyncio.wait_for(reader.readuntil(b"\r\n\r\n"), IDLE_SECONDS)
            lines = head.decode("latin-1").split("\r\n")
            method, target, _ = lines[0].split(" ", 2)
            headers = {k.lower(): v.strip() for k, _, v in (line.partition(":") for line in lines[1:] if line)}
            payload = await reader.readexactly(int(headers.get("content-length", "0")))
            idle.cancel()
            arm()
            if target == "/quit":
                writer.write(reply(200, b"OK", b"bye", b"text/plain"))
                await writer.drain()
                os._exit(0)
            writer.write(route(method, target, payload))
            await writer.drain()
            if headers.get("connection", "").lower() == "close":
                break
    except (asyncio.IncompleteReadError, asyncio.TimeoutError, ConnectionError):
        pass
    finally:
        writer.close()


idle = None


def arm():
    global idle
    idle = asyncio.get_running_loop().call_later(IDLE_SECONDS, os._exit, 0)


async def main():
    server = await asyncio.start_server(handle, "127.0.0.1", 0)
    arm()
    print(server.sockets[0].getsockname()[1], flush=True)
    async with server:
        await server.serve_forever()


asyncio.run(main())
