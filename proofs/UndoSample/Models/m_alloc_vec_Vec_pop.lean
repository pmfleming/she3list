-- Generated from a hand-written file in the project repository. Do not edit.
module
public import Aeneas
@[expose] public section
open Aeneas Aeneas.Std Result ControlFlow Error
noncomputable section
namespace hand_model

/-- Rust's `Vec::pop`: takes the last element off, or returns `none` and leaves
the empty vector as it is. It never fails: the new vector is not longer than the
old one. `A` is the allocator, which the model of `Vec` ignores. -/
def alloc.vec.Vec.pop {T : Type _} (_A : Type _) (v : alloc.vec.Vec T) :
    Result (Option T × alloc.vec.Vec T) :=
  .ok (v.val.getLast?, .from v.val.dropLast (by have := v.property; simp; omega))

end hand_model
