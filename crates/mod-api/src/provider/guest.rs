//! The guest side of the provider hook: one frame in, one or more reply frames out, routed by operation to the mod's
//! [`TrafficRoutes`] or, for the operations of `economy.demand@1`, to its [`DemandModel`](super::economy::DemandModel).
//!
//! [`Driver`] owns the provider, the [`GraphCache`] of the published pages and the adjacency index. It enforces the
//! update order (`Begin`, every announced `Page`, `Seal`), echoes the request's identity in every reply, and turns
//! every failure into an [`ErrorRecord`]. It uses no host import: a provider instance links only `log` and the
//! registration imports. The same driver runs natively in [`super::testing::Harness`].

use std::cell::{Cell, RefCell};

use super::economy::MakeDemand;
use super::graph::GraphCache;
use super::schema::{
    AckRecord, ClosedRecord, ERROR_CONTEXT_BYTES, Envelope, ErrorCode, ErrorRecord, HEADER_BYTES, PageKind, ProviderOp,
    ProviderReply, ReadyRecord, RequestBody, RouteRequest, read_frame, write_frame,
};
use super::sdk::{CheckedWriter, Index, ProviderError, TrafficRoutes, World, layout_pages};
use crate::wire::Wire;

/// The slot the SDK's providers implement.
pub const ROUTES_SLOT: &str = "traffic.routes";
/// Its major.
pub const ROUTES_MAJOR: u16 = 1;

/// Makes the module's provider.
pub type MakeRoutes = fn() -> Box<dyn TrafficRoutes>;

thread_local! {
    /// The provider of a wasm guest: its maker (set at registration) and its driver (made at `Open`).
    static PROVIDER: RefCell<(Option<MakeRoutes>, Option<Driver>)> = const { RefCell::new((None, None)) };
    /// The demand model maker of a wasm guest (set at registration); a fresh model answers each call.
    static ECONOMY: Cell<Option<MakeDemand>> = const { Cell::new(None) };
}

/// The session state of an opened driver.
struct Opened {
    cache: GraphCache,
    index: Index,
    /// The pages of the open update so far, and the topology bodies it carried (`None`: removed).
    staged: Option<Vec<(u32, Option<Vec<u8>>)>>,
}

/// One provider and the graph it searches.
pub struct Driver {
    routes: Box<dyn TrafficRoutes>,
    opened: Option<Opened>,
}

impl Driver {
    #[must_use]
    pub fn new(routes: Box<dyn TrafficRoutes>) -> Driver {
        Driver { routes, opened: None }
    }

    /// Runs one request frame and leaves the reply frames in `out` (cleared first); whether there is a reply.
    pub fn handle(&mut self, input: &[u8], out: &mut Vec<u8>) -> bool {
        out.clear();
        let request = match read_frame(input) {
            Ok((header, payload)) => (header, payload),
            Err(code) => {
                let header = input.first_chunk::<HEADER_BYTES>().map(Envelope::read).unwrap_or_default();
                return error(&header, code, b"the frame is refused", out);
            }
        };
        let (header, payload) = request;
        let Some(op) = ProviderOp::from_tag(header.op) else {
            return error(&header, ErrorCode::UnknownOp, b"not a request operation", out);
        };
        let Ok(body) = RequestBody::decode_payload(op, payload) else {
            return error(&header, ErrorCode::BadEnvelope, b"the payload does not decode", out);
        };
        match self.run(&header, body, out) {
            Ok(replied) => replied,
            Err((code, context)) => error(&header, code, context, out),
        }
    }

    fn run(
        &mut self,
        header: &Envelope,
        body: RequestBody,
        out: &mut Vec<u8>,
    ) -> Result<bool, (ErrorCode, &'static [u8])> {
        match body {
            RequestBody::Open(record) => {
                let ready = ReadyRecord {
                    system: record.system,
                    columns: record.columns & self.routes.columns(),
                    workspace_bytes: self.routes.workspace_bytes(),
                };
                let mut cache = GraphCache::new();
                cache.open(&record);
                let index = Index::new(record.cell_shift);
                self.opened = Some(Opened { cache, index, staged: None });
                Ok(reply(header, ProviderReply::Ready, &ready, out))
            }
            RequestBody::Close(_) => {
                self.opened = None;
                Ok(reply(header, ProviderReply::Closed, &ClosedRecord {}, out))
            }
            // The host drops a cancelled solve itself; a simple solve never stages work, so there is nothing to drop.
            RequestBody::Cancel(_) => Ok(false),
            RequestBody::DemandModifiers(_) => Err((ErrorCode::UnknownOp, b"not a route operation".as_slice())),
            body => {
                let opened =
                    self.opened.as_mut().ok_or((ErrorCode::UnknownOp, b"the session is not open".as_slice()))?;
                opened.run(header, body, self.routes.as_mut(), out)
            }
        }
    }
}

