import Morlet
import Lean

/-! Check transitive axiom dependencies of every theorem in the project namespace.
The five bv_decide declarations explicitly trust Lean's compiled LRAT checker. -/
open Lean in
run_cmd do
  let env ← getEnv
  let allowed := [`propext, `Quot.sound, `Classical.choice]
  let nativeChecks := [
    `Morlet.Codec.orderedBits_left_inverse._native.bv_decide,
    `Morlet.Codec.orderedBits_right_inverse._native.bv_decide,
    `Morlet.Codec.zigzag_left_inverse._native.bv_decide,
    `Morlet.Codec.zigzag_right_inverse._native.bv_decide,
    `Morlet.Codec.residual_inverse._native.bv_decide]
  let mut count : Nat := 0
  for (name, info) in env.constants.toList do
    if (`Morlet).isPrefixOf name then
      if let .thmInfo _ := info then
        let axioms ← collectAxioms name
        for ax in axioms do
          unless allowed.contains ax || nativeChecks.any (·.isPrefixOf ax) do
            throwError "Unapproved axiom {ax} in {name}"
        logInfo m!"{name}: {axioms}"
        count := count + 1
  if count < 20 then
    throwError "Expected at least 20 theorem declarations; audited {count}"
  logInfo m!"Audited {count} theorem declarations: no sorryAx or unapproved axioms."
