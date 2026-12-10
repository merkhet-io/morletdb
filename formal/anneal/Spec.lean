module
prelude
public import Trusted.MirSemantics

@[expose] public section
namespace Spec
open Trusted.MirAst Trusted.MirSemantics

-- Initial scope: fault freedom for all well-typed arguments, including i64::MIN
-- and u64::MAX. No caller precondition, functional-correctness or termination
-- claim is hidden here. The codec's bijection contract remains a separate proof.
noncomputable def faultFree (p : Program) : Prop :=
  ∀ id body, getElem? p.bodies id = some body →
    ∀ args, ValidEntryArgs body args →
      WellFormed (entryProgForBody p id) { args := args }

noncomputable def specs : Specs := ⟨fun _ _ => True, faultFree⟩
end Spec
end
