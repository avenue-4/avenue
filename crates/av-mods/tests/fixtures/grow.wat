;; A guest that grows its memory until the host refuses, then answers the size in pages (4 bytes).
(module
  (memory (export "memory") 1)
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register"))
  (func (export "mod_call") (param i32 i32 i32) (result i64)
    (loop $again
      (br_if $again (i32.ne (memory.grow (i32.const 1)) (i32.const -1))))
    (i32.store (i32.const 3000) (memory.size))
    (i64.or (i64.shl (i64.const 3000) (i64.const 32)) (i64.const 4)))
  (func (export "mod_job") (param i32 i32 i32)))
