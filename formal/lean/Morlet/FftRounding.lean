import Morlet.Binary64
import Morlet.FftError

/-! # Rounding an exact scalar result for the FFT (#749)

Work in units of the smallest subnormal, `2^-1074`. For a nonnegative scaled magnitude
`a / b`, keep 53 significant bits with a minimum spacing of one unit. Round once using
`Binary64.rne`, including at the boundary between subnormal and normal values.

The upper exponent is unbounded so the rounding map is total on rationals. Overflow
in a machine operation is outside the model. The sign of zero is immaterial to the
error bound. This is a scalar model, independent of how Rust computes a result. -/

namespace Morlet.FftRounding

open Morlet.Binary64

/-- Grid spacing at `a / b` in units of the smallest subnormal. -/
def spacing (a b : Nat) : Nat := 2 ^ ((a / b).log2 - 52)

/-- Below the normal range use unit spacing. For normal magnitudes, the exact
significand in units of the chosen spacing lies in `[2^52, 2^53)` before rounding. -/
theorem spacing_bound (a b : Nat) (hb : 0 < b) :
    (if a < b * 2^52 then spacing a b = 1 else b * spacing a b * 2^52 ≤ a) ∧
    a < b * spacing a b * 2^53 := by
  have ht : a / b < 2 ^ ((a / b).log2 + 1) := Nat.lt_log2_self
  unfold spacing
  constructor
  · split
    · next h =>
      have hq := (Nat.div_lt_iff_lt_mul hb).mpr (show a < 2^52 * b by rw [Nat.mul_comm]; exact h)
      have hl : (a / b).log2 ≤ 52 := by
        by_cases he : a / b = 0
        · rw [he]; decide
        · exact Nat.le_of_lt ((Nat.log2_lt he).mpr hq)
      rw [Nat.sub_eq_zero_of_le hl, Nat.pow_zero]
    · next h =>
      have hq : 2^52 ≤ a / b := (Nat.le_div_iff_mul_le hb).mpr (by rw [Nat.mul_comm]; omega)
      have hn : a / b ≠ 0 := by omega
      have hl := (Nat.le_log2 hn).mpr hq
      rw [Nat.mul_assoc, ← Nat.pow_add, Nat.sub_add_cancel hl]
      exact Nat.le_trans (Nat.mul_le_mul_left b (Nat.log2_self_le hn)) (Nat.mul_div_le a b)
  · rw [Nat.mul_assoc, Nat.mul_comm b, ← Nat.pow_add, ← Nat.div_lt_iff_lt_mul hb]
    exact Nat.lt_of_lt_of_le ht (Nat.pow_le_pow_right (by decide) (by omega))

/-- A signed, denominator-cleared form of the half-step guarantee. -/
private theorem half_step (a b : Nat) (hb : 0 < b) :
    let v := (rne a b : Rat) * (b : Rat) - (a : Rat)
    2 * v ≤ (b : Rat) ∧ 2 * (-v) ≤ (b : Rat) := by
  have hs := (rne_spec a b hb).1
  have ha : 2 * (rne a b * b) ≤ b + 2 * a := by split at hs <;> omega
  have hb' : 2 * a ≤ b + 2 * (rne a b * b) := by split at hs <;> omega
  have h₁ := Rat.natCast_le_natCast.mpr ha
  have h₂ := Rat.natCast_le_natCast.mpr hb'
  simp only [Rat.natCast_add, Rat.natCast_mul, Rat.natCast_ofNat] at h₁ h₂
  dsimp only
  grind

private theorem half_sq {z B S D : Rat} (hB : 0 < B) (hD : 0 < D)
    (hu : 2 * (z * B) ≤ S) (hl : 2 * -(z * B) ≤ S) (hs : S * D ≤ B) :
    z * z ≤ (1 / (2 * D)) * (1 / (2 * D)) := by
  have bound (x : Rat) (h : 2 * (x * B) ≤ S) : x ≤ 1 / (2 * D) := by
    have hm := Rat.mul_le_mul_of_nonneg_right h (Rat.le_of_lt hD)
    have h2 := Rat.mul_pos (show (0 : Rat) < 2 by decide) hD
    have he := Rat.div_mul_cancel (a := 1) (Rat.ne_of_gt h2)
    apply Rat.le_of_mul_le_mul_right _ h2
    rw [he]
    apply Rat.le_of_mul_le_mul_right _ hB
    grind
  have h₁ := bound z hu
  have h₂ := bound (-z) (by rw [Rat.neg_mul]; exact hl)
  have := Rat.mul_nonneg (show 0 ≤ 1 / (2 * D) - z by grind)
    (show 0 ≤ 1 / (2 * D) + z by grind)
  grind

