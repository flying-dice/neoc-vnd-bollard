Feature: A script connects to a Docker daemon without sending anything
  As a script that manages containers
  I want a client that says at once what cannot work and when no daemon answers
  So that I branch on a stable error kind instead of parsing words

  Scenario: Connecting sends nothing, the first call asks the daemon for its API version once
    When I run:
      """
      local docker = assert(bollard.connect({ host = "{daemon}" }))
      assert(docker:ping() == true)
      assert(docker:list_images())
      assert(assert(docker:version()).ApiVersion == "1.44")
      """
    Then the script succeeds
    And the daemon was asked for its version 2 times

  Scenario: A port nothing listens on is a connect error that names the call
    When I run: local docker = assert(bollard.connect({ host = "{closed}" })); local list, err = docker:list_containers(); assert(list == nil and err.kind == "connect" and err.op == "bollard.Client:list_containers" and err.reason:find("could not be reached", 1, true))
    Then the script succeeds

  Scenario: A socket that is not there is a connect error when connecting
    When I run: local none, err = bollard.connect({ host = "unix:///nowhere/at/all/docker.sock" }); assert(none == nil and err.kind == "connect" and err.op == "bollard.connect" and err.reason:find("/nowhere/at/all/docker.sock", 1, true))
    Then the script succeeds

  Scenario: A bare path is the socket at that path
    When I run: local none, err = bollard.connect({ host = "/nowhere/docker.sock" }); assert(none == nil and err.kind == "connect")
    Then the script succeeds

  Scenario: A daemon that does not answer in time is timed_out
    When I run: local docker = assert(bollard.connect({ host = "{silent}", timeout = 0.2 })); local pong, err = docker:ping(); assert(pong == nil and err.kind == "timed_out" and tostring(err) == "bollard.Client:ping: timed_out: the Docker daemon did not answer in time")
    Then the script succeeds

  Scenario: A timeout that is not more than zero is invalid_input
    When I run: for _, timeout in { 0, -1 } do local none, err = bollard.connect({ host = "tcp://127.0.0.1:1", timeout = timeout }); assert(none == nil and err.kind == "invalid_input" and err.reason:find('option "timeout"', 1, true)) end
    Then the script succeeds

  Scenario: A host that is not an address Docker speaks is invalid_input
    When I run: local none, err = bollard.connect({ host = "gopher://127.0.0.1" }); assert(none == nil and err.kind == "invalid_input")
    Then the script succeeds

  Scenario: An option the call does not have is raised with its place
    When I run: local ok, err = pcall(bollard.connect, { hots = "tcp://127.0.0.1:1" }); assert(not ok and tostring(err):find("unknown field `hots`", 1, true), tostring(err))
    Then the script succeeds

  Scenario: TLS comes as all three files or not at all
    When I run: local ok, err = pcall(bollard.connect, { host = "tcp://127.0.0.1:1", tls = { ca = "ca.pem" } }); assert(not ok and tostring(err):find("argument #1 'opts'", 1, true), tostring(err))
    Then the script succeeds
