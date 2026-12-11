;; A guest that serves the typed reads. On every call it asks the sea level query three ways (`query`, `view_into` with
;; room, `view_into` without room), then sends a batch holding Deposit(5) and a grid overlay larger than the plain
;; command cap. It answers 4 lengths (16 bytes) followed by the three replies (5 bytes each).
(module
  (import "host" "command" (func $command (param i32 i32)))
  (import "host" "query" (func $query (param i32 i32) (result i32)))
  (import "host" "view_read" (func $view_read (param i32)))
  (import "host" "view_into" (func $view_into (param i32 i32 i32 i32 i32) (result i32)))
  (import "host" "subscribe" (func $subscribe (param i32)))
  (memory (export "memory") 3)
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 150000))
  (func (export "mod_free") (param i32 i32))
  ;; Query::SeaLevel
  (data (i32.const 512) "\14")
  ;; Batch[Deposit(5)]
  (data (i32.const 520) "\00\01\00\00\00\06\00\05\00\00\00\00\00\00\00")
  ;; Overlay SetGridOverlay: id 1, origin (0, 0), 256 x 256, span 1, 65536 values (zeroed memory) ...
  (data (i32.const 4096) "\05\00\01\00\00\00\00\00\00\00\00\00\00\00\00\01\00\01\01\00\00\01\00")
  ;; ... then a palette of 255 colours (zeroed), opacity and order.
  (data (i32.const 69655) "\ff\00\00\00")
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register") (call $subscribe (i32.const 2)))
  (func (export "mod_call") (param i32 i32 i32) (result i64)
    (i32.store (i32.const 3000) (call $query (i32.const 512) (i32.const 1)))
    (call $view_read (i32.const 3016))
    (i32.store (i32.const 3004) (call $view_into (i32.const 20) (i32.const 0) (i32.const 0) (i32.const 3021) (i32.const 64)))
    (i32.store (i32.const 3008) (call $view_into (i32.const 20) (i32.const 0) (i32.const 0) (i32.const 0) (i32.const 0)))
    (call $view_read (i32.const 3026))
    (i32.store (i32.const 3012) (i32.const 0))
    (call $command (i32.const 520) (i32.const 15))
    (call $command (i32.const 4096) (i32.const 66588))
    (i64.or (i64.shl (i64.const 3000) (i64.const 32)) (i64.const 31)))
  (func (export "mod_job") (param i32 i32 i32)))
