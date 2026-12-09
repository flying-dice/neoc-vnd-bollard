Feature: A script manages images, volumes and networks
  As a script that prepares a host for its containers
  I want each resource's list, create, remove and prune to be Docker's own
  So that a volume's date is text and a prune says what went

  Scenario: Images are Docker's summaries, and removing one lists what was untagged
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local images = assert(docker:list_images({ filters = { reference = { "nginx:*" } } })); assert(images[1].RepoTags[1] == "nginx:1.27" and images[1].Containers == 1); assert(assert(docker:remove_image("nginx:1.27"))[1].Untagged == "nginx:1.27")
    Then the script succeeds
    And the daemon received DELETE /images/nginx:1.27

  Scenario: A prune sends its filters and answers what went and the space freed
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local images = assert(docker:prune_images()); assert(images.SpaceReclaimed == 2000 and images.ImagesDeleted[1].Deleted == "sha256:222"); local volumes = assert(docker:prune_volumes({ filters = { all = { "true" } } })); assert(volumes.SpaceReclaimed == 4096 and volumes.VolumesDeleted[1] == "old")
    Then the script succeeds
    And the daemon received POST /volumes/prune
    And that request's query has filters as the JSON {"all":["true"]}

  Scenario: A volume is this module's record with Docker's field names and its date as text
    When I run:
      """
      local docker = assert(bollard.connect({ host = "{daemon}" }))
      local listed = assert(docker:list_volumes({ filters = { label = { "app=web" } } }))
      assert(#listed.Volumes == 1 and #listed.Warnings == 0)
      local volume = listed.Volumes[1]
      assert(volume.Name == "data" and volume.Driver == "local" and volume.Scope == "local")
      assert(volume.Mountpoint == "/var/lib/docker/volumes/data/_data")
      assert(volume.CreatedAt == "2024-05-01T10:00:00Z", volume.CreatedAt)
      assert(next(volume.Labels) == nil and next(volume.Options) == nil and volume.UsageData == nil)
      local made = assert(docker:create_volume({ Name = "data", Driver = "local", Labels = { app = "web" } }))
      assert(made.Name == "data" and made.CreatedAt == "2024-05-01T10:00:00Z")
      """
    Then the script succeeds
    And the daemon received POST /volumes/create
    And that request's body is the JSON {"Name":"data","Driver":"local","Labels":{"app":"web"}}

  Scenario: A volume a container uses cannot be removed
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local none, err = docker:remove_volume("data"); assert(none == nil and err.kind == "conflict" and err.reason == "volume is in use")
    Then the script succeeds

  Scenario: Networks are Docker's list, and a created one answers its id
    When I run: local docker = assert(bollard.connect({ host = "{daemon}" })); local networks = assert(docker:list_networks({ filters = { driver = { "bridge" } } })); assert(#networks == 1 and networks[1].Name == "bridge" and networks[1].Id == "n1" and networks[1].Created == nil); assert(assert(docker:create_network({ Name = "backend", Driver = "bridge" })).Id == "n2"); assert(docker:remove_network("backend"))
    Then the script succeeds
    And the daemon received POST /networks/create
    And that request's body is the JSON {"Name":"backend","Driver":"bridge"}
