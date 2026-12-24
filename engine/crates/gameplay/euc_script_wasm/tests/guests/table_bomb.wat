;; A table of ELEMENTS, grown until it is refused. Its lamp is set to the table's size.
(module
  (import "euc:game/ecs-write@0.1.0" "fixture-room-set-level"
    (func $set (param i64 f32) (result i32)))
  (memory (export "memory") 1)
  (table $t ELEMENTS funcref)
  (func (export "run-system") (param i32 i64 f64)
    (loop $again
      (br_if $again (i32.ne (table.grow $t (ref.null func) (i32.const 1000)) (i32.const -1))))
    (drop (call $set (i64.const 4294967296) (f32.convert_i32_u (table.size $t))))))
