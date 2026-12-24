(module
  (import "euc:game/ecs-read@0.1.0" "fixture-room-count" (func $count (result i32)))
  (memory (export "memory") 1)
  (func (export "run-system") (param i32 i64 f64)
    (loop $again (drop (call $count)) (br $again))))