impl Opened {
    fn run(
        &mut self,
        header: &Envelope,
        body: RequestBody,
        routes: &mut dyn TrafficRoutes,
        out: &mut Vec<u8>,
    ) -> Result<bool, (ErrorCode, &'static [u8])> {
        match body {
            RequestBody::Begin(begin) => {
                self.cache.begin(&begin).map_err(|code| (code, b"the update cannot start".as_slice()))?;
                self.staged = Some(Vec::new());
                Ok(reply(header, ProviderReply::Ack, &AckRecord { part: 0, digest: 0 }, out))
            }
            RequestBody::Page(page) => {
                let Some(staged) = self.staged.as_mut() else {
                    return Err((ErrorCode::OutOfOrderPage, b"no update is open"));
                };
                let index = u32::try_from(staged.len()).unwrap_or(u32::MAX);
                if let Err(code) = self.cache.page(&page) {
                    self.staged = None;
                    return Err((code, b"the page is refused"));
                }
                staged.push(match page.kind {
                    PageKind::Topology => (page.page, Some(page.body)),
                    PageKind::Tombstone => (page.page, None),
                    // A dynamic page changes costs only: the tile is rebuilt without replacing its topology.
                    PageKind::Dynamic => (page.page | DYNAMIC_ONLY, None),
                });
                Ok(reply(header, ProviderReply::Ack, &AckRecord { part: index, digest: 0 }, out))
            }
            RequestBody::Seal(seal) => {
                let staged = self.staged.take().ok_or((ErrorCode::OutOfOrderPage, b"no update is open".as_slice()))?;
                let digest = self.cache.seal(&seal).map_err(|code| (code, b"the seal is refused".as_slice()))?;
                let mut touched = Vec::with_capacity(staged.len());
                for (page, body) in staged {
                    if page & DYNAMIC_ONLY == 0 {
                        self.index.set_topology(page, body.as_deref());
                    }
                    touched.push(page & !DYNAMIC_ONLY);
                }
                touched.sort_unstable();
                touched.dedup();
                self.index.rebuild(&self.cache, touched);
                Ok(reply(header, ProviderReply::Ack, &AckRecord { part: 0, digest }, out))
            }
            RequestBody::Solve(solve) => {
                if self.staged.is_some() || self.cache.revision() != Some((header.graph, header.inputs)) {
                    return Err((ErrorCode::MissingBase, b"the solve names a revision this cache does not hold"));
                }
                solve_into(header, &self.cache, &self.index, &solve.requests, routes, out)
            }
            RequestBody::Continue(_) => Err((ErrorCode::UnknownOp, b"no solve is staged")),
            RequestBody::Open(_) | RequestBody::Close(_) | RequestBody::Cancel(_) | RequestBody::DemandModifiers(_) => {
                Err((ErrorCode::UnknownOp, b"handled by the driver"))
            }
        }
    }
}

/// The top bit of a staged page id: the page was dynamic only (page ids are below `2^20` for a 1024-cell map).
const DYNAMIC_ONLY: u32 = 1 << 31;

fn solve_into(
    header: &Envelope,
    cache: &GraphCache,
    index: &Index,
    requests: &[RouteRequest],
    routes: &mut dyn TrafficRoutes,
    out: &mut Vec<u8>,
) -> Result<bool, (ErrorCode, &'static [u8])> {
    let (world, trips) = World::new(cache, index, requests);
    let mut writer = CheckedWriter::new(&trips);
    let solved = routes.solve(&world, &trips, &mut writer);
    let results = match solved.and_then(|()| writer.finish()) {
        Ok(results) => results,
        Err(ProviderError::Full) => return Err((ErrorCode::CapacityExceeded, b"the answers do not fit 16 pages")),
        Err(_) => return Err((ErrorCode::ProviderError, b"the provider failed")),
    };
    let pages = layout_pages(&results);
    let count = u32::try_from(pages.len()).unwrap_or(u32::MAX);
    for (part, page) in (0..count).zip(&pages) {
        let header = Envelope { op: ProviderReply::Results.tag(), part, count, ..header.clone() };
        if write_frame(header, page, out).is_err() {
            out.clear();
            return Err((ErrorCode::CapacityExceeded, b"a reply page is over the frame"));
        }
    }
    Ok(true)
}

