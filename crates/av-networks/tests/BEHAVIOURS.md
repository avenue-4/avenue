# av-networks: behaviours of the original

What the network classes do in the game, read from the original (`tools/sc4ref.py src/dis`), and
the test that pins it. Files: `T` src/network_tool_behaviour_tests.rs (the facade's World with
the game's resources and fakes by interface; the network manager by its constructor until
cISC4NetworkManager has its `Interface` in av-api), `O` behaviour_occupant.rs, `F`
contract_network_flag_message.rs; `suite` is the Lua suite case of scenarios/gen/networks.lua
(its expectations are the original's own run, scenarios/evidence/original-stage1/networks.*).
"Not testable yet" says what the facade (av-testkit) lacks.

Groups: 1 = the network tool and placement (PlaceNetwork, the draggers, costs, the tool's
messages); 2 = the network occupants and lots. The traffic network map and the pathfinding are
not in this file yet.

## 1. The PlaceNetwork command and the tool (cSC4NetworkTool)

| Behaviour | Test |
|---|---|
| PlaceNetwork: names Road..LightRail give 0..8, else the Sint32 of parameter 0; above 12 nothing (status 2); without the drag flag GetNetworkTool(type, false), Init, PlaceNetworkOccupants(x1, z1, x2, z2, 0, null, 1, -1), Shutdown; status 0 only when `al` of the result is set | av-lib command_support `place_network`; suite every case's `status1` |
| GetNetworkTool's switch: pipe tool (4), power line tool (5), subway tool (7), the base tool for the other types, each its own COM object | T `every_network_tool_answers_its_three_faces` |
| the interface lookup of every tool: 1 and cISC4NetworkTool (0x0a74ca15) `this`, cIGZMessageTarget2 (0x452294aa) `this+8`; the derived tools do not override it | T `every_network_tool_answers_its_three_faces` (B0338: the message target face was missing) |
| Init once (+0x2c): StaticInit (the rules from the resources), the type's placement exemplar, the preview added to the renderer (5, 1000), the network flag filter, the city's cell counts, the terrain, occupant and lot managers, AddNotification(this+8, 0xa6b79602) | T `init_subscribes_to_the_view_change_and_shutdown_drops_it` |
| Shutdown: RemoveNotification(this+8, 0xa6b79602), the preview removed | T `init_subscribes_to_the_view_change_and_shutdown_drops_it` |
| DoMessage: 0xa6b79602 stores `*GetVoid2()` (the camera's view rotation) in +0x1d8; every message answers true | not testable yet: +0x1d8 is read only by the preview drawing (no draw context in the facade) |
| PlaceNetworkOccupants: the corners clamped to the city's cells (0..count-1), failure reason +0x45c cleared, the steps cleared; flags 0: SetAnchorPoints(p0, p1), DrawNetworkLine and PlaceNetwork; the result is `failure reason == 0 && placed` | suite every case |
| DrawNetworkLine (the dragger): BreakIntoStraightAndDiagSegments(p0, p1, snap, type info +0x1c, +0x20); a network without diagonals (+0x525) refuses a diagonal part; a wide network (+0x1c > 1 or +0x20 >= 2) refuses a dragged cell outside the city | T `the_dragger_lays_one_cell_per_step_of_a_straight_line`; suite `*.diagonal`, `*.long` |
| PlaceNetwork's checks, in order, each a failure reason: starting conditions (0xf0000001), tunnels (4), reserved tiles (2), occupant highlights (2), bridges (3), good terrain (1); the solve (0xf0000005..8) | suite (status 2 cases below) |
| Refused shapes (status 2): the second segment of an L (the turn at 30,30) for Highway, Avenue, LightRail, Monorail and GroundHighway; a two-cell Avenue; a DirtRoad across a Road. A refused segment places nothing | suite `Highway.L`, `Avenue.L`, `LightRail.L`, `Monorail.L`, `GroundHighway.L`, `Avenue.short`, `DirtRoad.cross` (B0294) |
| Joining: a segment that ends on a network of the same type continues it; crossing another type solves a multi-type intersection (SolveMultiTypeIntersections) or the override rules | suite `*.cross`, `*.L` |
| Upgrading: a network placed over an older type (road to avenue, street to road) replaces the occupants of the cells (the override matrix +0x168 of the type info) | not testable yet: needs the world cache over a real occupant manager (suite: none yet) |
| Demolish of a placed network: the cost is the sum of the occupants' cost of demolition (5 per avenue/road piece in the original's runs: Avenue.straight_x 66 pieces, cost 330); the command does not charge it (B0018) | suite `*.Demolish.cost`; av-test `contract_demolish` |
| GetCostOfSolution: per solved cell the highest type cost (+0x13c) of its types, plus the terrain moved (scaled by +0x5c8), the bridges, tunnels and intersections, added to the demolition cost +0x480; nothing solved costs 0 | T `nothing_solved_costs_nothing` |
| DestroyOccupantsAndResolve: per destroyed occupant (ascending address) message 0xaa7a014d sent with data1 = the occupant and the Object its cISC4Occupant face, then removed and the cells around solved again | not testable yet: the resolve needs the world cache over a real occupant manager and the network manager slot |

## 2. The network occupants (cSC4NetworkOccupant)

| Behaviour | Test |
|---|---|
| The cell flags: IsOfType(t) is HasNetworkFlag(1 << t) (kFlagForNetworkType) | O `is_of_type_is_the_type_bit` |
| HasNetworkFlag: all the bits; HasAnyNetworkFlag: any | O `has_network_flag_wants_every_bit` |
| SetUsable is the flag 0x1000_0000; SetImmovable/IsImmovable the flag 0x400000 | O `usable_and_immovable_are_network_flags` |
| The flag 0x1000_0000 posts 0x89d3e9f3 with the occupant as its cISC4NetworkOccupant face and data 1 = set (B0303, the typed NetworkOccupantChanged); an unchanged flag posts nothing | F `network_flag_10000000_posts_the_occupant_as_its_network_face` |
| The cost of demolition is what SetCostOfDemolition stored (CreateNetworkOccupant sets the tool's +0x5cc) | O `the_cost_of_demolition_is_stored` |
| A tunnel piece answers its class IID 0x8a4bd52b with itself; GetOtherEndOccupant is what SetOtherEndOccupant stored (B0340: the face was the plain network occupant, so the resolve and the traffic simulator panicked and the vehicles never saw a tunnel) | O `a_tunnel_answers_its_class_face_with_its_other_end` |
