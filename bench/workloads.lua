-- The calls bollard is measured and specified with, defined once. Plain Luau that runs unchanged under neoc, under Lute and
-- inside benches/units.rs: bench.lua times them through bollard, bench.lute.luau through Lute's own HTTP client
-- (`@lute/net`) and JSON library (`@std/json`) speaking Docker's HTTP API by hand, and benches/units.rs counts the
-- instructions of the same calls against the same loopback server.
--
-- Every call goes to bench/server.py, a loopback fake Docker daemon (HTTP/1.1 keep-alive) that both sides share:
--   GET  /_ping                       OK
--   GET  /containers/json?limit=<n>   n containers (Id, Names, Image, State, Status, Labels, Ports)
--   GET  /containers/web/json         one container's inspection
--   GET  /containers/web/logs         200 lines, as Docker's multiplexed frames
--   POST /containers/create           201 with the id of a container, when the body has an Image
--   PUT  /containers/web/archive      200, when the body is not empty
--   GET  /quit                        the server ends (it also ends after 60 s without a request)
local workloads = {}

-- Small enough that the cost of a call shows, large enough that the cost per container and per byte does.
workloads.sizes = { small = 2, large = 500, lines = 200, upload = 64 * 1024 }

-- The body `create_container` is given: Docker's field names, nested tables and lists.
function workloads.create_body()
	return {
		Image = "nginx:1.27",
		Env = { "A=1" },
		Labels = { app = "web" },
		HostConfig = {
			Binds = { "/srv/www:/usr/share/nginx/html:ro" },
			PortBindings = { ["80/tcp"] = { { HostPort = "8088" } } },
			RestartPolicy = { Name = "unless-stopped" },
		},
	}
end

-- The archive `upload_to_container` sends: bytes, which the server only asks to be there.
function workloads.archive()
	return string.rep("bollard-bench-0123456789abcdef\n", math.ceil(workloads.sizes.upload / 31)):sub(1, workloads.sizes.upload)
end

-- What each call answers, as text that is identical on every side that answered it right: the harness compares the text
-- of both sides. A call that did not get the right answer is an error here, so that two sides that are both wrong can
-- never agree on the text.
function workloads.summary(name: string, value: any): string
	if name == "ping" then
		assert(value == true or value == "OK", "ping: " .. tostring(value))
		return "ping ok"
	elseif name == "list_small" or name == "list_large" then
		local count = if name == "list_small" then workloads.sizes.small else workloads.sizes.large
		assert(#value == count, string.format("%s: %d containers, expected %d", name, #value, count))
		for i, container in value do
			assert(container.Id == string.format("%064x", i), name .. ": Id " .. tostring(container.Id))
			assert(container.Names[1] == "/c" .. i and container.Labels.idx == tostring(i), name .. ": container " .. i)
			assert(container.Ports[1].PublicPort == 8000 + i, name .. ": port of " .. i)
		end
		return string.format("%s n=%d first=%s last=%s", name, #value, value[1].Id, value[#value].Id)
	elseif name == "inspect" then
		assert(value.Id == "aaa111" and value.State.Running == true, "inspect: " .. tostring(value.Id))
		return string.format("inspect %s %s %s %s", value.Id, value.State.Status, value.Config.Image, value.Config.Labels.app)
	elseif name == "logs" then
		local expected = {}
		for n = 1, workloads.sizes.lines do
			table.insert(expected, "line " .. n .. "\n")
		end
		assert(value == table.concat(expected), "logs: not the expected lines")
		return string.format("logs lines=%d bytes=%d", workloads.sizes.lines, #value)
	elseif name == "create" then
		assert(value == string.rep("c", 64), "create: " .. tostring(value))
		return "create " .. value
	elseif name == "upload" then
		assert(value == true or value == 200, "upload: " .. tostring(value))
		return "upload ok"
	end
	error("no such operation: " .. name)
end

-- Docker's multiplexed stream taken apart by hand (Lute has no Docker client): each frame is a stream byte, three zeros and
-- a big-endian length, then the data. What the logs of a container without a TTY are.
function workloads.demux(body: string): string
	local out, at, size = {}, 1, #body
	while at + 7 <= size do
		local a, b, c, d = string.byte(body, at + 4, at + 7)
		local length = ((a * 256 + b) * 256 + c) * 256 + d
		table.insert(out, string.sub(body, at + 8, at + 7 + length))
		at += 8 + length
	end
	return table.concat(out)
end

-- The server's script, started by `process.run` of either runtime (`@lute/process`) from the folder bench/ is staged in: it
-- waits (at most 10 s) until the server has written its port, and returns the port. The server runs on after the call, ends
-- when asked (`/quit`), and ends by itself 60 s after its last request.
function workloads.start(process)
	local script = 'f=$(mktemp); python3 -u server.py > "$f" 2>&1 < /dev/null & i=0; '
		.. 'while [ ! -s "$f" ] && [ "$i" -lt 500 ]; do sleep 0.02; i=$((i+1)); done; cat "$f"; rm -f "$f"'
	local done = process.run({ "sh", "-c", script })
	local port = tonumber(string.match(done.stdout, "^(%d+)\n"))
	assert(port, "the loopback server did not start: " .. done.stdout .. done.stderr)
	return port
end

return workloads
