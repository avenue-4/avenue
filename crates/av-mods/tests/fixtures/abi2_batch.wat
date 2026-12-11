;; An ABI v2 guest that asks for batched notices and writes one log line per call it gets, so a test reads back what
;; reached it and in what order: "<hook> <length> <first word>", each as 8 lowercase hex digits ("ffffffff" is a
;; batch). It subscribes to Month (2), VehicleDespawn (3), CommuteTrip (4), TrafficNetwork (5), PlaceLot (9),
;; Disabling (22), CitySaving (25) and BuildingPlaced (53). Calls come through `mod_call2` from the inbox at 1024, or
;; through `mod_call` (v1) for an event larger than the inbox. A test derives the v1 guest by replacing the marked ABI
;; constant with 1.
(module
  (import "host" "subscribe" (func $subscribe (param i32)))
  (import "host" "log" (func $log (param i32 i32)))
  (memory (export "memory") 3)
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_abi") (result i32)
    i32.const 0x10002 ;; the abi
  )
  (func (export "mod_inbox") (result i64)
    (i64.or (i64.shl (i64.const 1024) (i64.const 32)) (i64.const 65536)))
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 69632))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_register")
    (call $subscribe (i32.const 2))
    (call $subscribe (i32.const 3))
    (call $subscribe (i32.const 4))
    (call $subscribe (i32.const 5))
    (call $subscribe (i32.const 9))
    (call $subscribe (i32.const 22))
    (call $subscribe (i32.const 25))
    (call $subscribe (i32.const 53)))
  ;; Writes `value` as 8 lowercase hex digits at `at`.
  (func $hex (param $at i32) (param $value i32)
    (local $i i32)
    (local $nibble i32)
    (loop $digit
      (local.set $nibble
        (i32.and
          (i32.shr_u (local.get $value) (i32.sub (i32.const 28) (i32.mul (local.get $i) (i32.const 4))))
          (i32.const 15)))
      (i32.store8 (i32.add (local.get $at) (local.get $i))
        (i32.add (local.get $nibble)
          (select (i32.const 48) (i32.const 87) (i32.lt_u (local.get $nibble) (i32.const 10)))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $digit (i32.lt_u (local.get $i) (i32.const 8)))))
  ;; Logs one call: its hook, the length of its input and the input's first 4 bytes (0 when shorter).
  (func $record (param $hook i32) (param $input i32) (param $length i32)
    (call $hex (i32.const 256) (local.get $hook))
    (i32.store8 (i32.const 264) (i32.const 32))
    (call $hex (i32.const 265) (local.get $length))
    (i32.store8 (i32.const 273) (i32.const 32))
    (call $hex (i32.const 274)
      (select (i32.load (local.get $input)) (i32.const 0) (i32.ge_u (local.get $length) (i32.const 4))))
    (call $log (i32.const 256) (i32.const 26)))
  (func (export "mod_call2") (param $hook i32) (param $length i32) (result i64)
    (call $record (local.get $hook) (i32.const 1024) (local.get $length))
    (i64.const 0))
  (func (export "mod_call") (param $hook i32) (param $input i32) (param $length i32) (result i64)
    (call $record (local.get $hook) (local.get $input) (local.get $length))
    (i64.const 0))
  (func (export "mod_job") (param i32 i32 i32)))
