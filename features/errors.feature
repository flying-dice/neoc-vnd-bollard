Feature: A failed call has a stable kind and Docker's own words
  As a script that must react to what Docker says
  I want the error's kind to be stable and its reason to be what Docker answered
  So that I branch on kinds and show reasons

  Scenario: Docker's refusals keep its message under a stable kind
    When I run:
      """
      local docker = assert(bollard.connect({ host = "{daemon}" }))
      local _, not_found = docker:start_container("ghost")
      local _, conflict = docker:remove_container("web")
      local _, in_use = docker:remove_volume("data")
      local _, taken = docker:rename_container("web", "taken")
      local _, other = docker:pause_container("web")
      assert(not_found.kind == "not_found" and conflict.kind == "conflict" and in_use.kind == "conflict" and taken.kind == "conflict")
      assert(other.kind == "api" and other.status == 500, tostring(other))
      for _, err in { not_found, conflict, in_use } do
          assert(err.message == err.reason and err.message ~= "")
      end
      assert(tostring(not_found) == "bollard.Client:start_container: not_found: No such container: ghost")
      assert(tostring(conflict) == 'bollard.Client:remove_container: conflict: cannot remove container "/web": container is running')
      assert(tostring(in_use) == "bollard.Client:remove_volume: conflict: volume is in use")
      """
    Then the script succeeds

  Scenario: A missing directory in a container is not_found
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local none, err = docker:upload_to_container("web", { path = "/nowhere" }, ""); assert(none == nil and err.kind == "not_found" and tostring(err) == "bollard.Client:upload_to_container: not_found: Could not find the file /nowhere in container web")
    Then the script succeeds

  Scenario: A caller can tell every kind apart by its table
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local _, err = docker:pause_container("web"); assert(type(err) == "table" and err.kind == "api" and err.status == 500 and err.op == "bollard.Client:pause_container" and type(err.message) == "string")
    Then the script succeeds
