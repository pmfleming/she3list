/-- The newest revision on the stack, or `current` if the stack is empty. -/
def newest_or (stack : alloc.vec.Vec Std.U32) (current : Std.U32) : Std.U32 :=
  stack.val.getLast?.getD current

/-- The revisions that are left when the newest one is gone. -/
def without_newest (stack : alloc.vec.Vec Std.U32) : List Std.U32 :=
  stack.val.dropLast
