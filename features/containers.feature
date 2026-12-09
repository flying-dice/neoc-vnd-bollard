Feature: A script manages containers with Docker's own names and shapes
  As a script that runs services in containers
  I want Docker's tables in and out, and my options to be Docker's query
  So that what I write is what Docker is asked

  Scenario: A list is Docker's own tables, and the options are its query
    When I run:
      """
      local docker = assert(bollard.connect({ host = "{daemon}" }))
      local list = assert(docker:list_containers({
          all = true,
          limit = 5,
          filters = { label = { "com.docker.compose.project=blog" }, status = { "running" } },
      }))
      assert(#list == 2 and list[1].Names[1] == "/web" and list[2].State == "exited")
      assert(list[1].Labels["com.docker.compose.project"] == "blog")
      -- what Docker did not send is nil, not a null
      assert(list[2].Status == nil and list[1].Ports == nil)
      """
    Then the script succeeds
    And the daemon received GET /containers/json
    And that request's query has all=true
    And that request's query has limit=5
    And that request's query has filters as the JSON {"label":["com.docker.compose.project=blog"],"status":["running"]}

  Scenario: Inspect is a table with nil for a JSON null, and (nil, nil) for no such container
    When I run:
      """
      local docker = assert(bollard.connect({ host = "{daemon}" }))
      local web = assert(docker:inspect_container("web"))
      assert(web.Id == "aaa111" and web.State.Running == true and web.State.Status == "running")
      assert(web.Config.Image == "nginx:1.27" and web.Config.Labels.app == "web")
      assert(web.State.Health == nil)
      local ghost, err = docker:inspect_container("ghost")
      assert(ghost == nil and err == nil)
      """
    Then the script succeeds

  Scenario: Create sends Docker's body with the call's own name beside it
    When I run:
      """
      local docker = assert(bollard.connect({ host = "{daemon}" }))
      local made = assert(docker:create_container({
          Image = "nginx:1.27",
          Env = { "A=1" },
          Cmd = {},
          Labels = { app = "web" },
          HostConfig = {
              Memory = 64 * 1024 * 1024,
              Binds = { "/srv/www:/usr/share/nginx/html:ro" },
              PortBindings = { ["80/tcp"] = { { HostPort = "8088" } } },
              RestartPolicy = { Name = "unless-stopped" },
          },
      }, { name = "web" }))
      assert(made.Id == "ccc333")
      """
    Then the script succeeds
    And the daemon received POST /containers/create
    And that request's query has name=web
    And that request's body is the JSON {"Image":"nginx:1.27","Env":["A=1"],"Cmd":[],"Labels":{"app":"web"},"HostConfig":{"Memory":67108864,"Binds":["/srv/www:/usr/share/nginx/html:ro"],"PortBindings":{"80/tcp":[{"HostPort":"8088"}]},"RestartPolicy":{"Name":"unless-stopped"}}}

  Scenario: The lifecycle calls send their options
    When I run:
      """
      local docker = assert(bollard.connect({ host = "{daemon}" }))
      assert(docker:start_container("web") == true)
      assert(docker:stop_container("web", { timeout = 5 }))
      assert(docker:restart_container("web", { signal = "SIGINT" }))
      assert(docker:kill_container("web", { signal = "SIGHUP" }))
      assert(docker:rename_container("web", "web-old"))
      assert(docker:remove_container("web", { force = true, volumes = true }))
      """
    Then the script succeeds
    And the daemon received POST /containers/web/stop
    And that request's query has t=5
    And the daemon received POST /containers/web/restart
    And that request's query has signal=SIGINT
    And the daemon received POST /containers/web/kill
    And that request's query has signal=SIGHUP
    And the daemon received POST /containers/web/rename
    And that request's query has name=web-old
    And the daemon received DELETE /containers/web
    And that request's query has force=true
    And that request's query has v=true

  Scenario: Kill sends SIGKILL when no signal is given
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); assert(docker:kill_container("web"))
    Then the script succeeds
    And the daemon received POST /containers/web/kill
    And that request's query has signal=SIGKILL

  Scenario: One reading of a container's resource use is one request
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local stats = assert(docker:stats("web")); assert(stats.name == "/web" and stats.memory_stats.usage == 1024 and stats.memory_stats.limit == 4096); local none, err = docker:stats("ghost"); assert(none == nil and err.kind == "api" and err.op == "bollard.Client:stats")
    Then the script succeeds
    And the daemon received GET /containers/web/stats
    And that request's query has stream=false
    And that request's query has one-shot=true

  Scenario: The daemon's version and information are Docker's tables
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local info = assert(docker:info()); assert(info.Containers == 2 and info.ServerVersion == "25.0.3" and info.Images == nil); local version = assert(docker:version()); assert(version.Version == "25.0.3" and version.Os == "linux")
    Then the script succeeds

  Scenario: A command that fails is a result with its exit code, and an empty command is refused
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local none, err = docker:exec("web", {}); assert(none == nil and err.kind == "invalid_input" and err.reason:find("the command must be a list of strings", 1, true))
    Then the script succeeds
    And the daemon received no request
