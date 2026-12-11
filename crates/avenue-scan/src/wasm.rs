//! WebAssembly policy: the module must validate under exactly the features the engine accepts, import only the
//! host functions the engine links (with their exact signatures), export the functions the engine calls, and stay
//! inside structural limits that keep compiling it cheap. An operator audit reports bulk-memory loops that fuel
//! metering undercharges.

use std::collections::BTreeMap;

use serde::Serialize;
use sha2::{Digest, Sha256};
use wasmparser::types::{EntityType, TypesRef};
use wasmparser::{
    CompositeInnerType, DataKind, ExternalKind, FuncType, FunctionBody, Import, Operator, Parser, Payload, TypeRef,
    ValType, Validator, WasmFeatures,
};

use crate::manifest::escape;
use crate::report::{Findings, Severity};

/// A value type of the host ABI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AbiType {
    I32,
    I64,
    F32,
}

impl AbiType {
    fn matches(self, ty: ValType) -> bool {
        matches!((self, ty), (AbiType::I32, ValType::I32) | (AbiType::I64, ValType::I64) | (AbiType::F32, ValType::F32))
    }

    fn name(self) -> &'static str {
        match self {
            AbiType::I32 => "i32",
            AbiType::I64 => "i64",
            AbiType::F32 => "f32",
        }
    }
}

/// One function of the boundary between the guest and the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbiFunction {
    pub name: &'static str,
    pub params: &'static [AbiType],
    pub results: &'static [AbiType],
}

impl AbiFunction {
    /// Whether a module's function type is exactly this signature.
    pub fn matches(&self, ty: &FuncType) -> bool {
        fn same(abi: &[AbiType], wasm: &[ValType]) -> bool {
            abi.len() == wasm.len() && abi.iter().zip(wasm).all(|(a, w)| a.matches(*w))
        }
        same(self.params, ty.params()) && same(self.results, ty.results())
    }

    /// The signature as `(i32, i32) -> i32`.
    pub fn signature(&self) -> String {
        let list = |types: &[AbiType]| types.iter().map(|t| t.name()).collect::<Vec<_>>().join(", ");
        format!("({}) -> ({})", list(self.params), list(self.results))
    }
}

use AbiType::{F32, I32, I64};

/// The module the guest imports the host's functions from (`av_mods::names::IMPORT_MODULE`).
pub const IMPORT_MODULE: &str = "host";
/// Every function the engine links into a guest (`av_mods::wasm::imports::link`), with its exact signature.
pub const HOST_IMPORTS: &[AbiFunction] = &[
    AbiFunction { name: "car", params: &[I32, I32], results: &[] },
    AbiFunction { name: "command", params: &[I32, I32], results: &[] },
    AbiFunction { name: "declare", params: &[I32, I32, I32], results: &[] },
    AbiFunction { name: "job_output", params: &[I32, I32], results: &[] },
    AbiFunction { name: "log", params: &[I32, I32], results: &[] },
    AbiFunction { name: "query", params: &[I32, I32], results: &[I32] },
    AbiFunction { name: "rand", params: &[], results: &[I32] },
    AbiFunction { name: "share", params: &[F32], results: &[] },
    AbiFunction { name: "spawn_job", params: &[I32, I32, I32, I32], results: &[I32] },
    AbiFunction { name: "subscribe", params: &[I32], results: &[] },
    AbiFunction { name: "view", params: &[I32, I32, I32], results: &[I32] },
    AbiFunction { name: "view_into", params: &[I32, I32, I32, I32, I32], results: &[I32] },
    AbiFunction { name: "view_read", params: &[I32], results: &[] },
];
/// Every function the engine calls on a guest (`av_mods::wasm::instance`); all of them are required.
pub const GUEST_EXPORTS: &[AbiFunction] = &[
    AbiFunction { name: "mod_api", params: &[], results: &[I32] },
    AbiFunction { name: "mod_alloc", params: &[I32], results: &[I32] },
    AbiFunction { name: "mod_free", params: &[I32, I32], results: &[] },
    AbiFunction { name: "mod_register", params: &[], results: &[] },
    AbiFunction { name: "mod_call", params: &[I32, I32, I32], results: &[I64] },
    AbiFunction { name: "mod_job", params: &[I32, I32, I32], results: &[] },
];
/// Functions the engine calls on a guest when they are there (`av_mods::wasm::describe`): the settings schema,
/// read in a sandbox with no host function.
pub const OPTIONAL_GUEST_EXPORTS: &[AbiFunction] =
    &[AbiFunction { name: "avenue_describe_settings", params: &[], results: &[I64] }];