/-- A scalar error expressed as a relative term or an absolute term. -/
private theorem split_error {x y B S D Q : Rat} (hB : 0 < B) (hS : 0 < S)
    (hD : 0 < D) (hQ : 0 < Q)
    (hu : 2 * ((y - x) * B) ≤ S) (hl : 2 * -((y - x) * B) ≤ S)
    (hs : S * D ≤ B ∨ S * Q ≤ x * B) :
    ∃ d e, y = x + x * d + e ∧
      d * d ≤ (1 / (2 * Q)) * (1 / (2 * Q)) ∧ e * e ≤ (1 / (2 * D)) * (1 / (2 * D)) := by
  rcases hs with h | h
  · exact ⟨0, y - x, by grind, by rw [Rat.zero_mul]; exact FftError.mul_self_nonneg' _,
      half_sq hB hD hu hl h⟩
  · have hxB : 0 < x * B := by have := Rat.mul_pos hS hQ; grind
    have hx : 0 < x := (Rat.mul_pos_iff_of_pos_right hB).mp hxB
    let d := (y - x) / x
    have hd : d * x = y - x := Rat.div_mul_cancel (Rat.ne_of_gt hx)
    have h' : d * (x * B) = (y - x) * B := by rw [← Rat.mul_assoc, hd]
    refine ⟨d, 0, by grind, ?_, by rw [Rat.zero_mul]; exact FftError.mul_self_nonneg' _⟩
    exact half_sq hxB hQ (by rw [h']; exact hu) (by rw [h']; exact hl) h

/-- Round a magnitude `a / b` measured in subnormal units, then return it in the original units. -/
def magnitude (a b : Nat) : Rat :=
  let s := spacing a b
  ((rne a (b * s) : Rat) * (s : Rat)) / 2^1074

private theorem magnitude_error (a b : Nat) (hb : 0 < b) (x : Rat)
    (hx : x * ((b : Rat) * 2^1074) = (a : Rat)) :
    ∃ d e, magnitude a b = x + x * d + e ∧
      d * d ≤ (1 / 2^53) * (1 / 2^53) ∧ e * e ≤ (1 / 2^1075) * (1 / 2^1075) := by
  let s := spacing a b
  have hs : 0 < s := Nat.pow_pos (by decide)
  have hbs := Nat.mul_pos hb hs
  have hD : 0 < (2 : Rat)^1074 := Rat.pow_pos (by decide)
  have hQ : 0 < (2 : Rat)^52 := Rat.pow_pos (by decide)
  have hB := Rat.mul_pos (Rat.natCast_pos.mpr hb) hD
  have hY : magnitude a b * 2^1074 = (rne a (b * s) : Rat) * (s : Rat) :=
    Rat.div_mul_cancel (Rat.ne_of_gt hD)
  have hz : (magnitude a b - x) * ((b : Rat) * 2^1074) =
      (rne a (b * s) : Rat) * ((b * s : Nat) : Rat) - (a : Rat) := by
    rw [Rat.sub_eq_add_neg, Rat.add_mul, Rat.neg_mul, hx, Rat.natCast_mul]
    rw [Rat.mul_comm (b : Rat), ← Rat.mul_assoc, hY]
    rw [Rat.sub_eq_add_neg, Rat.mul_assoc, Rat.mul_comm (s : Rat)]
  have hr := half_step a (b * s) hbs
  rw [show (2 : Rat)^53 = 2 * 2^52 by decide +kernel,
      show (2 : Rat)^1075 = 2 * 2^1074 by decide +kernel]
  refine split_error hB (Rat.natCast_pos.mpr hbs) hD hQ (by rw [hz]; exact hr.1) (by rw [hz]; exact hr.2) ?_
  have h := (spacing_bound a b hb).1
  split at h
  · left
    show ((b * spacing a b : Nat) : Rat) * 2^1074 ≤ _
    rw [h, Nat.mul_one]
    exact Rat.le_refl
  · right
    rw [hx]
    have hm := Rat.natCast_le_natCast.mpr h
    rw [Rat.natCast_mul, Rat.natCast_pow, Rat.natCast_ofNat] at hm
    exact hm

/-- Round the exact result, with gradual underflow and no upper exponent limit. -/
def roundScalar (x : Rat) : Rat :=
  let v := magnitude (x.num.natAbs * 2^1074) x.den
  if 0 ≤ x then v else -v

