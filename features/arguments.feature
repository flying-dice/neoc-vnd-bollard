Feature: What cannot be sent is refused before anything is sent
  As a script that builds names and options from data it was given
  I want a name that could reach another endpoint, an option a call does not have and a body of the wrong shape refused
  So that a bad value is an error with its place and never a request

  Scenario Outline: A name or reference that is not one is raised as a wrong argument
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local ok, err = pcall(function() return docker:<call> end); assert(not ok and tostring(err):find("<place>", 1, true), tostring(err))
    Then the script succeeds
    And the daemon received no request

    Examples:
      | call                                          | place                                                                          |
      | start_container("../images/json")             | bollard.Client:start_container: argument #1 'name': the container must be a name or an id |
      | inspect_container("web?size=1")               | bollard.Client:inspect_container: argument #1 'name': the container must be a name or an id |
      | stats("../info")                              | the container must be a name or an id                                          |
      | logs("web/..", {})                            | the container must be a name or an id                                          |
      | pull_image("nginx?tag=x")                     | the image must be a reference                                                  |
      | remove_image("../containers/web")             | the image must be a reference                                                  |
      | stop_container("web", { signal = "TERM; rm" }) | a signal is its name or its number                                             |
      | attach_container("../containers/web", {})     | the container must be a name or an id                                          |
      | upload_to_container("web?x", { path = "/srv" }, "") | the container must be a name or an id                                    |
      | create_container({ Image = "nginx" }, { name = "a/b" }) | the container must be a name or an id                                |
      | build_image("", { t = "app 1" })              | the image must be a reference                                                  |

  Scenario Outline: An option or a value of the wrong kind is raised with its place
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local ok, err = pcall(function() return docker:<call> end); assert(not ok and tostring(err):find("<place>", 1, true), tostring(err))
    Then the script succeeds
    And the daemon received no request

    Examples:
      | call                                                      | place                                      |
      | list_containers({ al = true })                            | argument #1 'opts': unknown field `al`     |
      | list_containers({ all = "yes" })                          | argument #1 'opts'                         |
      | list_containers({ filters = { status = "running" } })     | argument #1 'opts'                         |
      | list_containers({ filters = { status = 1 } })             | argument #1 'opts'                         |
      | logs("web", { tail = -1 })                                | argument #2 'opts'                         |
      | exec("web", { "ls", 1 })                                  | argument #2 'cmd'                          |
      | create_container("nginx")                                 | argument #1 'body'                         |
      | create_container({ Image = { "not", "a", "string" } })    | argument #1 'body'                         |
      | create_container({ Image = "nginx", name = "web" })       | argument #1 'body': unknown field `name`   |
      | create_container({ Image = "nginx", HostConfig = { Memroy = 1 } }) | HostConfig: unknown field `Memroy` |
      | create_network({ Name = true })                           | argument #1 'body'                         |
      | create_volume({ Name = "data", Lables = {} })             | argument #1 'body': unknown field `Lables` |
      | list_networks({ filter = { name = { "bridge" } } })       | argument #1 'opts': unknown field `filter` |
      | build_image("", { tag = "app:1" })                        | argument #2 'opts': unknown field `tag`    |
      | build_image(42, {})                                       | argument #1 'context': expected a string or a buffer |
      | attach_container("web", { stdn = true })                  | unknown field `stdn`                       |
      | upload_to_container("web", { path = "/srv", owner = "me" }, "") | unknown field `owner`                |
      | upload_to_container("web", { path = "/srv" }, {})         | argument #3 'archive': expected a string or a buffer |

  Scenario: A buffer is not a field of a body
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local ok, err = pcall(docker.create_container, docker, { Image = buffer.create(2) }); assert(not ok and tostring(err):find("argument #1 'body': Image: expected a string, got buffer", 1, true), tostring(err))
    Then the script succeeds
    And the daemon received no request

  Scenario: Hostile values never crash a call
    When I run:
      """
      local docker = assert(bollard.connect({ host = "{daemon}", timeout = 2 }))
      local self_ref = {}
      self_ref.me = self_ref
      local hostile = {
          true, 0, -1, 1.5, 2 ^ 63, 0 / 0, math.huge, "", "\0", "a\0b", "../..", "%2e%2e", "a b",
          string.rep("x", 100000), "\255\254", {}, { 1, 2 }, { [1] = "a", x = 1 }, self_ref,
          { filters = { a = { b = { 1 } } } }, { signal = "\n" }, { tail = 0 / 0 }, { name = {} },
          { HostConfig = self_ref }, { Image = 0 / 0 }, function() end, buffer.create(1),
          setmetatable({}, { __index = function() error("boom") end }),
      }
      local calls = 0
      for _, name in { "inspect_container", "create_container", "start_container", "stop_container", "logs", "exec", "pull_image", "remove_image", "create_volume", "list_volumes", "build_image", "upload_to_container" } do
          local method = docker[name]
          for _, a in hostile do
              pcall(method, docker, a)
              pcall(method, docker, "web", a)
              local made = select(2, pcall(method, docker, { Image = "nginx" }, a))
              if type(made) == "userdata" then pcall(function() made:close() end) end
              calls += 1
          end
      end
      assert(calls == 12 * #hostile)
      """
    Then the script succeeds