/// The memory the guest exports for the host to read and write.
pub const GUEST_MEMORY: &str = "memory";

/// The proposals the engine's wasmtime accepts and that real mods use: WebAssembly 2.0 (bulk memory, reference
/// types, sign extension, saturating conversions, multi-value, SIMD) plus the small additions current compilers
/// emit by default. Threads, relaxed SIMD, memory64, multi-memory, GC, exceptions, tail calls, stack switching and
/// the component model are refused.
pub const ENGINE_FEATURES: WasmFeatures = WasmFeatures::WASM2
    .union(WasmFeatures::BULK_MEMORY_OPT)
    .union(WasmFeatures::CALL_INDIRECT_OVERLONG)
    .union(WasmFeatures::EXTENDED_CONST);

/// Every limit of the WebAssembly policy in one place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WasmPolicy {
    /// The largest module.
    pub max_module_bytes: usize,
    /// The most functions a module may define.
    pub max_functions: u32,
    /// The most types a module may declare.
    pub max_types: u32,
    /// The largest single function body.
    pub max_body_bytes: u64,
    /// The most code bytes in all bodies together.
    pub max_total_code_bytes: u64,
    /// The most locals one function may declare.
    pub max_locals_per_function: u64,
    /// The most targets one `br_table` may have.
    pub max_br_table_targets: u32,
    /// The most memories; the engine's limiter allows one.
    pub max_memories: usize,
    /// The largest initial memory in 64 KiB pages: the engine's 64 MiB store limit.
    pub max_memory_pages: u64,
    /// The most tables; the engine's limiter allows four.
    pub max_tables: usize,
    /// The largest initial table: the engine's element limit.
    pub max_table_elements: u64,
    /// The most bytes of custom sections other than debug information.
    pub max_custom_bytes: u64,
    /// The bulk-memory length, as a constant operand, above which a bulk operation inside a loop is reported.
    pub large_bulk_bytes: u32,
}

impl Default for WasmPolicy {
    fn default() -> WasmPolicy {
        WasmPolicy {
            max_module_bytes: 64 << 20,
            max_functions: 50_000,
            max_types: 50_000,
            max_body_bytes: 1 << 20,
            max_total_code_bytes: 12 << 20,
            max_locals_per_function: 10_000,
            max_br_table_targets: 65_536,
            max_memories: 1,
            max_memory_pages: 1024,
            max_tables: 4,
            max_table_elements: 100_000,
            max_custom_bytes: 1 << 20,
            large_bulk_bytes: 1 << 20,
        }
    }
}

