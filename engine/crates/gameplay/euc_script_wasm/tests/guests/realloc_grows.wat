;; `cabi_realloc` grows memory and gives a pointer into the new page. The guest then checks the
;; error it was given, "no lamp on 100v1", and sets its lamp to the text's length.
(module
  (import "euc:game/ecs-read@0.1.0" "fixture-room-level" (func $level (param i64 i32)))
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f32) (result i32)))
  (memory (export "memory") 1)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32)
    (i32.mul (memory.grow (i32.const 1)) (i32.const 65536)))
  (func (export "run-system") (param i32 i64 f64)
    (call $level (i64.const 4294967396) (i32.const 65520))
    (if (i32.ne (i32.load8_u (i32.const 65520)) (i32.const 1)) (then unreachable))
    (if (i32.ne (i32.load (i32.const 65524)) (i32.const 65536)) (then unreachable))
    ;; "no l"
    (if (i32.ne (i32.load (i32.const 65536)) (i32.const 0x6c206f6e)) (then unreachable))
    (drop (call $set (i64.const 4294967296)
      (f32.convert_i32_u (i32.load (i32.const 65528)))))))
