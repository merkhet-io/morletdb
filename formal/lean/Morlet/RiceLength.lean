import Morlet.Bitstream

/-! # Exact Rice length from the estimated optimum (#768)
The search is over legal Rice parameters 0..62 before comparing with the
fixed-width escape. Costs count bits before byte padding. -/

namespace Morlet.RiceLength
open Morlet.Bitstream

def quotients (xs : List Nat) (k : Nat) : Nat := (xs.map (· >>> k)).sum

def cost (xs : List Nat) (k : Nat) : Nat :=
  xs.length * (k + 1) + quotients xs k

def estimate (xs : List Nat) (k : Nat) : Nat :=
  xs.length * (k + 1) + (xs.sum >>> k)

/-- The exact cost counts the actual bitstream model, plus a shared header. -/
theorem partition_length (xs : List Nat) (k w : Nat) (hk : k < 63) :
    (encPart k w xs).length = 6 + cost xs k := by
  have h : k ≠ ESCAPE := by unfold ESCAPE; omega
  simp only [encPart, if_neg h, List.length_append, bitsOf_length, Nat.add_left_cancel_iff]
  unfold cost quotients
  induction xs with
  | nil => simp
  | cons x xs ih =>
    rw [List.flatMap_cons, List.length_append, ih, rice, List.length_append,
        List.length_replicate, List.length_cons, bitsOf_length, List.length_cons,
        Nat.succ_mul, List.map_cons, List.sum_cons]
    omega

private theorem bounds (xs : List Nat) (j : Nat) :
    quotients xs j ≤ xs.sum >>> j ∧ xs.sum >>> j ≤ quotients xs j + xs.length := by
  unfold quotients
  simp only [Nat.shiftRight_eq_div_pow]
  induction xs with
  | nil => simp
  | cons x xs ih =>
    rw [List.sum_cons, Nat.add_div (Nat.pow_pos (by decide)), List.map_cons, List.sum_cons, List.length_cons]
    split <;> omega

private theorem half (xs : List Nat) (j : Nat) :
    2 * quotients xs (j+1) ≤ quotients xs j := by
  unfold quotients
  induction xs with
  | nil => simp
  | cons x xs ih =>
    simp only [List.map_cons, List.sum_cons, Nat.shiftRight_succ] at *
    omega

private theorem shift_le (x : Nat) {i j : Nat} (h : i ≤ j) :
    x >>> j ≤ x >>> i := by
  rw [Nat.shiftRight_eq_div_pow, Nat.shiftRight_eq_div_pow]
  exact Nat.div_le_div_left (Nat.pow_le_pow_right (by decide) h) (Nat.pow_pos (by decide))

private theorem down {xs : List Nat} {j k : Nat} (hj : j+2 ≤ k)
    (h : estimate xs k ≤ estimate xs (k-1)) :
    cost xs (j+1) ≤ cost xs j := by
  let i := k-1
  have step : estimate xs (i+1) ≤ estimate xs i := by
    rwa [show i+1 = k by omega]
  unfold estimate at step
  rw [Nat.mul_succ xs.length (i+1), Nat.shiftRight_succ] at step
  have hs : xs.sum >>> i ≤ xs.sum >>> (j+1) := shift_le _ (by omega)
  rw [Nat.shiftRight_succ] at hs
  have hq := (bounds xs j).2
  have hf := half xs j
  unfold cost
  rw [Nat.mul_succ xs.length (j+1)]
  omega

private theorem up {xs : List Nat} {j k : Nat} (hj : k+1 ≤ j)
    (h : estimate xs k ≤ estimate xs (k+1)) :
    cost xs j ≤ cost xs (j+1) := by
  unfold estimate at h
  rw [Nat.mul_succ xs.length (k+1), Nat.shiftRight_succ] at h
  have hs := shift_le xs.sum hj
  rw [Nat.shiftRight_succ] at hs
  have hq := (bounds xs j).1
  unfold cost
  rw [Nat.mul_succ xs.length (j+1)]
  omega

/-- For *any* minimizing estimated parameter, clamping an arbitrary legal
parameter to its three-candidate neighbourhood never lengthens the partition.
The endpoints need no fictitious comparisons outside the legal range. -/
theorem three_candidates (xs : List Nat) (k j w : Nat) (hk : k < 63) (hj : j < 63)
    (best : ∀ i, i < 63 → estimate xs k ≤ estimate xs i) :
    ∃ t, t < 63 ∧ t ≤ k+1 ∧ k ≤ t+1 ∧
      (encPart t w xs).length ≤ (encPart j w xs).length := by
  have walk : ∀ a b : Nat, a ≤ b → b < 63 →
      (b < k → cost xs b ≤ cost xs a) ∧ (k < a → cost xs a ≤ cost xs b) := by
    intro a b hab
    induction hab with
    | refl => exact fun _ => ⟨fun _ => Nat.le_refl _, fun _ => Nat.le_refl _⟩
    | @step b hab ih =>
      intro hb
      have hle : a ≤ b := hab
      obtain ⟨left, right⟩ := ih (by omega)
      exact ⟨fun h => Nat.le_trans (down (k:=k) (by omega) (best _ (by omega))) (left (by omega)),
        fun h => Nat.le_trans (right h) (up (k:=k) (by omega) (best _ (by omega)))⟩
  have choose : ∃ t, t < 63 ∧ t ≤ k+1 ∧ k ≤ t+1 ∧ cost xs t ≤ cost xs j := by
    by_cases h : j+1 < k
    · exact ⟨k-1, by omega, by omega, by omega, (walk j (k-1) (by omega) (by omega)).1 (by omega)⟩
    by_cases g : k+1 < j
    · exact ⟨k+1, by omega, by omega, by omega, (walk (k+1) j (by omega) hj).2 (by omega)⟩
    exact ⟨j,hj,by omega,by omega,Nat.le_refl _⟩
  obtain ⟨t, ht, a, b, hc⟩ := choose
  exact ⟨t, ht, a, b, by
    rw [partition_length xs t w ht, partition_length xs j w hj]
    exact Nat.add_le_add_left hc _⟩

end Morlet.RiceLength
