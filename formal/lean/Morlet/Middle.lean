import Std

/-! # Middle ranks after a deletion (#763)
Represent each distinct column value by its order rank under total_cmp. Equal
ranks denote equal values. For an even remaining length we identify both
operands of the existing floating-point midpoint in their original order. -/

namespace Morlet.Middle

private theorem ordered (xs : List Nat) (sorted : xs.Pairwise (· ≤ ·))
    (a b : Nat) (ha : a < xs.length) (hb : b < xs.length) (h : a ≤ b) : xs[a] ≤ xs[b] := by
  rcases Nat.eq_or_lt_of_le h with e|lt
  · subst b; exact Nat.le_refl _
  · exact List.pairwise_iff_getElem.mp sorted a b ha hb lt

/-- Deleting from 2r sorted entries leaves just one middle element.
The strict comparison implements the same tie rule as Middle::without. -/
theorem even (xs : List Nat) (r i : Nat) (size : xs.length = 2*r) (hi : i < xs.length)
    (sorted : xs.Pairwise (· ≤ ·)) :
    (xs.eraseIdx i)[r-1]'(by rw [List.length_eraseIdx, if_pos hi]; omega) =
    if xs[i] < xs[r]'(by omega) then xs[r]'(by omega) else xs[r-1]'(by omega) := by
  have le := ordered xs sorted
  by_cases h : i < r
  · rw [List.getElem_eraseIdx_of_ge _ (by omega)]
    have low := le i (r-1) hi (by omega) (by omega)
    have mid := le (r-1) r (by omega) (by omega) (by omega)
    simp only [show r-1+1 = r by omega]
    split <;> omega
  · rw [List.getElem_eraseIdx_of_lt _ (by omega)]
    have high := le r i (by omega) hi (by omega)
    exact (if_neg (Nat.not_lt.mpr high)).symm

/-- Deleting from 2r+1 entries leaves a middle pair drawn from three
consecutive ranks, even when the deleted value belongs to a run of ties. -/
theorem odd (xs : List Nat) (r i : Nat) (size : xs.length = 2*r+1) (hr : 0 < r)
    (hi : i < xs.length) (sorted : xs.Pairwise (· ≤ ·)) :
    ((xs.eraseIdx i)[r-1]'(by rw [List.length_eraseIdx, if_pos hi]; omega),
     (xs.eraseIdx i)[r]'(by rw [List.length_eraseIdx, if_pos hi]; omega)) =
    if xs[i] < xs[r]'(by omega) then (xs[r]'(by omega),xs[r+1]'(by omega))
    else if xs[r]'(by omega) < xs[i] then (xs[r-1]'(by omega),xs[r]'(by omega))
    else (xs[r-1]'(by omega),xs[r+1]'(by omega)) := by
  have le := ordered xs sorted
  by_cases h : i < r
  · rw [List.getElem_eraseIdx_of_ge _ (by omega), List.getElem_eraseIdx_of_ge _ (by omega)]
    simp only [show r-1+1 = r by omega]
    have low := le i (r-1) hi (by omega) (by omega)
    have mid := le (r-1) r (by omega) (by omega) (by omega)
    split <;> first | rfl | split <;> apply Prod.ext <;> simp only <;> omega
  by_cases g : r < i
  · rw [List.getElem_eraseIdx_of_lt _ (by omega), List.getElem_eraseIdx_of_lt _ (by omega)]
    have high := le (r+1) i (by omega) hi (by omega)
    have mid := le r (r+1) (by omega) (by omega) (by omega)
    split
    · omega
    split <;> apply Prod.ext <;> simp only <;> omega
  · rw [List.getElem_eraseIdx_of_lt _ (by omega), List.getElem_eraseIdx_of_ge _ (by omega)]
    have e : i = r := by omega
    subst i
    simp

end Morlet.Middle
