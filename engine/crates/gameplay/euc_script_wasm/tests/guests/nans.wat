;; Sets its lamp to 1 for each check that passes: what the host gives is the canonical NaN, in
;; both widths, the `dt` it is called with too, and what the guest makes reaches the host as one.
(module
  (import "euc:game/log@0.1.0" "fixture-room-odd-nan" (func $odd (result f32)))
  (import "euc:game/log@0.1.0" "fixture-room-odd-nan-wide" (func $odd_wide (result f64)))
  (import "euc:game/log@0.1.0" "fixture-room-canonical"
    (func $canonical (param f32 f64) (result i32)))
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f32) (result i32)))
  (memory (export "memory") 1)
  (func (export "run-system") (param i32 i64) (param $dt f64)
    (drop (call $set (i64.const 4294967296) (f32.convert_i32_u
      (i32.add
        (i32.add
          (i32.eq (i32.reinterpret_f32 (call $odd)) (i32.const 0x7fc00000))
          (i64.eq (i64.reinterpret_f64 (call $odd_wide)) (i64.const 0x7ff8000000000000)))
        (i32.add
          (i64.eq (i64.reinterpret_f64 (local.get $dt)) (i64.const 0x7ff8000000000000))
          (call $canonical (f32.reinterpret_i32 (i32.const 0xffc01234))
            (f64.reinterpret_i64 (i64.const 0xfff8000000001234))))))))))