private theorem scale_input (x : Rat) (hx : 0 ≤ x) :
    x * ((x.den : Rat) * 2^1074) = ((x.num.natAbs * 2^1074 : Nat) : Rat) := by
  have he := Rat.num_divInt_den x
  rw [Rat.divInt_eq_div, Rat.intCast_natCast] at he
  have h : x * (x.den : Rat) = (x.num : Rat) := by
    conv => lhs; lhs; rw [← he]
    exact Rat.div_mul_cancel (Rat.ne_of_gt (Rat.natCast_pos.mpr x.den_pos))
  rw [← Rat.mul_assoc, h, Rat.natCast_mul, Rat.natCast_pow 2 1074, Rat.natCast_ofNat,
    ← Rat.intCast_natCast x.num.natAbs, Int.natAbs_of_nonneg (Rat.num_nonneg.mpr hx)]

/-- Discharge the FFT scalar rounding hypothesis for this rational rounding map. -/
theorem round_model : FftError.RoundModel roundScalar (1 / 2^53) (1 / 2^1075) := by
  intro x
  unfold roundScalar
  dsimp only
  split
  · next hx => exact magnitude_error _ _ x.den_pos x (scale_input x hx)
  · next hx =>
    have hn : 0 ≤ -x := (Rat.nonneg_total x).resolve_left hx
    obtain ⟨d, e, he, hd, he'⟩ := magnitude_error _ _ (-x).den_pos (-x) (scale_input (-x) hn)
    rw [Rat.neg_num, Int.natAbs_neg, Rat.neg_den] at he
    refine ⟨d, -e, ?_, hd, ?_⟩
    · rw [he, Rat.neg_add, Rat.neg_add, Rat.neg_mul, Rat.neg_neg, Rat.neg_neg]
    · rw [Rat.neg_mul, Rat.mul_neg, Rat.neg_neg]
      exact he'

/-- Ties at zero, at the smallest normal, at 1 and across a carry to the next exponent.
The division example has a repeating binary expansion. -/
theorem rounding_examples :
    roundScalar 0 = 0 ∧
    roundScalar (1 / 2^1075) = 0 ∧
    roundScalar (-3 / 2^1075) = -1 / 2^1073 ∧
    roundScalar ((2^53 - 1) / 2^1075) = 1 / 2^1022 ∧
    roundScalar (1 + 1 / 2^53) = 1 ∧
    roundScalar (1 + 3 / 2^53) = 1 + 1 / 2^51 ∧
    roundScalar (2 - 1 / 2^53) = 2 ∧
    roundScalar (1 / 3) = 6004799503160661 / 2^54 := by
  decide +kernel

open Morlet.FftError Morlet.Fft

/-- A concrete instance for every four-point input of modulus at most one. For this length the
exact roots are rational pairs, so the scalar rounding proof supplies the full rounding premise. -/
theorem round_trip_four (x : Arr (Rat × Rat)) (hx : ∀ i, i < 4 → Bnd (x i) 1) (k : Nat) (hk : k < 4) :
    let a := fftNew (compBf roundScalar) (cpow (0, -1)) 2 (Morlet.FftDft.bitrev 2) id x
    let b := fftNew (compBf roundScalar) (cpow (0, 1)) 2 (Morlet.FftDft.bitrev 2)
      (fun z i => (roundScalar ((1 / 4) * (z i).1), roundScalar ((1 / 4) * (z i).2))) a k
    Bnd (csub b (x k)) (1 / 2^46) := by
  obtain ⟨hu, he, hr, hr2, _, ht, hl, hh, h⟩ := binary64_error_constants
  have hc (w : Rat × Rat) (j : Nat) (_ : j < 4 / 2) :
      Bnd (csub (cpow w j) (cpow w j)) (1 / 2^50) := by
    refine bnd_congr (bnd_zero _ ht) ?_
    unfold csub
    apply Prod.ext <;> simp only [Rat.sub_self]
  have h12 := h ⟨2, by decide⟩
  have hh' := round_trip_error round_model hu he hr hr2 ht 1 _ _ (by decide) hl hh 2 (1 / 4)
    (by decide +kernel) h12.1 h12.2 (0, -1) (0, 1) (by decide +kernel) (by decide +kernel)
    (fun _ => by decide +kernel) (by decide +kernel) _ _ (hc _) (hc _) x hx k hk
  exact bnd_mono hh' (by decide +kernel)

end Morlet.FftRounding
