/- What each contract's statement means, traced through every definition it
reaches: which hand-written modules it rests on. A proof cannot influence this,
because no proof is loaded. -/
import Lean
import @MODULE@.Spec
open Lean

partial def reach (env : Environment) (start : Name) : NameSet := Id.run do
  let mut seen : NameSet := {}
  let mut queue : Array Name := #[start]
  while !queue.isEmpty do
    let here := queue.back!
    queue := queue.pop
    if seen.contains here then continue
    seen := seen.insert here
    let some info := env.find? here | continue
    let used := match info with
      -- The value of a theorem is its proof, which changes no meaning.
      | .thmInfo t => t.type.getUsedConstants
      | .inductInfo i => i.type.getUsedConstants ++ i.ctors.toArray
      | info => info.type.getUsedConstants ++ (info.value?.map Expr.getUsedConstants).getD #[]
    queue := queue ++ used.filter (!seen.contains ·)
  return seen

run_meta do
  let env ← getEnv
  let own := [`@MODULE@.Definitions, `@MODULE@.Models]
  for line in (← IO.FS.lines "theorems.txt") do
    let theorem_ := line.toName
    unless env.contains theorem_ do throwError "there is no theorem {line}"
    let mut modules : Array Name := #[]
    for here in reach env theorem_ do
      if let some index := env.getModuleIdxFor? here then
        let module := env.header.moduleNames[index.toNat]!
        if own.any (·.isPrefixOf module) && !modules.contains module then
          modules := modules.push module
    let sorted := modules.map toString |>.qsort (· < ·)
    IO.println (Json.mkObj [("theorem", line), ("modules", toJson sorted)]).compress