/// Writes one reply frame echoing `request`'s identity.
pub(super) fn reply(request: &Envelope, op: ProviderReply, body: &impl Wire, out: &mut Vec<u8>) -> bool {
    let header = Envelope { op: op.tag(), part: 0, count: 1, ..request.clone() };
    write_frame(header, body, out).is_ok()
}

/// Writes an error reply echoing `request`'s identity.
pub(super) fn error(request: &Envelope, code: ErrorCode, context: &[u8], out: &mut Vec<u8>) -> bool {
    out.clear();
    let record = ErrorRecord {
        code: code.raw(),
        op: request.op,
        context: context[..context.len().min(ERROR_CONTEXT_BYTES)].to_vec(),
    };
    let header = Envelope { version: 1, flags: 0, ..request.clone() };
    reply(&header, ProviderReply::Error, &record, out)
}

/// The route slot as a system name, `system@major`.
pub const ROUTES_TARGET: &str = "traffic.routes@1";
/// The demand slot as a system name, `system@major`.
pub const ECONOMY_TARGET: &str = "economy.demand@1";

/// Registers the system `name` as replacing `target` (`system@major`), the replacement the module's provider
/// implements, unless the mod's own `Hooks::register` already registered a system replacing `target` (that one wins
/// and nothing is declared twice). `export!` calls it after the mod registered and before the provider is declared,
/// with `name` the crate's name (`CARGO_CRATE_NAME`) or the `name = "..."` it was given: the manifest's
/// `[[providers]]` row must carry the same name.
#[cfg(any(target_arch = "wasm32", test))]
pub fn claim_slot(name: &'static str, target: &'static str) {
    crate::guest::declare_replacement(name, target);
}

/// Registers the module's provider: keeps its maker for `Open` and declares it to the host (declaration kind 6) for
/// `traffic.routes@1`. Called by `export!` after the mod registered (the replacement it implements is declared
/// first).
#[cfg(any(target_arch = "wasm32", test))]
pub fn install(make: MakeRoutes) {
    let routes = make();
    crate::guest::declare_provider(&super::schema::ProviderDecl {
        slot: ROUTES_SLOT.to_owned(),
        major: ROUTES_MAJOR,
        contract: super::schema::PROVIDER_CONTRACT,
        workspace_bytes: routes.workspace_bytes(),
        columns: routes.columns(),
    });
    PROVIDER.with(|provider| *provider.borrow_mut() = (Some(make), None));
}

/// Registers the module's demand model: keeps its maker and declares it to the host (declaration kind 6) for
/// `economy.demand@1`. Called by `export!` after the mod registered (the replacement it implements is declared
/// first).
#[cfg(any(target_arch = "wasm32", test))]
pub fn install_economy(make: MakeDemand) {
    crate::guest::declare_provider(&super::economy::economy_decl());
    ECONOMY.with(|economy| economy.set(Some(make)));
}

/// Runs one provider frame and leaves the reply frames in `out` (cleared first); whether there is a reply. The
/// demand operation goes to a fresh demand model when the module installed one; every other frame goes to the route
/// driver, which answers the demand operation `UnknownOp`. A guest without the provider a frame needs answers
/// nothing, which the host treats as a fault for every required operation. `Open` makes a fresh route provider and
/// each demand call a fresh model, so no hidden state of a previous session or call decides an answer.
pub fn dispatch(input: &[u8], out: &mut Vec<u8>) -> bool {
    out.clear();
    let op = input.get(2..4).map(|op| u16::from_le_bytes([op[0], op[1]]));
    if op == Some(ProviderOp::DemandModifiers.tag())
        && let Some(make) = ECONOMY.with(Cell::get)
    {
        return super::economy::respond(make().as_mut(), input, out);
    }
    PROVIDER.with(|provider| {
        let mut provider = provider.borrow_mut();
        let (make, driver) = &mut *provider;
        let Some(make) = *make else { return false };
        let opening = op == Some(ProviderOp::Open.tag());
        if opening || driver.is_none() {
            *driver = Some(Driver::new(make()));
        }
        driver.as_mut().is_some_and(|driver| driver.handle(input, out))
    })
}
