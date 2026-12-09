-- bollard's Lute reference: the same calls as bench.lua, spoken to Docker's HTTP API by hand through Lute's own HTTP client
-- (`@lute/net`, libcurl) and JSON library (`@std/json`), to the same loopback fake daemon. Lute hands a script its arguments
-- through @lute/process, so the script passes them to the harness (the kit's runtime=lute among them).
local harness = require("./harness")
local workloads = require("./workloads")
local net = require("@lute/net")
local json = require("@std/json")
local process = require("@lute/process")

local base = "http://127.0.0.1:" .. workloads.start(process)
local sizes = workloads.sizes
local create_body = json.serialize(workloads.create_body())
local archive = workloads.archive()
local headers = { ["Content-Type"] = "application/json" }

-- a request to Docker, whose answer must be a success (as bollard's calls assert it)
local function ask(method: string, path: string, body: string?, request_headers: { [string]: string }?)
	local response = net.client.request(base .. path, { method = method, body = body, headers = request_headers })
	assert(response.ok, method .. " " .. path .. ": status " .. tostring(response.status))
	return response
end

local function summary(name: string)
	return function(value)
		return workloads.summary(name, value)
	end
end

harness.run({
	{
		name = "ping",
		fn = function()
			return ask("GET", "/_ping").body
		end,
		check = summary("ping"),
	},
	{
		name = "list_small",
		fn = function()
			return json.deserialize(ask("GET", "/containers/json?limit=" .. sizes.small).body)
		end,
		check = summary("list_small"),
	},
	{
		name = "list_large",
		fn = function()
			return json.deserialize(ask("GET", "/containers/json?limit=" .. sizes.large).body)
		end,
		check = summary("list_large"),
	},
	{
		name = "inspect",
		fn = function()
			return json.deserialize(ask("GET", "/containers/web/json").body)
		end,
		check = summary("inspect"),
	},
	{
		name = "logs",
		fn = function()
			return workloads.demux(ask("GET", "/containers/web/logs?follow=false&stdout=true&stderr=true&tail=all").body)
		end,
		check = summary("logs"),
	},
	{
		name = "create",
		fn = function()
			return json.deserialize(ask("POST", "/containers/create", create_body, headers).body).Id
		end,
		check = summary("create"),
	},
	{
		name = "upload",
		fn = function()
			return ask("PUT", "/containers/web/archive?path=%2Fsrv", archive, { ["Content-Type"] = "application/x-tar" }).status
		end,
		check = summary("upload"),
	},
}, process.args)
pcall(net.client.request, base .. "/quit")
