;; An ABI v2 guest: subscribes to Month and answers "OK!" to every call, through `mod_call2` from its inbox at 1024,
;; or through `mod_call` (v1) for an event larger than the inbox. The exported globals count the crossings, so a test
;; sees which path a call took. The tests derive variants by replacing the marked constants: the revision, the inbox
;; capacity and the answer's address.
(module
  (import "host" "subscribe" (func $subscribe (param i32)))
  (memory (export "memory") 1)
  (global $allocs (export "allocs") (mut i32) (i32.const 0))
  (global $frees (export "frees") (mut i32) (i32.const 0))
  (global $calls (export "calls") (mut i32) (i32.const 0))
  (global $calls2 (export "calls2") (mut i32) (i32.const 0))
  (global $last_length (export "last_length") (mut i32) (i32.const 0))
  (global $first_byte (export "first_byte") (mut i32) (i32.const -1))
  (data (i32.const 2048) "OK!")
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_abi") (result i32)
    i32.const 2 ;; the revision
  )
  (func (export "mod_inbox") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32))
      (i64.const 1024) ;; the inbox capacity
    ))
  (func (export "mod_alloc") (param i32) (result i32)
    (global.set $allocs (i32.add (global.get $allocs) (i32.const 1)))
    (i32.const 8192))
  (func (export "mod_free") (param i32 i32)
    (global.set $frees (i32.add (global.get $frees) (i32.const 1))))
  (func (export "mod_register")
    (call $subscribe (i32.const 2)))
  (func (export "mod_call2") (param $hook i32) (param $length i32) (result i64)
    (global.set $calls2 (i32.add (global.get $calls2) (i32.const 1)))
    (global.set $last_length (local.get $length))
    (global.set $first_byte (i32.load8_u (i32.const 1024)))
    (i64.or (i64.shl
      (i64.const 2048) ;; the answer's address
      (i64.const 32)) (i64.const 3)))
  (func (export "mod_call") (param i32) (param i32) (param $length i32) (result i64)
    (global.set $calls (i32.add (global.get $calls) (i32.const 1)))
    (global.set $last_length (local.get $length))
    (i64.or (i64.shl (i64.const 2048) (i64.const 32)) (i64.const 3)))
  (func (export "mod_job") (param i32 i32 i32)))
