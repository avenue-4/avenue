//! What a route provider implements (contract section 1, "A concrete Rust boundary"): [`TrafficRoutes`] over a local
//! [`TrafficWorld`], answering through a checked [`RouteWriter`].
//!
//! Every call is local to the guest. The world is built from the pages the host published and the guest cached; no
//! reference, vtable, Rust enum, box or slice crosses the ABI. The writer copies edge ids into its bounded reply
//! before `solve` returns, checks one final answer per request in request order, and delegates a path over the cap
//! before any result is published.

use std::collections::BTreeMap;

use super::graph::{Edge as GraphEdge, GraphCache};
use super::schema::{
    COLUMNS_V1, MAX_PATH_EDGES, MAX_PAYLOAD, MAX_REPLY_PAGES, PAGE_TILE_SHIFT, ResultKind, ResultsRecord, RouteRect,
    RouteRequest, RouteResult,
};

/// A directed edge of the published graph (projection schema 1: cell key, travel type and exit side, or a jump).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct EdgeId(pub u32);

/// A node of the published graph: a cell key `x << cell_shift | z`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct NodeId(pub u32);

/// The id of one route request.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct RequestId(pub u64);

/// The travel mode of a jump (a tunnel): schema 1 does not carry the travel type of a jump.
pub const JUMP_MODE: u8 = u8::MAX;

/// One edge leaving a node.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Edge {
    pub id: EdgeId,
    pub to: NodeId,
    /// The travel type (0..=8), or [`JUMP_MODE`].
    pub mode: u8,
    /// The published step cost of the node the edge leaves, for its travel type, in milli-cost (0 for a jump or a
    /// cell with no published cost).
    pub cost_ms: u32,
    /// Whether the edge may be used at all (schema 1 has no restriction column: always true).
    pub allowed: bool,
}

/// One trip to route.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Trip {
    pub id: RequestId,
    /// The first start node in key order, or `None` when no published node lies in the start rectangle outside its
    /// corners ([`is_corner`]).
    pub from: Option<NodeId>,
    pub start: RouteRect,
    pub goal: RouteRect,
    pub start_modes: u16,
    pub allowed_modes: u16,
    pub max_edges: u32,
}

/// The local view of the published graph a provider searches.
pub trait TrafficWorld {
    /// The edges leaving `node`, in edge id order.
    fn outgoing(&self, node: NodeId) -> &[Edge];
    /// Whether `next` may follow `prev` in a path: turn and transfer legality, the rule the host validates with.
    fn may_follow(&self, prev: EdgeId, next: EdgeId) -> bool;
    /// Whether `node` lies in the trip's goal rectangle and is not one of its four corners ([`is_corner`]): the host
    /// refuses a path that arrives on a corner.
    fn is_goal(&self, trip: &Trip, node: NodeId) -> bool;
    /// The published nodes in the trip's start rectangle, its four corners left out ([`is_corner`]), in key order: the
    /// host refuses a path that leaves from a corner.
    fn starts(&self, trip: &Trip) -> &[NodeId];
}

/// Whether the cell `(x, z)` is one of the four corner cells of `rect`: on an x edge and a z edge at once. The host
/// grows a lot by one ring of cells into a request rectangle, so its corners are the cells diagonal to the lot, and a
/// path may neither leave from nor arrive on one. A rectangle one cell wide keeps its middle cells.
#[must_use]
pub fn is_corner(rect: &RouteRect, x: i32, z: i32) -> bool {
    (x == i32::from(rect.x1) || x == i32::from(rect.x2)) && (z == i32::from(rect.z1) || z == i32::from(rect.z2))
}

/// One final answer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Route<'a> {
    /// The edges of the route, in travel order.
    Path(&'a [EdgeId]),
    /// No legal route exists in the pinned revision.
    Unreachable,
    /// The provider explicitly leaves the trip to the game's own algorithm.
    Delegate,
}

