;; A guest that subscribes to Tick and whose call never returns for hook 0 (Tick); any other hook answers the three bytes "OK!". Its job never
;; returns.
(module
  (import "host" "subscribe" (func $subscribe (param i32)))
  (memory (export "memory") 1)
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (data (i32.const 1024) "OK!")
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register") (call $subscribe (i32.const 0)))
  (func (export "mod_call") (param i32 i32 i32) (result i64)
    (if (i32.eqz (local.get 0))
      (then (loop $forever (br $forever))))
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const 3)))
  (func (export "mod_job") (param i32 i32 i32)
    (loop $forever (br $forever))))
