;; Calls the wind, the clock, health and revive, and traps unless each gives the bits the test
;; computed by calling the same function directly (`WIND_X` and the rest are filled in there).
(module
  (import "euc:game/ecs-read@0.1.0" "euc-weather-wind-velocity"
    (func $wind (param f32 f32 f32 f32 i32)))
  (import "euc:game/ecs-read@0.1.0" "euc-weather-time-seconds" (func $seconds (param i32)))
  (import "euc:game/ecs-read@0.1.0" "euc-gameplay-damage-health" (func $health (param i64 i32)))
  (import "euc:game/ecs-write@0.1.0" "euc-gameplay-damage-revive"
    (func $revive (param i64 f32) (result i32)))
  (memory (export "memory") 1)
  (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) (i32.const 1024))
  ;; Traps unless the word at $at is $want.
  (func $word (param $at i32) (param $want i32)
    (if (i32.ne (i32.load (local.get $at)) (local.get $want)) (then unreachable)))
  (func (export "run-system") (param i32 i64 f64)
    (call $wind (f32.const 12.5) (f32.const 20) (f32.const -3.25) (f32.const 40) (i32.const 16))
    (if (i32.load8_u (i32.const 16)) (then unreachable))
    (call $word (i32.const 20) (i32.const WIND_X))
    (call $word (i32.const 24) (i32.const WIND_Y))
    (call $word (i32.const 28) (i32.const WIND_Z))
    (call $seconds (i32.const 32))
    (if (i32.load8_u (i32.const 32)) (then unreachable))
    (if (i64.ne (i64.load (i32.const 40)) (i64.const SECONDS)) (then unreachable))
    (call $health (i64.const TAKER) (i32.const 48))
    (if (i32.load8_u (i32.const 48)) (then unreachable))
    (call $word (i32.const 52) (i32.const HEALTH))
    ;; No such entity: an error, with its text.
    (call $health (i64.const 4294967396) (i32.const 48))
    (if (i32.ne (i32.load8_u (i32.const 48)) (i32.const 1)) (then unreachable))
    (if (i32.eqz (i32.load (i32.const 56))) (then unreachable))
    (if (i32.eqz (call $revive (i64.const TAKER) (f32.const 33.5))) (then unreachable))))
