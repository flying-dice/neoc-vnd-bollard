-- bollard's operations for the kit's bench: this module under neoc, and under Lute (bench.lute.luau) the same calls spoken to
-- Docker's HTTP API by hand through Lute's own HTTP client and JSON library. Both run the calls of workloads.lua against
-- the loopback fake daemon of server.py, and each answers with what Docker said, which the check turns into the same text
-- on both sides.
local harness = require("harness")
local workloads = require("workloads")
local process = require("@lute/process")
local bollard = require("bollard")

local port = workloads.start(process)
local docker = assert(bollard.connect({ host = "tcp://127.0.0.1:" .. port }))
assert(docker:ping()) -- the client's first call asks the daemon for its API version, and is not what is timed

local sizes = workloads.sizes
local create_body = workloads.create_body()
local archive = workloads.archive()

local function summary(name)
	return function(value)
		return workloads.summary(name, value)
	end
end

harness.run({
	{
		name = "ping",
		fn = function()
			return assert(docker:ping())
		end,
		check = summary("ping"),
	},
	{
		name = "list_small",
		fn = function()
			return assert(docker:list_containers({ limit = sizes.small }))
		end,
		check = summary("list_small"),
	},
	{
		name = "list_large",
		fn = function()
			return assert(docker:list_containers({ limit = sizes.large }))
		end,
		check = summary("list_large"),
	},
	{
		name = "inspect",
		fn = function()
			return assert(docker:inspect_container("web"))
		end,
		check = summary("inspect"),
	},
	{
		name = "logs",
		fn = function()
			local pieces = {}
			for piece in docker:logs("web"):items() do
				table.insert(pieces, piece.data)
			end
			return table.concat(pieces)
		end,
		check = summary("logs"),
	},
	{
		name = "create",
		fn = function()
			return assert(docker:create_container(create_body)).Id
		end,
		check = summary("create"),
	},
	{
		name = "upload",
		fn = function()
			return assert(docker:upload_to_container("web", { path = "/srv" }, archive))
		end,
		check = summary("upload"),
	},
})
pcall(function()
	-- the server ends when asked: bollard has no call for a path of its own, so the server ends by itself after 60 s idle
end)