/// What the module is, as the report shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WasmSummary {
    pub path: String,
    pub size: u64,
    pub sha256: String,
    /// Whether the module validated under [`ENGINE_FEATURES`].
    pub valid: bool,
    pub imports: Vec<WasmImport>,
    pub exports: Vec<WasmExport>,
    pub types: u32,
    pub defined_functions: u32,
    pub memories: Vec<WasmMemory>,
    pub tables: Vec<WasmTable>,
    pub code_bytes: u64,
    pub largest_body_bytes: u64,
    pub most_locals: u64,
    pub data_segments: u32,
    pub data_bytes: u64,
    pub custom_sections: Vec<WasmCustomSection>,
    pub has_start: bool,
    pub operators: OperatorStats,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WasmImport {
    pub module: String,
    pub name: String,
    pub kind: &'static str,
    pub signature: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WasmExport {
    pub name: String,
    pub kind: &'static str,
    pub signature: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WasmMemory {
    pub initial_pages: u64,
    pub maximum_pages: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WasmTable {
    pub initial: u64,
    pub maximum: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct WasmCustomSection {
    pub name: String,
    pub size: u64,
}

/// Counts from the operator audit.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct OperatorStats {
    pub loops: u64,
    /// `memory.fill`, `memory.copy`, `memory.init`, `table.fill`, `table.copy` and `table.init`.
    pub bulk_operations: u64,
    pub bulk_operations_in_loops: u64,
    /// Bulk operations inside a loop whose length is a large constant.
    pub large_bulk_operations_in_loops: u64,
    /// Loops with a bulk operation and no conditional branch, return or trap anywhere inside.
    pub unconditional_bulk_loops: u64,
    pub memory_grow: u64,
    pub call_indirect: u64,
}

/// Checks a module against the policy. Every problem is a finding; the summary says what was learned.
pub(crate) fn check(path: &str, bytes: &[u8], policy: &WasmPolicy, findings: &mut Findings) -> WasmSummary {
    let mut summary = WasmSummary {
        path: path.to_owned(),
        size: bytes.len() as u64,
        sha256: crate::hex(&Sha256::digest(bytes)),
        ..WasmSummary::default()
    };
    if bytes.len() > policy.max_module_bytes {
        findings.add(
            "W011",
            Severity::Reject,
            path,
            format!("{} bytes, over the {} a module may have", bytes.len(), policy.max_module_bytes),
        );
        return summary;
    }
    if !bytes.starts_with(b"\0asm\x01\0\0\0") {
        let message = if bytes.starts_with(b"\0asm") {
            "a WebAssembly component or unknown binary version: only core modules run"
        } else {
            "not a WebAssembly module: bad magic bytes"
        };
        findings.add("W001", Severity::Reject, path, message);
        return summary;
    }
    match survey(path, bytes, policy, &mut summary, findings) {
        Err(error) => {
            findings.add("W001", Severity::Reject, path, format!("malformed module: {error}"));
            return summary;
        }
        // A module over a structural limit is not validated: that work is what the limits protect.
        Ok(false) => return summary,
        Ok(true) => {}
    }
    match Validator::new_with_features(ENGINE_FEATURES).validate_all(bytes) {
        Err(error) => {
            findings.add("W001", Severity::Reject, path, format!("invalid module: {error}"));
            return summary;
        }
        Ok(types) => {
            summary.valid = true;
            check_abi(path, types.as_ref(), &mut summary, findings);
        }
    }
    if let Err(error) = audit_operators(path, bytes, policy, &mut summary.operators, findings) {
        findings.add("W001", Severity::Reject, path, format!("malformed code: {error}"));
    }
    summary
}

/// One pass over the sections: fills the summary, applies the import-name policy and the structural limits.
/// Returns whether the module is within every limit.
fn survey(
    path: &str,
    bytes: &[u8],
    policy: &WasmPolicy,
    summary: &mut WasmSummary,
    findings: &mut Findings,
) -> wasmparser::Result<bool> {
    let mut within = true;
    let mut active_segments = Vec::new();
    let (mut debug_bytes, mut other_custom_bytes) = (0u64, 0u64);
    let mut custom_findings = Vec::new();
    for payload in Parser::new(0).parse_all(bytes) {
        match payload? {
            Payload::TypeSection(reader) => {
                summary.types = reader.count();
                if summary.types > policy.max_types {
                    within &= refuse(
                        findings,
                        path,
                        "W020",
                        format!("{} types, over the {} allowed", summary.types, policy.max_types),
                    );
                }
            }
            Payload::ImportSection(reader) => {
                for import in reader.into_imports() {
                    let import = import?;
                    summary.imports.push(WasmImport {
                        module: import.module.to_owned(),
                        name: import.name.to_owned(),
                        kind: type_ref_kind(import.ty),
                        signature: None,
                    });
                    check_import_name(path, &import, findings);
                }
            }
            Payload::FunctionSection(reader) => {
                summary.defined_functions = reader.count();
                if summary.defined_functions > policy.max_functions {
                    let message = format!(
                        "{} functions, over the {} allowed (compile-time denial of service)",
                        summary.defined_functions, policy.max_functions
                    );
                    within &= refuse(findings, path, "W020", message);
                }
            }
            Payload::TableSection(reader) => {
                for table in reader {
                    let table = table?;
                    summary.tables.push(WasmTable { initial: table.ty.initial, maximum: table.ty.maximum });
                }
            }
            Payload::MemorySection(reader) => {
                for memory in reader {
                    let memory = memory?;
                    summary.memories.push(WasmMemory { initial_pages: memory.initial, maximum_pages: memory.maximum });
                }
            }
            Payload::ExportSection(reader) => {
                for export in reader {
                    let export = export?;
                    summary.exports.push(WasmExport {
                        name: export.name.to_owned(),
                        kind: external_kind(export.kind),
                        signature: None,
                    });
                }
            }
            Payload::StartSection { .. } => summary.has_start = true,
            Payload::DataSection(reader) => {
                for data in reader {
                    let data = data?;
                    summary.data_segments += 1;
                    summary.data_bytes += data.data.len() as u64;
                    if let DataKind::Active { memory_index: 0, offset_expr } = data.kind
                        && let Ok(Operator::I32Const { value }) = offset_expr.get_operators_reader().read()
                    {
                        active_segments.push((u64::from(value.cast_unsigned()), data.data.len() as u64));
                    }
                }
            }
            Payload::CodeSectionEntry(body) => {
                let size = body.range().end - body.range().start;
                summary.code_bytes += size;
                summary.largest_body_bytes = summary.largest_body_bytes.max(size);
                let mut locals = 0u64;
                for group in body.get_locals_reader()? {
                    locals += u64::from(group?.0);
                }
                summary.most_locals = summary.most_locals.max(locals);
            }
            Payload::CustomSection(reader) => {
                let (name, size) = (reader.name().to_owned(), reader.data().len() as u64);
                match custom_section_class(&name) {
                    CustomClass::Debug => debug_bytes += size,
                    CustomClass::Known => other_custom_bytes += size,
                    CustomClass::Linking => {
                        other_custom_bytes += size;
                        custom_findings
                            .push(format!("linker section `{}`: an object file, not a module", escape(&name)));
                    }
                    CustomClass::Unknown => {
                        other_custom_bytes += size;
                        custom_findings.push(format!("unknown custom section `{}` ({size} bytes)", escape(&name)));
                    }
                }
                summary.custom_sections.push(WasmCustomSection { name, size });
            }
            _ => {}
        }
    }

    if summary.largest_body_bytes > policy.max_body_bytes {
        let message = format!(
            "a function body of {} bytes, over the {} allowed (compile-time denial of service)",
            summary.largest_body_bytes, policy.max_body_bytes
        );
        within &= refuse(findings, path, "W021", message);
    }
    if summary.code_bytes > policy.max_total_code_bytes {
        let message = format!("{} code bytes, over the {} allowed", summary.code_bytes, policy.max_total_code_bytes);
        within &= refuse(findings, path, "W022", message);
    }
    if summary.most_locals > policy.max_locals_per_function {
        let message = format!(
            "a function with {} locals, over the {} allowed",
            summary.most_locals, policy.max_locals_per_function
        );
        within &= refuse(findings, path, "W023", message);
    }
    if summary.has_start {
        within &= refuse(
            findings,
            path,
            "W010",
            "start function: it would run before the engine checks the API version".to_owned(),
        );
    }
    if summary.memories.len() > policy.max_memories {
        let message = format!("{} memories; the engine allows {}", summary.memories.len(), policy.max_memories);
        within &= refuse(findings, path, "W014", message);
    }
    for memory in &summary.memories {
        if memory.initial_pages > policy.max_memory_pages {
            let message = format!(
                "memory starts at {} pages, over the engine's {} (instantiation always fails)",
                memory.initial_pages, policy.max_memory_pages
            );
            within &= refuse(findings, path, "W015", message);
        } else if memory.maximum_pages.is_some_and(|max| max > policy.max_memory_pages) {
            findings.add(
                "W016",
                Severity::Info,
                path,
                format!("memory may grow past {} pages; the engine stops it there", policy.max_memory_pages),
            );
        }
    }
    if summary.tables.len() > policy.max_tables {
        within &= refuse(
            findings,
            path,
            "W017",
            format!("{} tables; the engine allows {}", summary.tables.len(), policy.max_tables),
        );
    }
    if let Some(table) = summary.tables.iter().find(|t| t.initial > policy.max_table_elements) {
        let message = format!("a table of {} elements, over the engine's {}", table.initial, policy.max_table_elements);
        within &= refuse(findings, path, "W018", message);
    }
    if let Some(memory) = summary.memories.first() {
        let size = memory.initial_pages.saturating_mul(65_536);
        if active_segments.iter().any(|&(offset, length)| offset + length > size) {
            within &= refuse(
                findings,
                path,
                "W025",
                "a data segment ends past the memory: instantiation always fails".to_owned(),
            );
        }
    }
    for message in custom_findings {
        findings.add("W040", Severity::Warn, path, message);
    }
    let module = bytes.len() as u64;
    if other_custom_bytes > policy.max_custom_bytes
        || (other_custom_bytes > 64 << 10 && other_custom_bytes * 4 > module)
    {
        findings.add(
            "W041",
            Severity::Review,
            path,
            format!("custom sections hold {other_custom_bytes} of {module} bytes: room for a hidden payload"),
        );
    }
    if debug_bytes > 0 {
        findings.add("W042", Severity::Info, path, format!("{debug_bytes} bytes of debug information"));
    }
    Ok(within)
}

/// Records a rejection and returns `false`, so a limit check reads `within &= refuse(...)`.
fn refuse(findings: &mut Findings, path: &str, code: &'static str, message: String) -> bool {
    findings.add(code, Severity::Reject, path, message);
    false
}

fn check_import_name(path: &str, import: &Import<'_>, findings: &mut Findings) {
    let (module, name) = (escape(import.module), escape(import.name));
    if import.module.starts_with("wasi") {
        findings.add(
            "W002",
            Severity::Reject,
            path,
            format!("WASI import `{module}.{name}`: mods get no files, clock, network or process access"),
        );
    } else if import.module != IMPORT_MODULE {
        findings.add(
            "W003",
            Severity::Reject,
            path,
            format!("import `{module}.{name}` from a module the engine does not provide"),
        );
    } else if !matches!(import.ty, TypeRef::Func(_) | TypeRef::FuncExact(_)) {
        findings.add(
            "W006",
            Severity::Reject,
            path,
            format!("`host.{name}` imports a {}; the engine provides only functions", type_ref_kind(import.ty)),
        );
    } else if !HOST_IMPORTS.iter().any(|f| f.name == import.name) {
        findings.add("W004", Severity::Reject, path, format!("unknown host function `host.{name}`"));
    }
}

/// Checks the signatures of the host imports and the required exports against the ABI.
fn check_abi(path: &str, types: TypesRef<'_>, summary: &mut WasmSummary, findings: &mut Findings) {
    let func_type = |ty: EntityType| -> Option<&FuncType> {
        let (EntityType::Func(id) | EntityType::FuncExact(id)) = ty else { return None };
        match &types[id].composite_type.inner {
            CompositeInnerType::Func(func) => Some(func),
            _ => None,
        }
    };
    for (module, name, ty) in types.core_imports().into_iter().flatten() {
        let Some(func) = func_type(ty) else { continue };
        if let Some(entry) =
            summary.imports.iter_mut().find(|i| i.module == module && i.name == name && i.signature.is_none())
        {
            entry.signature = Some(signature(func));
        }
        if module == IMPORT_MODULE
            && let Some(expected) = HOST_IMPORTS.iter().find(|f| f.name == name)
            && !expected.matches(func)
        {
            findings.add(
                "W005",
                Severity::Reject,
                path,
                format!(
                    "`host.{name}` is imported as {} but the engine defines {}",
                    signature(func),
                    expected.signature()
                ),
            );
        }
    }
    let exports: BTreeMap<&str, EntityType> = types.core_exports().into_iter().flatten().collect();
    for export in &mut summary.exports {
        if let Some(func) = exports.get(export.name.as_str()).copied().and_then(func_type) {
            export.signature = Some(signature(func));
        }
    }
    for expected in GUEST_EXPORTS {
        match exports.get(expected.name).copied() {
            None => findings.add(
                "W007",
                Severity::Reject,
                path,
                format!("no `{}` export: the engine calls it", expected.name),
            ),
            Some(ty) => match func_type(ty) {
                Some(func) if expected.matches(func) => {}
                found => findings.add(
                    "W008",
                    Severity::Reject,
                    path,
                    format!(
                        "export `{}` is {} but the engine calls it as {}",
                        expected.name,
                        found.map_or_else(|| "not a function".to_owned(), signature),
                        expected.signature()
                    ),
                ),
            },
        }
    }
    for optional in OPTIONAL_GUEST_EXPORTS {
        let Some(ty) = exports.get(optional.name).copied() else { continue };
        match func_type(ty) {
            Some(func) if optional.matches(func) => {}
            found => findings.add(
                "W019",
                Severity::Warn,
                path,
                format!(
                    "export `{}` is {} but the engine calls it as {}: the settings it declares are not read",
                    optional.name,
                    found.map_or_else(|| "not a function".to_owned(), signature),
                    optional.signature()
                ),
            ),
        }
    }
    match exports.get(GUEST_MEMORY) {
        Some(EntityType::Memory(_)) => {}
        Some(_) => findings.add("W008", Severity::Reject, path, "export `memory` is not a memory"),
        None => {
            findings.add("W007", Severity::Reject, path, "no `memory` export: the engine reads the guest through it");
        }
    }
    for (name, ty) in &exports {
        if matches!(ty, EntityType::Table(_)) {
            findings.add(
                "W012",
                Severity::Warn,
                path,
                format!("exports table `{}`: the engine never uses it", escape(name)),
            );
        }
    }
}

/// Walks every function body: counts bulk-memory work, memory growth and indirect calls, and reports loops that
/// can repeat large bulk operations. Fuel charges one unit per bulk operation whatever its length, so such a loop
/// can run far longer than its fuel suggests.
fn audit_operators(
    path: &str,
    bytes: &[u8],
    policy: &WasmPolicy,
    stats: &mut OperatorStats,
    findings: &mut Findings,
) -> wasmparser::Result<()> {
    let mut index = 0u32;
    for payload in Parser::new(0).parse_all(bytes) {
        if let Payload::CodeSectionEntry(body) = payload? {
            audit_body(path, index, &body, policy, stats, findings)?;
            index += 1;
        }
    }
    Ok(())
}

/// One open block of a function body during the audit.
struct Frame {
    is_loop: bool,
    /// A conditional branch, return or trap was seen inside it.
    exits: bool,
    /// A bulk operation was seen inside it.
    bulk: bool,
}

fn audit_body(
    path: &str,
    index: u32,
    body: &FunctionBody<'_>,
    policy: &WasmPolicy,
    stats: &mut OperatorStats,
    findings: &mut Findings,
) -> wasmparser::Result<()> {
    let mut frames = vec![Frame { is_loop: false, exits: false, bulk: false }];
    let mut loop_depth = 0usize;
    let mut last_const: Option<u32> = None;
    let (mut reported_large, mut reported_unconditional, mut reported_table) = (false, false, false);
    let mut reader = body.get_operators_reader()?;
    while !reader.eof() {
        let op = reader.read()?;
        let exits = matches!(
            op,
            Operator::BrIf { .. }
                | Operator::BrTable { .. }
                | Operator::If { .. }
                | Operator::Return
                | Operator::Unreachable
                | Operator::ReturnCall { .. }
                | Operator::ReturnCallIndirect { .. }
                | Operator::ReturnCallRef { .. }
                | Operator::BrOnNull { .. }
                | Operator::BrOnNonNull { .. }
                | Operator::BrOnCast { .. }
                | Operator::BrOnCastFail { .. }
                | Operator::Throw { .. }
                | Operator::ThrowRef
        );
        if exits {
            for frame in &mut frames {
                frame.exits = true;
            }
        }
        match &op {
            Operator::Block { .. } | Operator::If { .. } | Operator::Try { .. } | Operator::TryTable { .. } => {
                frames.push(Frame { is_loop: false, exits: false, bulk: false });
            }
            Operator::Loop { .. } => {
                stats.loops += 1;
                loop_depth += 1;
                frames.push(Frame { is_loop: true, exits: false, bulk: false });
            }
            Operator::End => {
                if let Some(frame) = frames.pop()
                    && frame.is_loop
                {
                    loop_depth -= 1;
                    if frame.bulk && !frame.exits {
                        stats.unconditional_bulk_loops += 1;
                        if !reported_unconditional {
                            reported_unconditional = true;
                            findings.add(
                                "W032",
                                Severity::Review,
                                path,
                                format!(
                                    "function {index}: a loop repeats bulk memory operations with no conditional \
                                     exit (fuel barely slows it)"
                                ),
                            );
                        }
                    }
                }
            }
            Operator::MemoryFill { .. }
            | Operator::MemoryCopy { .. }
            | Operator::MemoryInit { .. }
            | Operator::TableFill { .. }
            | Operator::TableCopy { .. }
            | Operator::TableInit { .. } => {
                stats.bulk_operations += 1;
                if loop_depth > 0 {
                    stats.bulk_operations_in_loops += 1;
                    for frame in frames.iter_mut().filter(|f| f.is_loop) {
                        frame.bulk = true;
                    }
                    if let Some(length) = last_const.filter(|&length| length >= policy.large_bulk_bytes) {
                        stats.large_bulk_operations_in_loops += 1;
                        if !reported_large {
                            reported_large = true;
                            findings.add(
                                "W030",
                                Severity::Review,
                                path,
                                format!(
                                    "function {index}: a loop repeats a bulk memory operation of {length} bytes \
                                     (fuel charges it as one instruction)"
                                ),
                            );
                        }
                    }
                }
            }
            Operator::MemoryGrow { .. } => stats.memory_grow += 1,
            Operator::CallIndirect { .. } | Operator::ReturnCallIndirect { .. } => stats.call_indirect += 1,
            Operator::BrTable { targets } if targets.len() > policy.max_br_table_targets && !reported_table => {
                reported_table = true;
                findings.add(
                    "W024",
                    Severity::Reject,
                    path,
                    format!(
                        "function {index}: a br_table of {} targets, over the {} allowed",
                        targets.len(),
                        policy.max_br_table_targets
                    ),
                );
            }
            _ => {}
        }
        last_const = match op {
            Operator::I32Const { value } => Some(value.cast_unsigned()),
            _ => None,
        };
    }
    Ok(())
}

enum CustomClass {
    Debug,
    Known,
    Linking,
    Unknown,
}

/// DWARF sections a compiler writes into a module.
const DEBUG_SECTIONS: &[&str] = &[
    "abbrev",
    "addr",
    "aranges",
    "cu_index",
    "frame",
    "info",
    "line",
    "line_str",
    "loc",
    "loclists",
    "macinfo",
    "macro",
    "names",
    "pubnames",
    "pubtypes",
    "ranges",
    "rnglists",
    "str",
    "str_offsets",
    "sup",
    "tu_index",
    "types",
];

fn custom_section_class(name: &str) -> CustomClass {
    if let Some(suffix) = name.strip_prefix(".debug_") {
        return if DEBUG_SECTIONS.contains(&suffix) { CustomClass::Debug } else { CustomClass::Unknown };
    }
    match name {
        "name" | "producers" | "target_features" | "sourceMappingURL" | "external_debug_info" | "build_id" => {
            CustomClass::Known
        }
        "linking" | "dylink" | "dylink.0" => CustomClass::Linking,
        _ if name.starts_with("reloc.") => CustomClass::Linking,
        _ => CustomClass::Unknown,
    }
}

fn type_ref_kind(ty: TypeRef) -> &'static str {
    match ty {
        TypeRef::Func(_) | TypeRef::FuncExact(_) => "function",
        TypeRef::Table(_) => "table",
        TypeRef::Memory(_) => "memory",
        TypeRef::Global(_) => "global",
        TypeRef::Tag(_) => "tag",
    }
}

fn external_kind(kind: ExternalKind) -> &'static str {
    match kind {
        ExternalKind::Func | ExternalKind::FuncExact => "function",
        ExternalKind::Table => "table",
        ExternalKind::Memory => "memory",
        ExternalKind::Global => "global",
        ExternalKind::Tag => "tag",
    }
}

fn signature(ty: &FuncType) -> String {
    let list = |types: &[ValType]| types.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ");
    format!("({}) -> ({})", list(ty.params()), list(ty.results()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_abi_tables_have_no_duplicates() {
        for table in [HOST_IMPORTS, GUEST_EXPORTS, OPTIONAL_GUEST_EXPORTS] {
            let mut names: Vec<_> = table.iter().map(|f| f.name).collect();
            names.sort_unstable();
            names.dedup();
            assert_eq!(names.len(), table.len());
        }
        assert_eq!(HOST_IMPORTS.len(), 13);
    }

    #[test]
    fn engine_features_refuse_what_the_engine_turns_off() {
        for refused in [
            WasmFeatures::THREADS,
            WasmFeatures::RELAXED_SIMD,
            WasmFeatures::MEMORY64,
            WasmFeatures::MULTI_MEMORY,
            WasmFeatures::GC,
            WasmFeatures::EXCEPTIONS,
            WasmFeatures::COMPONENT_MODEL,
            WasmFeatures::SHARED_EVERYTHING_THREADS,
        ] {
            assert!(!ENGINE_FEATURES.contains(refused), "{refused:?}");
        }
        assert!(ENGINE_FEATURES.contains(WasmFeatures::BULK_MEMORY | WasmFeatures::SIMD));
    }
}