/// Why a provider or its writer refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProviderError {
    /// A second answer to a request.
    DuplicateAnswer(RequestId),
    /// An answer to a request that is not the next one.
    OutOfOrder(RequestId),
    /// A path over the cap: the writer recorded `Delegate` for it instead.
    PathTooLong(RequestId),
    /// `solve` returned without answering this request.
    MissingAnswer(RequestId),
    /// The answers do not fit sixteen reply pages.
    Full,
    /// The provider's own failure, with its code.
    Internal(u16),
}

/// Where a provider puts its answers.
pub trait RouteWriter {
    /// Records the final answer to `request`.
    ///
    /// # Errors
    /// See [`ProviderError`]; after `PathTooLong` the request is answered with `Delegate` and the solve may go on.
    fn push(&mut self, request: RequestId, answer: Route<'_>) -> Result<(), ProviderError>;
}

/// The behaviour of the slot `traffic.routes@1`.
pub trait TrafficRoutes {
    /// Answers every trip, in order, through `out`.
    ///
    /// # Errors
    /// A [`ProviderError`]; the host then gets an error reply, never a partial answer.
    fn solve(
        &mut self,
        world: &dyn TrafficWorld,
        trips: &[Trip],
        out: &mut dyn RouteWriter,
    ) -> Result<(), ProviderError>;

    /// The workspace the provider needs on top of the projection, in bytes (declared at registration).
    fn workspace_bytes(&self) -> u32 {
        4 << 20
    }

    /// The projection columns the provider reads.
    fn columns(&self) -> u64 {
        COLUMNS_V1
    }
}

/// What a single-trip search found; the path itself is in the buffer it was given.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Found {
    Path,
    Unreachable,
    Delegate,
}

/// A search for one trip at a time. [`SingleTrip`] adapts it to [`TrafficRoutes`], looping inside the guest.
pub trait FindPath {
    /// Searches one trip; on `Found::Path` the route is in `path` (cleared before the call).
    ///
    /// # Errors
    /// A [`ProviderError`] fails the whole solve.
    fn find_path(
        &mut self,
        world: &dyn TrafficWorld,
        trip: &Trip,
        path: &mut Vec<EdgeId>,
    ) -> Result<Found, ProviderError>;

    /// As [`TrafficRoutes::workspace_bytes`].
    fn workspace_bytes(&self) -> u32 {
        4 << 20
    }
}

/// [`TrafficRoutes`] over a [`FindPath`]: one search per trip, in order.
pub struct SingleTrip<P: FindPath>(pub P);

