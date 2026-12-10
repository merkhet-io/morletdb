module
prelude
public import Expected
import Anneal.AiPcc.MirPcc

namespace Proof
open Trusted.MirAst Trusted.MirSemantics Anneal.AiPcc

theorem bodySafety :
    BodyVerified Captured.program 0 Captured.body_0 (fun _ => True) :=
  AutoProve.bodyVerified_of_autoVerifyAcyclic rfl rfl rfl

theorem allBodies :
    ∀ id body, getElem? Captured.program.bodies id = some body →
      BodyVerified Captured.program id body (Spec.specs.safety body.identity) := by
  intro id body found
  cases id with
  | zero =>
    have same : Captured.body_0 = body := Option.some.inj found
    subst body
    exact bodySafety
  | succ id => cases found

public theorem verify : Expected.claim := by
  refine ⟨rfl, rfl, rfl, rfl, rfl, rfl, allBodies, ?_⟩
  intro id body found args valid
  exact (allBodies id body found).2.2 args valid (fun _ => True.intro)
end Proof
