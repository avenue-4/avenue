;; A job that grows its memory one page at a time until the host refuses, writes the size it reached (in pages) at
;; address 0, then hands back the first N bytes of its memory, N being the u32 its input starts with.
(module
  (import "host" "job_output" (func $output (param i32 i32)))
  (memory (export "memory") 1)
  (func (export "mod_alloc") (param i32) (result i32) (i32.const 8192))
  (func (export "mod_free") (param i32 i32))
  (func (export "mod_api") (result i32) (i32.const 0x10000))
  (func (export "mod_register"))
  (func (export "mod_job") (param $kind i32) (param $input i32) (param $length i32)
    (local $wanted i32)
    (local.set $wanted (i32.load (local.get $input)))
    (loop $again
      (br_if $again (i32.ne (memory.grow (i32.const 1)) (i32.const -1))))
    (i32.store (i32.const 0) (memory.size))
    (call $output (i32.const 0) (local.get $wanted))))