impl<P: FindPath> TrafficRoutes for SingleTrip<P> {
    fn solve(
        &mut self,
        world: &dyn TrafficWorld,
        trips: &[Trip],
        out: &mut dyn RouteWriter,
    ) -> Result<(), ProviderError> {
        let mut path = Vec::new();
        for trip in trips {
            path.clear();
            let answer = match self.0.find_path(world, trip, &mut path)? {
                Found::Path => Route::Path(&path),
                Found::Unreachable => Route::Unreachable,
                Found::Delegate => Route::Delegate,
            };
            match out.push(trip.id, answer) {
                Ok(()) | Err(ProviderError::PathTooLong(_)) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }

    fn workspace_bytes(&self) -> u32 {
        self.0.workspace_bytes()
    }
}

/// The encoded size of one result entry with `edges` edges.
const fn entry_bytes(edges: usize) -> usize {
    8 + 1 + 4 + 4 * edges
}

/// The most edges one entry may carry in a page whose free space is `free` bytes.
fn edges_fitting(free: usize) -> usize {
    free.saturating_sub(entry_bytes(0)) / 4
}

/// Lays the results out in reply pages of at most [`MAX_PAYLOAD`] bytes each. A path that does not fit the rest of
/// a page continues as another `Path` entry of the same request on the next page (the host joins consecutive
/// entries of one request). Every result keeps at least its fixed part on the page it starts on.
#[must_use]
pub fn layout_pages(results: &[RouteResult]) -> Vec<ResultsRecord> {
    let mut pages = vec![ResultsRecord::default()];
    let mut free = MAX_PAYLOAD - 4;
    for result in results {
        let mut edges: &[u32] = &result.edges;
        loop {
            if free < entry_bytes(usize::from(!edges.is_empty())) {
                pages.push(ResultsRecord::default());
                free = MAX_PAYLOAD - 4;
            }
            let take = edges.len().min(edges_fitting(free));
            let (now, rest) = edges.split_at(take);
            let page = pages.last_mut().expect("a page");
            page.results.push(RouteResult { request: result.request, kind: result.kind, edges: now.to_vec() });
            free -= entry_bytes(now.len());
            edges = rest;
            if edges.is_empty() {
                break;
            }
        }
    }
    pages
}

/// The number of reply pages [`layout_pages`] would use, without building them.
fn pages_needed(results: &[RouteResult]) -> usize {
    let mut pages = 1;
    let mut free = MAX_PAYLOAD - 4;
    for result in results {
        let mut edges = result.edges.len();
        loop {
            if free < entry_bytes(usize::from(edges > 0)) {
                pages += 1;
                free = MAX_PAYLOAD - 4;
            }
            let take = edges.min(edges_fitting(free));
            free -= entry_bytes(take);
            edges -= take;
            if edges == 0 {
                break;
            }
        }
    }
    pages
}

/// The writer the SDK hands a provider: one final answer per request, in request order; a path over its cap (the
/// request's `max_edges`, at most [`MAX_PATH_EDGES`]) is answered `Delegate` before anything is published; the
/// answers must fit [`MAX_REPLY_PAGES`] pages.
pub struct CheckedWriter<'a> {
    trips: &'a [Trip],
    results: Vec<RouteResult>,
}

impl<'a> CheckedWriter<'a> {
    #[must_use]
    pub fn new(trips: &'a [Trip]) -> CheckedWriter<'a> {
        CheckedWriter { trips, results: Vec::with_capacity(trips.len()) }
    }

    /// The answers, once every request has one.
    ///
    /// # Errors
    /// [`ProviderError::MissingAnswer`] naming the first request without one.
    pub fn finish(self) -> Result<Vec<RouteResult>, ProviderError> {
        match self.trips.get(self.results.len()) {
            Some(trip) => Err(ProviderError::MissingAnswer(trip.id)),
            None => Ok(self.results),
        }
    }
}

impl RouteWriter for CheckedWriter<'_> {
    fn push(&mut self, request: RequestId, answer: Route<'_>) -> Result<(), ProviderError> {
        let answered = self.results.len();
        let Some(next) = self.trips.get(answered) else {
            return Err(if self.trips.iter().any(|trip| trip.id == request) {
                ProviderError::DuplicateAnswer(request)
            } else {
                ProviderError::OutOfOrder(request)
            });
        };
        if next.id != request {
            return Err(if self.trips[..answered].iter().any(|trip| trip.id == request) {
                ProviderError::DuplicateAnswer(request)
            } else {
                ProviderError::OutOfOrder(request)
            });
        }
        let cap = usize::try_from(next.max_edges).unwrap_or(usize::MAX).min(MAX_PATH_EDGES);
        let (result, refused) = match answer {
            Route::Path(edges) if edges.len() > cap => {
                (RouteResult { request: request.0, kind: ResultKind::Delegate, edges: Vec::new() }, true)
            }
            Route::Path(edges) => (
                RouteResult { request: request.0, kind: ResultKind::Path, edges: edges.iter().map(|e| e.0).collect() },
                false,
            ),
            Route::Unreachable => {
                (RouteResult { request: request.0, kind: ResultKind::Unreachable, edges: Vec::new() }, false)
            }
            Route::Delegate => {
                (RouteResult { request: request.0, kind: ResultKind::Delegate, edges: Vec::new() }, false)
            }
        };
        self.results.push(result);
        if pages_needed(&self.results) > MAX_REPLY_PAGES as usize {
            self.results.pop();
            return Err(ProviderError::Full);
        }
        if refused { Err(ProviderError::PathTooLong(request)) } else { Ok(()) }
    }
}

/// The graph a guest searches: the sealed pages of a [`GraphCache`] and an adjacency index rebuilt only for the
/// tiles an update touched.
#[derive(Default)]
pub(crate) struct Index {
    cell_shift: u8,
    /// The local cells of each topology tile, and each cell's jump targets.
    cells: BTreeMap<u32, Vec<(u8, Vec<u32>)>>,
    adjacency: BTreeMap<u32, Vec<Edge>>,
}

impl Index {
    pub(crate) fn new(cell_shift: u8) -> Index {
        Index { cell_shift, ..Index::default() }
    }

