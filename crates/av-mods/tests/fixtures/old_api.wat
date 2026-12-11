;; A guest built for API line 9.9, which no game serves.
(module
  (memory (export "memory") 1)
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x90009))
  (func (export "mod_register"))
  (func (export "mod_call") (param i32 i32 i32) (result i64) (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))