    fn key(&self, page: u32, local: u8) -> u32 {
        let shift = u32::from(self.cell_shift);
        let tiles = shift.saturating_sub(PAGE_TILE_SHIFT);
        let x = (page >> tiles) << PAGE_TILE_SHIFT | u32::from(local >> 4);
        let z = (page & ((1 << tiles) - 1)) << PAGE_TILE_SHIFT | u32::from(local & 15);
        x << shift | z
    }

    fn xz(&self, key: u32) -> (i32, i32) {
        let shift = u32::from(self.cell_shift);
        ((key >> shift).cast_signed(), (key & ((1 << shift) - 1)).cast_signed())
    }

    /// Takes a topology page body (already accepted by the cache) of `page`; `None` removes the tile.
    pub(crate) fn set_topology(&mut self, page: u32, body: Option<&[u8]>) {
        match body.and_then(parse_cells) {
            Some(cells) => self.cells.insert(page, cells),
            None => self.cells.remove(&page),
        };
    }

    /// Rebuilds the adjacency of the cells of `pages` from the sealed `cache`.
    pub(crate) fn rebuild(&mut self, cache: &GraphCache, pages: impl IntoIterator<Item = u32>) {
        let side = 1i32 << self.cell_shift;
        for page in pages {
            let first = self.key(page, 0);
            let last = self.key(page, 255);
            let stale: Vec<u32> = self
                .adjacency
                .range(first..=last)
                .map(|(&key, _)| key)
                .filter(|&key| self.page_of(key) == page)
                .collect();
            for key in stale {
                self.adjacency.remove(&key);
            }
            let Some(cells) = self.cells.get(&page) else { continue };
            let mut built = Vec::with_capacity(cells.len());
            for (local, jumps) in cells {
                let key = self.key(page, *local);
                let (x, z) = self.xz(key);
                let edges = cache
                    .outgoing(key)
                    .into_iter()
                    .filter_map(|id| match GraphEdge::of(id) {
                        GraphEdge::Step { travel, side: exit, .. } => {
                            let (dx, dz) = [(-1, 0), (0, -1), (1, 0), (0, 1)][usize::from(exit)];
                            let (nx, nz) = (x + dx, z + dz);
                            let inside = (0..side).contains(&nx) && (0..side).contains(&nz);
                            inside.then(|| Edge {
                                id: EdgeId(id),
                                to: NodeId((nx.cast_unsigned() << self.cell_shift) | nz.cast_unsigned()),
                                mode: travel,
                                cost_ms: cache.cost_ms(key, travel).unwrap_or(0),
                                allowed: true,
                            })
                        }
                        GraphEdge::Jump { index, .. } => jumps.get(usize::from(index)).map(|&to| Edge {
                            id: EdgeId(id),
                            to: NodeId(to),
                            mode: JUMP_MODE,
                            cost_ms: 0,
                            allowed: true,
                        }),
                    })
                    .collect();
                built.push((key, edges));
            }
            self.adjacency.extend(built);
        }
    }

    fn page_of(&self, key: u32) -> u32 {
        let shift = u32::from(self.cell_shift);
        let tiles = shift.saturating_sub(PAGE_TILE_SHIFT);
        let (x, z) = (key >> shift, key & ((1 << shift) - 1));
        (x >> PAGE_TILE_SHIFT) << tiles | (z >> PAGE_TILE_SHIFT)
    }

    /// The published nodes inside `rect`, in key order.
    fn nodes_in(&self, rect: &RouteRect) -> Vec<NodeId> {
        let side = (1i32 << self.cell_shift) - 1;
        let (x1, x2) = (i32::from(rect.x1).max(0), i32::from(rect.x2).min(side));
        let (z1, z2) = (i32::from(rect.z1).max(0), i32::from(rect.z2).min(side));
        let mut nodes = Vec::new();
        for x in x1..=x2 {
            if z1 > z2 {
                break;
            }
            let base = x.cast_unsigned() << self.cell_shift;
            let range = (base | z1.cast_unsigned())..=(base | z2.cast_unsigned());
            nodes.extend(self.adjacency.range(range).map(|(&key, _)| NodeId(key)));
        }
        nodes
    }
}

/// The local cells and jump targets of a topology body (layout in [`super::graph`]).
fn parse_cells(body: &[u8]) -> Option<Vec<(u8, Vec<u32>)>> {
    let mut rest = body;
    let mut take = |n: usize| -> Option<&[u8]> {
        let (head, tail) = rest.split_at_checked(n)?;
        rest = tail;
        Some(head)
    };
    let count = u16::from_le_bytes(take(2)?.try_into().ok()?);
    let mut cells = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let local = take(1)?[0];
        let types = u16::from_le_bytes(take(2)?.try_into().ok()?);
        take(2 * types.count_ones() as usize)?;
        let jumps = take(1)?[0];
        let targets = (0..jumps)
            .map(|_| take(4).and_then(|b| b.try_into().ok()).map(u32::from_le_bytes))
            .collect::<Option<Vec<u32>>>()?;
        cells.push((local, targets));
    }
    Some(cells)
}

/// A [`TrafficWorld`] over an [`Index`] and its sealed cache, with the start nodes of each trip of one solve.
pub(crate) struct World<'a> {
    pub(crate) cache: &'a GraphCache,
    pub(crate) index: &'a Index,
    starts: Vec<(RequestId, Vec<NodeId>)>,
}

impl<'a> World<'a> {
    /// The world for `requests`, and their trips.
    pub(crate) fn new(cache: &'a GraphCache, index: &'a Index, requests: &[RouteRequest]) -> (World<'a>, Vec<Trip>) {
        let mut starts = Vec::with_capacity(requests.len());
        let trips = requests
            .iter()
            .map(|request| {
                let mut nodes = index.nodes_in(&request.start);
                nodes.retain(|node| {
                    let (x, z) = index.xz(node.0);
                    !is_corner(&request.start, x, z)
                });
                let trip = Trip {
                    id: RequestId(request.id),
                    from: nodes.first().copied(),
                    start: request.start.clone(),
                    goal: request.goal.clone(),
                    start_modes: request.start_types,
                    allowed_modes: request.allowed_types,
                    max_edges: request.max_edges,
                };
                starts.push((trip.id, nodes));
                trip
            })
            .collect();
        (World { cache, index, starts }, trips)
    }
}

impl TrafficWorld for World<'_> {
    fn outgoing(&self, node: NodeId) -> &[Edge] {
        self.index.adjacency.get(&node.0).map_or(&[], Vec::as_slice)
    }

    fn may_follow(&self, prev: EdgeId, next: EdgeId) -> bool {
        self.cache.may_follow(prev.0, next.0)
    }

    fn is_goal(&self, trip: &Trip, node: NodeId) -> bool {
        let (x, z) = self.index.xz(node.0);
        let goal = &trip.goal;
        (i32::from(goal.x1)..=i32::from(goal.x2)).contains(&x)
            && (i32::from(goal.z1)..=i32::from(goal.z2)).contains(&z)
            && !is_corner(goal, x, z)
    }

    fn starts(&self, trip: &Trip) -> &[NodeId] {
        self.starts.iter().find(|(id, _)| *id == trip.id).map_or(&[], |(_, nodes)| nodes.as_slice())
    }
}
