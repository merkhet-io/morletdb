import Morlet.FftDft

/-! # A rounding-error bound for the shipped FFT (issue #749)

`Morlet/FftDft.lean` proves that the shipped loop order computes the DFT over exact arithmetic. This file bounds how
far the same loops are from that exact result when every addition, subtraction and multiplication is rounded.

**Setting.** Numbers live in any ordered field `K` (`Lean.Grind` classes from Lean core, no Mathlib); `Rat` is one.
Complex numbers are pairs `(re, im)`. Magnitudes are handled without square roots: `Bnd z A` says `A ≥ 0` and
`re² + im² ≤ A²`, so `A` bounds the modulus of `z`.

**Rounding model** (the hypothesis `hfl`). Each operation returns `fl (exact result)`, and for every `x` there are
`d`, `e` with `fl x = x + x·d + e`, `|d| ≤ u` and `|e| ≤ η`. IEEE 754 binary64 round-to-nearest satisfies this with
`u = 2^-53` and `η = 2^-1075` (the relative term for normal results, the absolute one for underflow). This file takes
the model as a hypothesis. `Morlet/FftRounding.lean` proves it for a rational rounding map with gradual underflow.

**Twiddles.** The exact transform uses twiddles `wt j` of modulus one (`re² + im² = 1`). The shipped code reads a
table `ct j` computed by `sin_cos`, which is not modelled: its accuracy is the hypothesis `|ct j − wt j| ≤ τ`.

**Results.** For `n = 2^m`, inputs of modulus at most `M`, and the butterfly `rustButterfly` of `Morlet/Fft.lean`
(two rounded products, a rounded difference and sum for the twiddle product, then a rounded sum and difference):
- `fft_error`: every output bin of the computed transform is within `errB m` of the same transform computed exactly
  with exact twiddles; `errB` is the recursion `stepE` below (`local_step` is one butterfly).
- `fft_error_closed`: `errB m ≤ n · log₂ n · (L·M + H)` for any `L`, `H` satisfying two conditions that can be
  checked with numbers (`scripts/fft_error_constants.py` does so exactly for binary64, `L ≈ 6.21·2^-53` with
  `τ = 2^-50`).
- `fft_error_dft`: with twiddles `ω^j`, `|ω| = 1`, `ω^(n/2) = −1`, the exact transform is the DFT
  `X[u] = Σ_{t<n} x[t]·ω^(t·u)` (`FftDft.fftNew_is_dft` in the complex numbers over `K`, `cxRing`), so the bound is
  against the DFT itself.
- `ifft_error_dft`: with the inverse-sign root, the last loop divides the real and imaginary parts by `n`.
  Write `E = m · (L·M + H)`. The normalized error per bin is at most `(1 + u)·E + u·M + r·η`.
- `round_trip_error`: the inverse uses the rounded forward bins. For `D = n·E` and `P = n·M + D`,
  the per-sample error is at most `(1 + u)·(m·(L·P + H) + D) + u·M + r·η`.

`r` is any number with `r ≥ 0` and `r² ≥ 2` (it stands for `√2`). For the inverse we also assume the same rounding
model for each final division by the exactly represented length. -/

namespace Morlet.FftError
open Lean.Grind Morlet.Fft

/-! ## One stage, for any butterfly -/

section Generic
variable {β τ : Type}

/-- The butterflies of one block with an arbitrary butterfly function. -/
def blockG (g : τ → β → β → β × β) (table : Nat → τ) (step half i : Nat) (x : Arr β) : Arr β :=
  (List.range half).foldl (fun x k => butterfly g (table (k * step)) (lo half i k) (hi half i k) x) x

theorem blockG_spec (g : τ → β → β → β × β) (table : Nat → τ) (step half i : Nat) (x : Arr β) :
    (∀ k, k < half → blockG g table step half i x (lo half i k) =
        (g (table (k * step)) (x (lo half i k)) (x (hi half i k))).1) ∧
    (∀ k, k < half → blockG g table step half i x (hi half i k) =
        (g (table (k * step)) (x (lo half i k)) (x (hi half i k))).2) ∧
    (∀ j, (j < i * (2 * half) ∨ (i + 1) * (2 * half) ≤ j) → blockG g table step half i x j = x j) := by
  have hsucc : (i + 1) * (2 * half) = i * (2 * half) + 2 * half := Nat.succ_mul _ _
  have F := FftDft.fold_local (List.range half) List.nodup_range
    (fun k x => butterfly g (table (k * step)) (lo half i k) (hi half i k) x)
    (fun k j => j = lo half i k ∨ j = hi half i k)
    (fun k _ x j hj => by
      simp only [butterfly]; rw [if_neg (fun h => hj (Or.inl h)), if_neg (fun h => hj (Or.inr h))])
    (fun k _ x y hxy j hj => by
      simp only [butterfly]; rw [hxy _ (Or.inl rfl), hxy _ (Or.inr rfl)]
      rcases hj with h | h
      · rw [if_pos h, if_pos h]
      · by_cases h' : j = lo half i k
        · rw [if_pos h', if_pos h']
        · rw [if_neg h', if_neg h', if_pos h, if_pos h])
    (fun k hk k' hk' hne j hj hj' => by
      have := List.mem_range.mp hk; have := List.mem_range.mp hk'
      simp only [lo, hi] at hj hj'; omega) x
  refine ⟨fun k hk => ?_, fun k hk => ?_, fun j hj => ?_⟩
  · rw [blockG, F.1 k (List.mem_range.mpr hk) _ (Or.inl rfl)]
    simp [butterfly]
  · have hlh : hi half i k ≠ lo half i k := by simp only [lo, hi]; omega
    rw [blockG, F.1 k (List.mem_range.mpr hk) _ (Or.inr rfl)]
    simp [butterfly, hlh]
  · rw [blockG, F.2 j (fun k hk h => by
      have := List.mem_range.mp hk; simp only [lo, hi] at h; omega)]

/-- One whole stage in the shipped order, for any butterfly: each pair `(lo, hi)` gets its butterfly from the
stage's input. (`FftDft.stageNew_spec` is the case of the exact ring butterfly.) -/
theorem stageG_spec (g : τ → β → β → β × β) (table : Nat → τ) (step half blocks : Nat) (x : Arr β) (i k : Nat)
    (hi' : i < blocks) (hk : k < half) :
    stageNew g table step half blocks x (lo half i k) =
        (g (table (k * step)) (x (lo half i k)) (x (hi half i k))).1 ∧
      stageNew g table step half blocks x (hi half i k) =
        (g (table (k * step)) (x (lo half i k)) (x (hi half i k))).2 := by
  have hblk : ∀ i j, i * (2 * half) ≤ j ∧ j < (i + 1) * (2 * half) → j = lo half i (j - i * (2 * half)) ∨
      (j - i * (2 * half) ≥ half ∧ j = hi half i (j - i * (2 * half) - half)) := by
    intro i j hj
    have hsucc : (i + 1) * (2 * half) = i * (2 * half) + 2 * half := Nat.succ_mul _ _
    simp only [lo, hi]; omega
  have F := FftDft.fold_local (List.range blocks) List.nodup_range (fun i x => blockG g table step half i x)
    (fun i j => i * (2 * half) ≤ j ∧ j < (i + 1) * (2 * half))
    (fun i _ x j hj => (blockG_spec g table step half i x).2.2 j (by omega))
    (fun i _ x y hxy j hj => by
      have hsucc : (i + 1) * (2 * half) = i * (2 * half) + 2 * half := Nat.succ_mul _ _
      rcases hblk i j hj with h | ⟨hge, h⟩
      · rw [h]
        have hk : j - i * (2 * half) < half ∨ j - i * (2 * half) ≥ half := by omega
        rcases hk with hk | hk
        · rw [(blockG_spec g table step half i x).1 _ hk, (blockG_spec g table step half i y).1 _ hk,
            hxy _ (by simp only [lo]; omega), hxy _ (by simp only [hi]; omega)]
        · have h2 : lo half i (j - i * (2 * half)) = hi half i (j - i * (2 * half) - half) := by
            simp only [lo, hi]; omega
          rw [h2, (blockG_spec g table step half i x).2.1 _ (by omega),
            (blockG_spec g table step half i y).2.1 _ (by omega),
            hxy _ (by simp only [lo]; omega), hxy _ (by simp only [hi]; omega)]
      · rw [h, (blockG_spec g table step half i x).2.1 _ (by omega),
          (blockG_spec g table step half i y).2.1 _ (by omega),
          hxy _ (by simp only [lo]; omega), hxy _ (by simp only [hi]; omega)])
    (fun i hi1 i' hi2 hne j hj hj' => by
      rcases Nat.lt_or_gt_of_ne hne with h | h
      · have := Nat.mul_le_mul_right (2 * half) (show i + 1 ≤ i' by omega); omega
      · have := Nat.mul_le_mul_right (2 * half) (show i' + 1 ≤ i by omega); omega) x
  have hsucc : (i + 1) * (2 * half) = i * (2 * half) + 2 * half := Nat.succ_mul _ _
  have hm := List.mem_range.mpr hi'
  have hst : stageNew g table step half blocks x =
      (List.range blocks).foldl (fun x s => blockG g table step half s x) x := rfl
  constructor
  · rw [hst, F.1 i hm _ (by simp only [lo]; omega), (blockG_spec g table step half i x).1 k hk]
  · rw [hst, F.1 i hm _ (by simp only [hi]; omega), (blockG_spec g table step half i x).2.1 k hk]

end Generic

/-! ## Index arithmetic of stage `p` of a length-`2^m` transform -/

theorem pow_split (m p : Nat) (hp : p < m) : 2 ^ (m - p - 1) * (2 * 2 ^ p) = 2 ^ m := by
  have := table_step_mul m p hp
  rw [Nat.pow_succ] at this
  rw [← this, Nat.mul_comm 2 (2 ^ p)]

/-- Every position below `2^m` is the `lo` or the `hi` of exactly one butterfly of stage `p`. -/
theorem cover (m p j : Nat) (hp : p < m) (hj : j < 2 ^ m) :
    ∃ i k, i < 2 ^ (m - p - 1) ∧ k < 2 ^ p ∧ (j = lo (2 ^ p) i k ∨ j = hi (2 ^ p) i k) := by
  have hm := pow_split m p hp
  have hpos : 0 < 2 ^ p := Nat.two_pow_pos p
  have hdiv : j / (2 * 2 ^ p) < 2 ^ (m - p - 1) := by
    rw [Nat.div_lt_iff_lt_mul (by omega), hm]; exact hj
  have hmod := Nat.mod_lt j (show 0 < 2 * 2 ^ p by omega)
  have hdm := Nat.div_add_mod' j (2 * 2 ^ p)
  generalize j / (2 * 2 ^ p) = q at hdiv hdm
  generalize j % (2 * 2 ^ p) = r at hmod hdm
  by_cases hr : r < 2 ^ p
  · exact ⟨q, r, hdiv, hr, Or.inl (by simp only [lo]; omega)⟩
  · exact ⟨q, r - 2 ^ p, hdiv, by omega, Or.inr (by simp only [hi]; omega)⟩

theorem lohi_lt (m p i k : Nat) (hp : p < m) (hi' : i < 2 ^ (m - p - 1)) (hk : k < 2 ^ p) :
    lo (2 ^ p) i k < 2 ^ m ∧ hi (2 ^ p) i k < 2 ^ m := by
  have hm := pow_split m p hp
  have h := Nat.mul_le_mul_right (2 * 2 ^ p) (show i + 1 ≤ 2 ^ (m - p - 1) by omega)
  rw [Nat.succ_mul, hm] at h
  simp only [lo, hi]; omega

/-- The twiddle index `k * step` of stage `p` is below `n / 2` (`2^m / 2`, which is `0` for `m = 0`: a one-point
transform reads no twiddle). -/
theorem twiddle_index_lt (m p k : Nat) (hp : p < m) (hk : k < 2 ^ p) : k * 2 ^ (m - p - 1) < 2 ^ m / 2 := by
  have h0 : 2 ^ m / 2 = 2 ^ (m - 1) := by
    rw [show m = (m - 1) + 1 by omega, Nat.pow_succ, Nat.mul_div_cancel _ (by decide)]; rfl
  rw [h0]
  have h1 : 2 ^ p * 2 ^ (m - p - 1) = 2 ^ (m - 1) := by rw [← Nat.pow_add]; congr 1; omega
  have h2 := Nat.mul_le_mul_right (2 ^ (m - p - 1)) (show k + 1 ≤ 2 ^ p by omega)
  have h3 : 0 < 2 ^ (m - p - 1) := Nat.two_pow_pos _
  rw [Nat.succ_mul, h1] at h2; omega

/-! ## Two runs of the stages related position by position -/

section Relate
variable {β1 β2 τ1 τ2 : Type}

/-- The first `q` stages of a length-`2^m` transform, in the shipped order, with any butterfly. -/
def run (g : τ1 → β1 → β1 → β1 × β1) (t : Nat → τ1) (m q : Nat) (y : Arr β1) : Arr β1 :=
  (List.range q).foldl (fun x p => stageNew g t (2 ^ (m - p - 1)) (2 ^ p) (2 ^ (m - p - 1)) x) y

theorem fftNew_eq_run (g : τ1 → β1 → β1 → β1 × β1) (t : Nat → τ1) (m : Nat) (pre post : Arr β1 → Arr β1)
    (x : Arr β1) : fftNew g t m pre post x = post (run g t m m (pre x)) := rfl

/-- If a relation between two arrays holds at every position and each pair of butterflies maps related inputs to
related outputs, the relation `R'` holds at every position after one stage. -/
theorem stage_rel (g1 : τ1 → β1 → β1 → β1 × β1) (g2 : τ2 → β2 → β2 → β2 × β2) (t1 : Nat → τ1) (t2 : Nat → τ2)
    (m p : Nat) (hp : p < m) (R R' : β1 → β2 → Prop)
    (hloc : ∀ k, k < 2 ^ p → ∀ a1 a2 b1 b2, R a1 a2 → R b1 b2 →
      R' (g1 (t1 (k * 2 ^ (m - p - 1))) a1 b1).1 (g2 (t2 (k * 2 ^ (m - p - 1))) a2 b2).1 ∧
      R' (g1 (t1 (k * 2 ^ (m - p - 1))) a1 b1).2 (g2 (t2 (k * 2 ^ (m - p - 1))) a2 b2).2)
    (x1 : Arr β1) (x2 : Arr β2) (hx : ∀ j, j < 2 ^ m → R (x1 j) (x2 j)) :
    ∀ j, j < 2 ^ m → R' (stageNew g1 t1 (2 ^ (m - p - 1)) (2 ^ p) (2 ^ (m - p - 1)) x1 j)
      (stageNew g2 t2 (2 ^ (m - p - 1)) (2 ^ p) (2 ^ (m - p - 1)) x2 j) := by
  intro j hj
  obtain ⟨i, k, hi', hk, hjlk⟩ := cover m p j hp hj
  obtain ⟨hl, hh⟩ := lohi_lt m p i k hp hi' hk
  have s1 := stageG_spec g1 t1 (2 ^ (m - p - 1)) (2 ^ p) (2 ^ (m - p - 1)) x1 i k hi' hk
  have s2 := stageG_spec g2 t2 (2 ^ (m - p - 1)) (2 ^ p) (2 ^ (m - p - 1)) x2 i k hi' hk
  have H := hloc k hk _ _ _ _ (hx _ hl) (hx _ hh)
  rcases hjlk with rfl | rfl
  · rw [s1.1, s2.1]; exact H.1
  · rw [s1.2, s2.2]; exact H.2

/-- A family of relations `Rf p`, preserved from stage `p` to `p + 1` by every pair of butterflies, holds after all
stages if it holds before the first. -/
theorem run_rel (g1 : τ1 → β1 → β1 → β1 × β1) (g2 : τ2 → β2 → β2 → β2 × β2) (t1 : Nat → τ1) (t2 : Nat → τ2)
    (m : Nat) (Rf : Nat → β1 → β2 → Prop)
    (hloc : ∀ p, p < m → ∀ k, k < 2 ^ p → ∀ a1 a2 b1 b2, Rf p a1 a2 → Rf p b1 b2 →
      Rf (p + 1) (g1 (t1 (k * 2 ^ (m - p - 1))) a1 b1).1 (g2 (t2 (k * 2 ^ (m - p - 1))) a2 b2).1 ∧
      Rf (p + 1) (g1 (t1 (k * 2 ^ (m - p - 1))) a1 b1).2 (g2 (t2 (k * 2 ^ (m - p - 1))) a2 b2).2)
    (y1 : Arr β1) (y2 : Arr β2) (h0 : ∀ j, j < 2 ^ m → Rf 0 (y1 j) (y2 j)) :
    ∀ q, q ≤ m → ∀ j, j < 2 ^ m → Rf q (run g1 t1 m q y1 j) (run g2 t2 m q y2 j) := by
  intro q
  induction q with
  | zero => intro _ j hj; exact h0 j hj
  | succ q ih =>
    intro hq j hj
    have e1 : run g1 t1 m (q + 1) y1 =
        stageNew g1 t1 (2 ^ (m - q - 1)) (2 ^ q) (2 ^ (m - q - 1)) (run g1 t1 m q y1) := by
      simp only [run, List.range_succ, List.foldl_append, List.foldl_cons, List.foldl_nil]
    have e2 : run g2 t2 m (q + 1) y2 =
        stageNew g2 t2 (2 ^ (m - q - 1)) (2 ^ q) (2 ^ (m - q - 1)) (run g2 t2 m q y2) := by
      simp only [run, List.range_succ, List.foldl_append, List.foldl_cons, List.foldl_nil]
    rw [e1, e2]
    exact stage_rel g1 g2 t1 t2 m q (by omega) (Rf q) (Rf (q + 1)) (hloc q (by omega)) _ _
      (ih (by omega)) j hj

end Relate

/-! ## Magnitudes without square roots -/

section Num
variable {K : Type} [CommRing K] [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K]

/-- The squared modulus of `(re, im)`. -/
def sq (z : K × K) : K := z.1 * z.1 + z.2 * z.2

/-- `A` bounds the modulus of `z`. -/
def Bnd (z : K × K) (A : K) : Prop := 0 ≤ A ∧ sq z ≤ A * A

def cadd (z w : K × K) : K × K := (z.1 + w.1, z.2 + w.2)
def csub (z w : K × K) : K × K := (z.1 - w.1, z.2 - w.2)
/-- The twiddle product as Rust writes it: `w = (c, s)`, `(b.re·c − b.im·s, b.re·s + b.im·c)`. -/
def cmul (w b : K × K) : K × K := (b.1 * w.1 - b.2 * w.2, b.1 * w.2 + b.2 * w.1)

theorem mul_self_nonneg' (a : K) : 0 ≤ a * a := by
  rcases (Std.le_total : (0 : K) ≤ a ∨ a ≤ 0) with h | h
  · exact OrderedRing.mul_nonneg h h
  · exact OrderedRing.mul_nonneg_of_nonpos_of_nonpos h h

theorem sq_nonneg' (z : K × K) : 0 ≤ sq z := by
  have := mul_self_nonneg' z.1; have := mul_self_nonneg' z.2; unfold sq; grind

/-- From `t² ≤ A²` and `A ≥ 0`: `t ≤ A`. -/
theorem le_of_sq_le (t A : K) (hA : 0 ≤ A) (h : t * t ≤ A * A) : t ≤ A := by
  rcases (Std.le_total : t ≤ A ∨ A ≤ t) with h1 | h1
  · exact h1
  · -- `t ≥ A ≥ 0`: then `(t − A)·(t − A) ≤ (t − A)·(t + A) = t² − A² ≤ 0`, so `t = A`
    have h5 : 0 ≤ (t - A) * (t - A) := mul_self_nonneg' _
    have h6 := OrderedRing.mul_le_mul_of_nonneg_left (show t - A ≤ t + A by grind) (show 0 ≤ t - A by grind)
    have h7 : (t - A) * (t + A) = t * t - A * A := by grind
    have h8 : (t - A) * (t - A) = 0 := by grind
    have h9 : t - A = 0 := by
      rcases Std.le_iff_lt_or_eq.mp (show 0 ≤ t - A by grind) with h' | h'
      · have := OrderedRing.mul_pos h' h'; grind
      · grind
    grind

theorem mul_le_mul_nonneg (a b c d : K) (hac : a ≤ c) (hbd : b ≤ d) (ha : 0 ≤ a) (hb : 0 ≤ b) :
    a * b ≤ c * d := by
  have h1 := OrderedRing.mul_le_mul_of_nonneg_right hac hb
  have h2 := OrderedRing.mul_le_mul_of_nonneg_left hbd (show 0 ≤ c by grind)
  grind

theorem sq_le_sq (a A : K) (ha : 0 ≤ a) (h : a ≤ A) : a * a ≤ A * A := mul_le_mul_nonneg a a A A h h ha ha

theorem bnd_mono {z : K × K} {A B : K} (h : Bnd z A) (hAB : A ≤ B) : Bnd z B :=
  ⟨by have := h.1; grind, by have := sq_le_sq A B h.1 hAB; have := h.2; grind⟩

theorem bnd_zero (A : K) (hA : 0 ≤ A) : Bnd ((0, 0) : K × K) A :=
  ⟨hA, by have := mul_self_nonneg' A; unfold sq; grind⟩

/-- The triangle inequality. -/
theorem bnd_add {z w : K × K} {A B : K} (hz : Bnd z A) (hw : Bnd w B) : Bnd (cadd z w) (A + B) := by
  obtain ⟨hA, hz⟩ := hz; obtain ⟨hB, hw⟩ := hw
  refine ⟨by grind, ?_⟩
  -- Cauchy–Schwarz in the plane: `(z·w)² + (z×w)² = |z|²|w|²`
  have hcs : (z.1 * w.1 + z.2 * w.2) * (z.1 * w.1 + z.2 * w.2) ≤ (A * B) * (A * B) := by
    have h1 : 0 ≤ (z.1 * w.2 - z.2 * w.1) * (z.1 * w.2 - z.2 * w.1) := mul_self_nonneg' _
    have h2 := mul_le_mul_nonneg (sq z) (sq w) (A * A) (B * B) hz hw (sq_nonneg' z) (sq_nonneg' w)
    unfold sq at h2; grind
  have hdot := le_of_sq_le _ _ (OrderedRing.mul_nonneg hA hB) hcs
  unfold sq cadd at *; grind

theorem bnd_neg {w : K × K} {B : K} (hw : Bnd w B) : Bnd ((-w.1, -w.2) : K × K) B :=
  ⟨hw.1, by have := hw.2; unfold sq at *; grind⟩

theorem bnd_sub {z w : K × K} {A B : K} (hz : Bnd z A) (hw : Bnd w B) : Bnd (csub z w) (A + B) := by
  have := bnd_add hz (bnd_neg hw)
  have e : csub z w = cadd z ((-w.1, -w.2) : K × K) := by unfold csub cadd; ext <;> simp <;> grind
  rw [e]; exact this

omit [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K] in
/-- Bounds move along equal vectors. -/
theorem bnd_congr {z z' : K × K} {A : K} (h : Bnd z A) (e : z = z') : Bnd z' A := e ▸ h

omit [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K] in
theorem sq_cmul (w b : K × K) : sq (cmul w b) = sq w * sq b := by unfold sq cmul; grind

theorem bnd_cmul {w b : K × K} {W B : K} (hw : Bnd w W) (hb : Bnd b B) : Bnd (cmul w b) (W * B) := by
  refine ⟨OrderedRing.mul_nonneg hw.1 hb.1, ?_⟩
  rw [sq_cmul]
  have := mul_le_mul_nonneg (sq w) (sq b) (W * W) (B * B) hw.2 hb.2 (sq_nonneg' w) (sq_nonneg' b)
  grind

end Num

/-! ## The rounded butterfly -/

section Rounded
variable {K : Type} [CommRing K] [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K]

/-- The rounding model: every rounded result is `x + x·d + e` with `|d| ≤ u`, `|e| ≤ η`. -/
def RoundModel (fl : K → K) (u η : K) : Prop :=
  ∀ x, ∃ d e, fl x = x + x * d + e ∧ d * d ≤ u * u ∧ e * e ≤ η * η

/-- The computed butterfly: Rust's (`Fft.rustButterfly`), every operation rounded by `fl`. -/
def compBf (fl : K → K) : K × K → K × K → K × K → (K × K) × (K × K) :=
  rustButterfly (fun a b => fl (a + b)) (fun a b => fl (a - b)) (fun a b => fl (a * b))

/-- The exact butterfly: the same formula without rounding. -/
def exactBf : K × K → K × K → K × K → (K × K) × (K × K) :=
  rustButterfly (fun a b => a + b) (fun a b => a - b) (fun a b => a * b)

omit [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K] in
theorem exactBf_eq (c s : K) (a b : K × K) :
    exactBf (c, s) a b = (cadd a (cmul (c, s) b), csub a (cmul (c, s) b)) := rfl

/-- Rounding both parts of `z` moves it by at most `u·|z| + r·η`. -/
theorem round_pair {fl : K → K} {u η r : K} (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η) (hr : 0 ≤ r)
    (hr2 : 2 ≤ r * r) {z : K × K} {A : K} (hz : Bnd z A) :
    Bnd (csub (fl z.1, fl z.2) z) (u * A + r * η) := by
  obtain ⟨d1, e1, h1, hd1, he1⟩ := hfl z.1
  obtain ⟨d2, e2, h2, hd2, he2⟩ := hfl z.2
  have hV : Bnd ((z.1 * d1, z.2 * d2) : K × K) (u * A) := by
    refine ⟨OrderedRing.mul_nonneg hu hz.1, ?_⟩
    have a1 := OrderedRing.mul_le_mul_of_nonneg_left hd1 (mul_self_nonneg' z.1)
    have a2 := OrderedRing.mul_le_mul_of_nonneg_left hd2 (mul_self_nonneg' z.2)
    have a3 := OrderedRing.mul_le_mul_of_nonneg_left hz.2 (mul_self_nonneg' u)
    unfold sq at *; grind
  have hE : Bnd ((e1, e2) : K × K) (r * η) := by
    refine ⟨OrderedRing.mul_nonneg hr hη, ?_⟩
    have a1 := OrderedRing.mul_le_mul_of_nonneg_right hr2 (mul_self_nonneg' η)
    unfold sq; grind
  have e : csub (fl z.1, fl z.2) z = cadd ((z.1 * d1, z.2 * d2) : K × K) (e1, e2) := by
    unfold csub cadd; rw [h1, h2]; ext <;> simp <;> grind
  rw [e]; exact bnd_add hV hE

/-- The twiddle product with rounded products, before the rounded difference and sum, is within
`r·u·|w|·|b| + 2·r·η` of the exact product. -/
theorem prod_err {fl : K → K} {u η r : K} (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η) (hr : 0 ≤ r)
    (hr2 : 2 ≤ r * r) {c s : K} {b : K × K} {W B : K} (hw : Bnd (c, s) W) (hb : Bnd b B) :
    Bnd (csub (fl (b.1 * c) - fl (b.2 * s), fl (b.1 * s) + fl (b.2 * c)) (cmul (c, s) b))
      (r * u * (W * B) + 2 * r * η) := by
  obtain ⟨d1, e1, h1, hd1, he1⟩ := hfl (b.1 * c)
  obtain ⟨d2, e2, h2, hd2, he2⟩ := hfl (b.2 * s)
  obtain ⟨d3, e3, h3, hd3, he3⟩ := hfl (b.1 * s)
  obtain ⟨d4, e4, h4, hd4, he4⟩ := hfl (b.2 * c)
  have hV : Bnd ((b.1 * c * d1 - b.2 * s * d2, b.1 * s * d3 + b.2 * c * d4) : K × K) (r * u * (W * B)) := by
    refine ⟨OrderedRing.mul_nonneg (OrderedRing.mul_nonneg hr hu) (OrderedRing.mul_nonneg hw.1 hb.1), ?_⟩
    -- `(p·d − q·d')² ≤ 2(p·d)² + 2(q·d')²` and `d² ≤ u²`
    have q1 := mul_self_nonneg' (b.1 * c * d1 + b.2 * s * d2)
    have q2 := mul_self_nonneg' (b.1 * s * d3 - b.2 * c * d4)
    have a1 := OrderedRing.mul_le_mul_of_nonneg_left hd1 (mul_self_nonneg' (b.1 * c))
    have a2 := OrderedRing.mul_le_mul_of_nonneg_left hd2 (mul_self_nonneg' (b.2 * s))
    have a3 := OrderedRing.mul_le_mul_of_nonneg_left hd3 (mul_self_nonneg' (b.1 * s))
    have a4 := OrderedRing.mul_le_mul_of_nonneg_left hd4 (mul_self_nonneg' (b.2 * c))
    -- `|w|²|b|² ≤ W²B²`, then `2 ≤ r²`
    have a5 := mul_le_mul_nonneg (sq ((c, s) : K × K)) (sq b) (W * W) (B * B) hw.2 hb.2 (sq_nonneg' _) (sq_nonneg' _)
    have a6 := OrderedRing.mul_le_mul_of_nonneg_left a5 (OrderedRing.mul_nonneg (show (0 : K) ≤ 2 by grind)
      (mul_self_nonneg' u))
    have a7 := OrderedRing.mul_le_mul_of_nonneg_right hr2
      (mul_self_nonneg' (u * (W * B)))
    unfold sq at *; simp only at *; grind
  have hE : Bnd ((e1 - e2, e3 + e4) : K × K) (2 * r * η) := by
    refine ⟨OrderedRing.mul_nonneg (OrderedRing.mul_nonneg (by grind) hr) hη, ?_⟩
    have q1 := mul_self_nonneg' (e1 + e2)
    have q2 := mul_self_nonneg' (e3 - e4)
    have a1 := OrderedRing.mul_le_mul_of_nonneg_right hr2 (mul_self_nonneg' η)
    unfold sq; grind
  have e : csub (fl (b.1 * c) - fl (b.2 * s), fl (b.1 * s) + fl (b.2 * c)) (cmul (c, s) b) =
      cadd ((b.1 * c * d1 - b.2 * s * d2, b.1 * s * d3 + b.2 * c * d4) : K × K) (e1 - e2, e3 + e4) := by
    unfold csub cadd cmul; rw [h1, h2, h3, h4]; ext <;> simp <;> grind
  rw [e]; exact bnd_add hV hE

/-! ## The error of one stage -/

/-- The parts of the one-butterfly error bound: `dPb` for the rounded products, `Tb` for the whole twiddle product,
`stepE` for an output (`E` is the input error, `M` the input magnitude). -/
def dPb (u η r τ E M : K) : K := r * u * ((1 + τ) * (M + E)) + 2 * r * η
def Tb (u η r τ E M : K) : K :=
  (u * ((1 + τ) * (M + E) + dPb u η r τ E M) + r * η) + dPb u η r τ E M + τ * (M + E) + 1 * E
def stepE (u η r τ E M : K) : K :=
  (u * ((M + E) + (M + Tb u η r τ E M)) + r * η) + E + Tb u η r τ E M

theorem bnd_one {w : K × K} (hw : sq w = 1) : Bnd w 1 :=
  ⟨by have := OrderedRing.zero_lt_one (R := K); grind, by grind⟩

/-- **One butterfly.** Inputs of modulus at most `M` computed with error at most `E`, a table twiddle within `τ` of
an exact twiddle of modulus one: both outputs are within `stepE` of the exact outputs, which have modulus at most
`2M`. -/
theorem local_step {fl : K → K} {u η r τ : K} (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η) (hr : 0 ≤ r)
    (hr2 : 2 ≤ r * r) (w wc a b a' b' : K × K) (E M : K)
    (hw : sq w = 1) (hwc : Bnd (csub wc w) τ) (ha : Bnd a M) (hb : Bnd b M)
    (ha' : Bnd (csub a' a) E) (hb' : Bnd (csub b' b) E) :
    (Bnd (csub (compBf fl wc a' b').1 (exactBf w a b).1) (stepE u η r τ E M) ∧
        Bnd (exactBf w a b).1 (2 * M)) ∧
      (Bnd (csub (compBf fl wc a' b').2 (exactBf w a b).2) (stepE u η r τ E M) ∧
        Bnd (exactBf w a b).2 (2 * M)) := by
  obtain ⟨c, s⟩ := wc
  obtain ⟨c0, s0⟩ := w
  have h1 := bnd_one hw
  have hwcB : Bnd ((c, s) : K × K) (1 + τ) :=
    bnd_congr (bnd_add h1 hwc) (by unfold cadd csub; ext <;> simp <;> grind)
  have hb'B : Bnd b' (M + E) := bnd_congr (bnd_add hb hb') (by unfold cadd csub; ext <;> simp <;> grind)
  have ha'B : Bnd a' (M + E) := bnd_congr (bnd_add ha ha') (by unfold cadd csub; ext <;> simp <;> grind)
  -- the twiddle product
  have hP := bnd_cmul hwcB hb'B
  have hD := prod_err hfl hu hη hr hr2 hwcB hb'B
  generalize hDdef : ((fl (b'.1 * c) - fl (b'.2 * s), fl (b'.1 * s) + fl (b'.2 * c)) : K × K) = D at hD
  have hDB : Bnd D ((1 + τ) * (M + E) + dPb u η r τ E M) :=
    bnd_congr (bnd_add hP hD) (by unfold cadd csub; ext <;> simp <;> grind)
  have ht := round_pair hfl hu hη hr hr2 hDB
  generalize htdef : ((fl D.1, fl D.2) : K × K) = t at ht
  have hwb : Bnd (cmul (c0, s0) b) (1 * M) := bnd_cmul h1 hb
  have hT : Bnd (csub t (cmul (c0, s0) b)) (Tb u η r τ E M) := by
    have := bnd_add (bnd_add (bnd_add ht hD) (bnd_cmul hwc hb'B)) (bnd_cmul h1 hb')
    refine bnd_congr this ?_
    unfold cadd csub cmul; ext <;> simp <;> grind
  have htB : Bnd t (M + Tb u η r τ E M) :=
    bnd_mono (bnd_congr (bnd_add hwb hT) (by unfold cadd csub; ext <;> simp <;> grind)) (by grind)
  -- the outputs
  have hcomp : compBf fl (c, s) a' b' = ((fl (a'.1 + t.1), fl (a'.2 + t.2)), (fl (a'.1 - t.1), fl (a'.2 - t.2))) := by
    rw [← htdef, ← hDdef]; rfl
  rw [hcomp, exactBf_eq]
  have hS1 := round_pair hfl hu hη hr hr2 (bnd_add ha'B htB)
  have hS2 := round_pair hfl hu hη hr hr2 (bnd_sub ha'B htB)
  have hM2 : ∀ z, Bnd z (M + 1 * M) → Bnd z (2 * M) := fun z h => bnd_mono h (by grind)
  refine ⟨⟨?_, hM2 _ (bnd_add ha hwb)⟩, ⟨?_, hM2 _ (bnd_sub ha hwb)⟩⟩
  · refine bnd_congr (bnd_add (bnd_add hS1 ha') hT) ?_
    unfold cadd csub; ext <;> simp <;> grind
  · have := bnd_sub (bnd_add hS2 ha') hT
    refine bnd_congr this ?_
    unfold cadd csub; ext <;> simp <;> grind

end Rounded

/-! ## The whole transform -/

section Whole
variable {K : Type} [CommRing K] [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K]

/-- The error bound after `p` stages: `stepE` applied with the magnitude `2^p·M0` of stage `p`. -/
def errB (u η r τ M0 : K) : Nat → K
  | 0 => 0
  | p + 1 => stepE u η r τ (errB u η r τ M0 p) ((2 : K) ^ p * M0)

/-- **All stages.** If every input of the stages has modulus at most `M0`, every position after the `m` stages of a
length-`2^m` transform is within `errB m` of the exact result, which has modulus at most `2^m·M0`. -/
theorem run_error {fl : K → K} {u η r τ : K} (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η) (hr : 0 ≤ r)
    (hr2 : 2 ≤ r * r) (M0 : K) (wt ct : Nat → K × K) (m : Nat)
    (hw : ∀ j, j < 2 ^ m / 2 → sq (wt j) = 1) (hc : ∀ j, j < 2 ^ m / 2 → Bnd (csub (ct j) (wt j)) τ)
    (y : Arr (K × K)) (hy : ∀ j, j < 2 ^ m → Bnd (y j) M0) :
    ∀ j, j < 2 ^ m → Bnd (csub (run (compBf fl) ct m m y j) (run exactBf wt m m y j)) (errB u η r τ M0 m) ∧
      Bnd (run exactBf wt m m y j) ((2 : K) ^ m * M0) := by
  refine run_rel (compBf fl) exactBf ct wt m
    (fun p a' a => Bnd (csub a' a) (errB u η r τ M0 p) ∧ Bnd a ((2 : K) ^ p * M0)) ?_ y y ?_ m (Nat.le_refl m)
  · intro p hp k hk a1 a2 b1 b2 ha hb
    have hidx := twiddle_index_lt m p k hp hk
    have L := local_step hfl hu hη hr hr2 (wt _) (ct _) a2 b2 a1 b1 _ _ (hw _ hidx) (hc _ hidx)
      ha.2 hb.2 ha.1 hb.1
    have hpow : (2 : K) ^ (p + 1) * M0 = 2 * ((2 : K) ^ p * M0) := by rw [Semiring.pow_succ]; grind
    simp only [hpow]
    exact L
  · intro j hj
    have hy0 : Bnd (y j) ((2 : K) ^ 0 * M0) := bnd_mono (hy j hj) (by rw [Semiring.pow_zero]; grind)
    refine ⟨bnd_congr (bnd_zero 0 (by grind)) ?_, hy0⟩
    unfold csub; ext <;> simp <;> grind

/-- **The shipped forward transform** (bit reversal, then the stages, no final scaling): every output bin is within
`errB m` of the exact transform with exact twiddles. -/
theorem fft_error {fl : K → K} {u η r τ : K} (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η) (hr : 0 ≤ r)
    (hr2 : 2 ≤ r * r) (M0 : K) (wt ct : Nat → K × K) (m : Nat)
    (hw : ∀ j, j < 2 ^ m / 2 → sq (wt j) = 1) (hc : ∀ j, j < 2 ^ m / 2 → Bnd (csub (ct j) (wt j)) τ)
    (x : Arr (K × K)) (hx : ∀ t, t < 2 ^ m → Bnd (x t) M0) :
    ∀ k, k < 2 ^ m → Bnd (csub (fftNew (compBf fl) ct m (fun x j => x (FftDft.rev m j)) id x k)
      (fftNew exactBf wt m (fun x j => x (FftDft.rev m j)) id x k)) (errB u η r τ M0 m) :=
  fun k hk => (run_error hfl hu hη hr hr2 M0 wt ct m hw hc (fun j => x (FftDft.rev m j))
    (fun j _ => hx _ (FftDft.rev_lt m j)) k hk).1

/-! ## A closed form -/

attribute [local instance] Semiring.natCast

/-- The coefficients of the one-stage recursion `stepE E M = cA·E + cB·M + cC`. -/
def kap (u r τ : K) : K := u * (1 + τ) + τ + (1 + u) * (r * u * (1 + τ))
def cA (u r τ : K) : K := (1 + u) * (2 + kap u r τ)
def cB (u r τ : K) : K := 2 * u + (1 + u) * kap u r τ
def cC (u η r : K) : K := (1 + u) * (r * η * (3 + 2 * u)) + r * η

omit [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K] in
theorem stepE_lin (u η r τ E M : K) : stepE u η r τ E M = cA u r τ * E + cB u r τ * M + cC u η r := by
  unfold stepE Tb dPb cA cB cC kap; grind

theorem two_pow_ge_one (p : Nat) : (1 : K) ≤ (2 : K) ^ p := by
  induction p with
  | zero => rw [Semiring.pow_zero]; grind
  | succ p ih => rw [Semiring.pow_succ]; grind

/-- **Closed form.** If `L` and `H` satisfy the two conditions, `errB p ≤ 2^p · p · (L·M0 + H)` for every `p ≤ m`.
For binary64 (`u = 2^-53`) `L` can be taken just above `cB / 2 ≈ (1 + (1 + r)/2)·u + τ/2` and `H` just above
`cC / 2 ≈ 2·r·η`: the conditions only ask `(cA − 2)·m`, a number near `m·2^-52`, to be small. -/
theorem errB_le {u η r τ M0 L H : K} (hu : 0 ≤ u) (hη : 0 ≤ η) (hr : 0 ≤ r) (hτ : 0 ≤ τ) (hM0 : 0 ≤ M0)
    (hL : 0 ≤ L) (hH : 0 ≤ H) (m : Nat)
    (h1 : (cA u r τ - 2) * (m : K) * L + cB u r τ ≤ 2 * L)
    (h2 : (cA u r τ - 2) * (m : K) * H + cC u η r ≤ 2 * H) :
    ∀ p, p ≤ m → errB u η r τ M0 p ≤ (2 : K) ^ p * ((p : K) * (L * M0 + H)) := by
  have hk : 0 ≤ kap u r τ := by
    have a1 := OrderedRing.mul_nonneg hu (show 0 ≤ 1 + τ by grind)
    have a2 := OrderedRing.mul_nonneg (OrderedRing.mul_nonneg hr hu) (show 0 ≤ 1 + τ by grind)
    have a3 := OrderedRing.mul_nonneg (show 0 ≤ 1 + u by grind) a2
    unfold kap; grind
  have hD : 0 ≤ cA u r τ - 2 := by
    have := OrderedRing.mul_nonneg hu (show 0 ≤ 2 + kap u r τ by grind); unfold cA; grind
  have hC : 0 ≤ cC u η r := by
    have a1 := OrderedRing.mul_nonneg (OrderedRing.mul_nonneg hr hη) (show 0 ≤ 3 + 2 * u by grind)
    have a2 := OrderedRing.mul_nonneg (show 0 ≤ 1 + u by grind) a1
    have a3 := OrderedRing.mul_nonneg hr hη
    unfold cC; grind
  intro p
  induction p with
  | zero =>
    intro _
    show (0 : K) ≤ (2 : K) ^ 0 * (((0 : Nat) : K) * (L * M0 + H))
    rw [Semiring.pow_zero, Semiring.natCast_zero]; grind
  | succ p ih =>
    intro hp
    have ih := ih (by omega)
    show stepE u η r τ (errB u η r τ M0 p) ((2 : K) ^ p * M0) ≤
      (2 : K) ^ (p + 1) * (((p + 1 : Nat) : K) * (L * M0 + H))
    rw [stepE_lin, Semiring.pow_succ, Semiring.natCast_succ]
    generalize hP : (2 : K) ^ p = P at ih
    have hP1 : 1 ≤ P := hP ▸ two_pow_ge_one p
    have hq0 : (0 : K) ≤ (p : K) := OrderedRing.natCast_nonneg
    have hqm : (p : K) ≤ (m : K) := OrderedRing.natCast_le_natCast_of_le _ _ (by omega)
    generalize (p : K) = q at ih hq0 hqm
    generalize (m : K) = mm at h1 h2 hqm
    generalize hD' : cA u r τ - 2 = D at hD h1 h2
    have hA : cA u r τ = D + 2 := by grind
    rw [hA]
    have hPM : 0 ≤ P * M0 := OrderedRing.mul_nonneg (by grind) hM0
    -- the error term: `(D+2)·E ≤ (D+2)·P·q·(L·M0 + H)`
    have e1 := OrderedRing.mul_le_mul_of_nonneg_left ih (show 0 ≤ D + 2 by grind)
    -- the `L` part: `D·q·L·P·M0 ≤ D·mm·L·P·M0`, then `h1` times `P·M0`
    have e2 := OrderedRing.mul_le_mul_of_nonneg_right hqm
      (OrderedRing.mul_nonneg (OrderedRing.mul_nonneg hD hL) hPM)
    have e3 := OrderedRing.mul_le_mul_of_nonneg_right h1 hPM
    -- the `H` part: `D·q·H·P ≤ D·mm·H·P`, `cC ≤ cC·P`, then `h2` times `P`
    have e4 := OrderedRing.mul_le_mul_of_nonneg_right hqm
      (OrderedRing.mul_nonneg (OrderedRing.mul_nonneg hD hH) (show 0 ≤ P by grind))
    have e5 := OrderedRing.mul_le_mul_of_nonneg_left hP1 hC
    have e6 := OrderedRing.mul_le_mul_of_nonneg_right h2 (show 0 ≤ P by grind)
    grind

/-- **The shipped forward transform, closed form**: every output bin of a length-`n = 2^m` transform of inputs of
modulus at most `M0` is within `n · log₂ n · (L·M0 + H)` of the exact transform. -/
theorem fft_error_closed {fl : K → K} {u η r τ : K} (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η)
    (hr : 0 ≤ r) (hr2 : 2 ≤ r * r) (hτ : 0 ≤ τ) (M0 L H : K) (hM0 : 0 ≤ M0) (hL : 0 ≤ L) (hH : 0 ≤ H)
    (wt ct : Nat → K × K) (m : Nat)
    (h1 : (cA u r τ - 2) * (m : K) * L + cB u r τ ≤ 2 * L)
    (h2 : (cA u r τ - 2) * (m : K) * H + cC u η r ≤ 2 * H)
    (hw : ∀ j, j < 2 ^ m / 2 → sq (wt j) = 1) (hc : ∀ j, j < 2 ^ m / 2 → Bnd (csub (ct j) (wt j)) τ)
    (x : Arr (K × K)) (hx : ∀ t, t < 2 ^ m → Bnd (x t) M0) :
    ∀ k, k < 2 ^ m → Bnd (csub (fftNew (compBf fl) ct m (fun x j => x (FftDft.rev m j)) id x k)
      (fftNew exactBf wt m (fun x j => x (FftDft.rev m j)) id x k)) ((2 : K) ^ m * ((m : K) * (L * M0 + H))) :=
  fun k hk => bnd_mono (fft_error hfl hu hη hr hr2 M0 wt ct m hw hc x hx k hk)
    (errB_le hu hη hr hτ hM0 hL hH m h1 h2 m (Nat.le_refl m))

/-- Exact normalization by the reciprocal of a positive length cancels the growth factor in a bin bound. -/
private theorem normalize_bnd {c N A : K} {z : K × K} (hN : 1 ≤ N) (hc : c * N = 1)
    (hz : Bnd z (N * A)) : Bnd (c * z.1, c * z.2) A := by
  have hc0 : 0 ≤ c := by
    rcases (Std.le_total : 0 ≤ c ∨ c ≤ 0) with h | h
    · exact h
    · have := OrderedRing.mul_le_mul_of_nonneg_right h (show 0 ≤ N by grind)
      grind
  have h := bnd_cmul (show Bnd (c, 0) c from ⟨hc0, by unfold sq; grind⟩) hz
  rw [← Semiring.mul_assoc, hc, Semiring.one_mul] at h
  refine bnd_congr h ?_
  unfold cmul
  apply Prod.ext <;> simp only <;> grind

/-- A single rounded division of each component by `N`. The unnormalized exact bin is bounded by
`N·M` and the error before division by `N·E`. Here `c·N = 1` describes exact division inside `fl`. -/
theorem inverse_scale_error {fl : K → K} {u η r c N E M : K} (hfl : RoundModel fl u η)
    (hu : 0 ≤ u) (hη : 0 ≤ η) (hr : 0 ≤ r) (hr2 : 2 ≤ r * r) (hN : 1 ≤ N) (hc : c * N = 1)
    {z y : K × K} (he : Bnd (csub z y) (N * E)) (hy : Bnd y (N * M)) :
    Bnd (csub (fl (c * z.1), fl (c * z.2)) (c * y.1, c * y.2)) ((1 + u) * E + u * M + r * η) := by
  have he' := normalize_bnd hN hc he
  have hy' := normalize_bnd hN hc hy
  have hz : Bnd (c * z.1, c * z.2) (E + M) := by
    refine bnd_congr (bnd_add he' hy') ?_
    unfold cadd csub
    apply Prod.ext <;> simp only <;> grind
  have h := bnd_add (round_pair hfl hu hη hr hr2 hz) he'
  rw [show (1 + u) * E + u * M + r * η = u * (E + M) + r * η + E by grind]
  refine bnd_congr h ?_
  unfold cadd csub
  apply Prod.ext <;> simp only <;> grind

end Whole

/-- The constants used by the Rust double-double test satisfy the two coefficient inequalities of `errB_le`
for every exponent from 0 to 17, and the final absolute rounding term fits in one subnormal unit.
The exact rational `L` is the binary64 value with bits `0x3cc8_d413_ccd0_0053` (exponent −51).
This checks the numerical inequalities only. Rounding and twiddle accuracy remain premises. -/
theorem binary64_error_constants :
    let u : Rat := 1 / 2^53
    let η : Rat := 1 / 2^1075
    let r : Rat := 14142135623731 / 10^13
    let τ : Rat := 1 / 2^50
    let L : Rat := 0x18d413ccd00053 / 2^103
    let H : Rat := 1 / 2^1073
    0 ≤ u ∧ 0 ≤ η ∧ 0 ≤ r ∧ 2 ≤ r * r ∧ r * η ≤ 1 / 2^1074 ∧
    0 ≤ τ ∧ 0 ≤ L ∧ 0 ≤ H ∧ ∀ m : Fin 18,
      (cA u r τ - 2) * (m.val : Rat) * L + cB u r τ ≤ 2 * L ∧
      (cA u r τ - 2) * (m.val : Rat) * H + cC u η r ≤ 2 * H := by
  decide +kernel

/-! ## The hypotheses can hold

Over `Rat`, exact arithmetic is a rounding model with `u = η = 0`, and `(1, 0)` is a twiddle of modulus one, so
`fft_error` is not vacuous. -/

example : RoundModel (fun x : Rat => x) 0 0 := fun x => ⟨0, 0, by grind, by grind, by grind⟩
example : sq ((1, 0) : Rat × Rat) = 1 := by unfold sq; grind

/-! ## Against the DFT

`fft_error` compares the computed transform with the same formula over exact pairs. Pairs over `K` with the complex
product form a commutative ring (`cxRing`), the exact butterfly is `FftDft.bf` in it, so by `FftDft.fftNew_is_dft` the
exact transform with twiddles `ω^j` is the DFT. -/

section Dft
variable {K : Type} [CommRing K] [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K]

attribute [local instance] Semiring.natCast Ring.intCast

/-- `z^n` for the complex product. -/
def cpow (z : K × K) : Nat → K × K
  | 0 => (1, 0)
  | n + 1 => cmul z (cpow z n)

/-! The pair operations, as local instances, with their parts as `rfl` lemmas. -/

local instance cxAdd : Add (K × K) := ⟨fun z w => (z.1 + w.1, z.2 + w.2)⟩
local instance cxMul : Mul (K × K) := ⟨fun z w => (z.1 * w.1 - z.2 * w.2, z.1 * w.2 + z.2 * w.1)⟩
local instance cxNeg : Neg (K × K) := ⟨fun z => (-z.1, -z.2)⟩
local instance cxSub : Sub (K × K) := ⟨fun z w => (z.1 - w.1, z.2 - w.2)⟩
local instance cxNatCast : NatCast (K × K) := ⟨fun n => ((n : K), 0)⟩
local instance cxIntCast : IntCast (K × K) := ⟨fun i => ((i : K), 0)⟩
local instance cxOfNat (n : Nat) : OfNat (K × K) n := ⟨((n : K), 0)⟩
local instance cxNsmul : SMul Nat (K × K) := ⟨fun n z => ((n : K) * z.1, (n : K) * z.2)⟩
local instance cxZsmul : SMul Int (K × K) := ⟨fun i z => ((i : K) * z.1, (i : K) * z.2)⟩
local instance cxPow : HPow (K × K) Nat (K × K) := ⟨fun z n => cpow z n⟩

section
omit [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K]
variable (z w : K × K) (n : Nat) (i : Int)
theorem cx_add : z + w = (z.1 + w.1, z.2 + w.2) := rfl
theorem cx_mul : z * w = (z.1 * w.1 - z.2 * w.2, z.1 * w.2 + z.2 * w.1) := rfl
theorem cx_neg : -z = (-z.1, -z.2) := rfl
theorem cx_sub : z - w = (z.1 - w.1, z.2 - w.2) := rfl
theorem cx_natCast : ((n : K × K)) = ((n : K), 0) := rfl
theorem cx_intCast : ((i : K × K)) = ((i : K), 0) := rfl
theorem cx_ofNat : (OfNat.ofNat n : K × K) = ((n : K), 0) := rfl
theorem cx_nsmul : n • z = ((n : K) * z.1, (n : K) * z.2) := rfl
theorem cx_zsmul : i • z = ((i : K) * z.1, (i : K) * z.2) := rfl
theorem cx_pow : z ^ n = cpow z n := rfl
end

/-- Unfold the pair operations and compare both parts. -/
local macro "cx_tac" : tactic => `(tactic| (
  simp only [cx_add, cx_mul, cx_neg, cx_sub, cx_natCast, cx_intCast, cx_ofNat, cx_nsmul, cx_zsmul] <;>
  apply Prod.ext <;> simp only <;>
  grind [Semiring.natCast_succ, Semiring.natCast_zero, Ring.intCast_neg, Ring.intCast_natCast]))

omit [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K] in
/-- The complex numbers over `K`: pairs with the complex product. -/
@[reducible] def cxRing : CommRing (K × K) where
  add_zero a := by cx_tac
  add_comm a b := by cx_tac
  add_assoc a b c := by cx_tac
  mul_assoc a b c := by cx_tac
  mul_one a := by cx_tac
  one_mul a := by cx_tac
  left_distrib a b c := by cx_tac
  right_distrib a b c := by cx_tac
  zero_mul a := by cx_tac
  mul_zero a := by cx_tac
  pow_zero a := by
    show cpow a 0 = 1
    simp only [cpow]; cx_tac
  pow_succ a n := by
    show cpow a (n + 1) = cpow a n * a
    simp only [cpow, cmul]; cx_tac
  ofNat_succ n := by cx_tac
  ofNat_eq_natCast n := rfl
  nsmul_eq_natCast_mul n a := by cx_tac
  neg_add_cancel a := by cx_tac
  sub_eq_add_neg a b := by cx_tac
  neg_zsmul i a := by cx_tac
  zsmul_natCast_eq_nsmul n a := by cx_tac
  intCast_ofNat n := by
    simp only [cx_intCast, cx_ofNat]
    rw [Ring.intCast_ofNat, Semiring.ofNat_eq_natCast]
  intCast_neg i := by cx_tac
  mul_comm a b := by cx_tac

omit [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K] in
/-- The exact Rust butterfly is the ring butterfly `FftDft.bf` of the complex numbers over `K`. -/
theorem exactBf_eq_bf (w a b : K × K) : exactBf w a b = @FftDft.bf (K × K) cxRing w a b := by
  obtain ⟨c, s⟩ := w
  rw [exactBf_eq]
  show (cadd a (cmul (c, s) b), csub a (cmul (c, s) b)) = (a + (c, s) * b, a - (c, s) * b)
  simp only [cadd, csub, cmul, cx_add, cx_sub, cx_mul]
  apply Prod.ext <;> apply Prod.ext <;> simp only <;> grind

omit [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K] in
theorem sq_cpow (z : K × K) (hz : sq z = 1) (j : Nat) : sq (cpow z j) = 1 := by
  induction j with
  | zero => unfold cpow sq; grind
  | succ j ih => simp only [cpow]; rw [sq_cmul, hz, ih]; grind

omit [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K] in
theorem cx_neg_one : (-1 : K × K) = ((-1 : K), 0) := by
  simp only [cx_neg, cx_ofNat]; apply Prod.ext <;> simp only <;> grind [Semiring.natCast_succ, Semiring.natCast_zero]

omit [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K] in
private theorem exact_fft_eq_dft (ω : K × K) (m : Nat)
    (hω : 0 < m → cpow ω (2 ^ (m - 1)) = ((-1 : K), 0)) (x : Arr (K × K)) (k : Nat) (hk : k < 2 ^ m) :
    fftNew exactBf (cpow ω) m (fun x j => x (FftDft.rev m j)) id x k =
      @FftDft.dft (K × K) cxRing ω (2 ^ m) x k := by
  have e : (exactBf : K × K → K × K → K × K → (K × K) × (K × K)) = @FftDft.bf (K × K) cxRing := by
    funext w a b; exact exactBf_eq_bf w a b
  have hω' : 0 < m → ω ^ 2 ^ (m - 1) = -1 := fun hm => by rw [cx_pow, hω hm, cx_neg_one]
  rw [e]
  exact @FftDft.fftNew_is_dft (K × K) cxRing ω m hω' x k hk

/-- **Against the DFT.** With `ω` of modulus one and `ω^(n/2) = −1` (for the reals, `ω = e^(−2πi/n)`), table
entries within `τ` of `ω^j`, and inputs of modulus at most `M0`: every output bin of the shipped forward transform
computed with rounded arithmetic is within `errB m` of `X[u] = Σ_{t<n} x[t]·ω^(t·u)`. -/
theorem fft_error_dft {fl : K → K} {u η r τ : K} (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η)
    (hr : 0 ≤ r) (hr2 : 2 ≤ r * r) (M0 : K) (ω : K × K) (m : Nat) (hω1 : sq ω = 1)
    (hω : 0 < m → cpow ω (2 ^ (m - 1)) = ((-1 : K), 0))
    (ct : Nat → K × K) (hc : ∀ j, j < 2 ^ m / 2 → Bnd (csub (ct j) (cpow ω j)) τ)
    (x : Arr (K × K)) (hx : ∀ t, t < 2 ^ m → Bnd (x t) M0) :
    ∀ k, k < 2 ^ m → Bnd (csub (fftNew (compBf fl) ct m (fun x j => x (FftDft.rev m j)) id x k)
      (@FftDft.dft (K × K) cxRing ω (2 ^ m) x k)) (errB u η r τ M0 m) := by
  intro k hk
  rw [← exact_fft_eq_dft ω m hω x k hk]
  exact fft_error hfl hu hη hr hr2 M0 (cpow ω) ct m (fun j _ => sq_cpow ω hω1 j) hc x hx k hk

/-- **Rounded inverse FFT against the normalized DFT.** Take the inverse-sign root `ω` and `c·2^m = 1`.
The two divisions in Rust's final loop each round once. The signal-dependent error is bounded per complex bin,
including the absolute rounding term even when the quotient is subnormal. -/
theorem ifft_error_dft {fl : K → K} {u η r τ : K} (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η)
    (hr : 0 ≤ r) (hr2 : 2 ≤ r * r) (hτ : 0 ≤ τ) (M0 L H : K) (hM0 : 0 ≤ M0) (hL : 0 ≤ L) (hH : 0 ≤ H)
    (m : Nat) (c : K) (hs : c * (2 : K) ^ m = 1)
    (h1 : (cA u r τ - 2) * (m : K) * L + cB u r τ ≤ 2 * L)
    (h2 : (cA u r τ - 2) * (m : K) * H + cC u η r ≤ 2 * H)
    (ω : K × K) (hω1 : sq ω = 1) (hω : 0 < m → cpow ω (2 ^ (m - 1)) = ((-1 : K), 0))
    (ct : Nat → K × K) (hc : ∀ j, j < 2 ^ m / 2 → Bnd (csub (ct j) (cpow ω j)) τ)
    (x : Arr (K × K)) (hx : ∀ t, t < 2 ^ m → Bnd (x t) M0) :
    ∀ k, k < 2 ^ m →
      let y := @FftDft.dft (K × K) cxRing ω (2 ^ m) x k
      Bnd (csub (fftNew (compBf fl) ct m (fun x j => x (FftDft.rev m j))
        (fun z j => (fl (c * (z j).1), fl (c * (z j).2))) x k) (c * y.1, c * y.2))
        ((1 + u) * ((m : K) * (L * M0 + H)) + u * M0 + r * η) := by
  intro k hk
  have h := run_error hfl hu hη hr hr2 M0 (cpow ω) ct m (fun j _ => sq_cpow ω hω1 j) hc
    (fun j => x (FftDft.rev m j)) (fun j _ => hx _ (FftDft.rev_lt m j)) k hk
  have he := bnd_mono h.1 (errB_le hu hη hr hτ hM0 hL hH m h1 h2 m (Nat.le_refl m))
  have hs' := inverse_scale_error hfl hu hη hr hr2 (two_pow_ge_one m) hs he h.2
  dsimp only
  rw [← exact_fft_eq_dft ω m hω x k hk]
  exact hs'

/-- The `ω` hypotheses of `fft_error_dft` hold, for example for `n = 2` over `Rat` with `ω = −1`. -/
example : sq (((-1 : Rat), (0 : Rat))) = 1 ∧ cpow ((-1 : Rat), (0 : Rat)) (2 ^ (1 - 1)) = ((-1 : Rat), 0) := by
  refine ⟨by unfold sq; grind, ?_⟩
  simp only [cpow, cmul]; apply Prod.ext <;> simp only <;> grind

/-! ## Forward followed by normalized inverse (#749) -/

/-- Two exact transforms with the same unit twiddles amplify a per-bin input
perturbation by at most the length. The normalized inverse cancels this factor. -/
theorem exact_stability (m : Nat) (wt : Nat → K × K)
    (hw : ∀ j, j < 2 ^ m / 2 → sq (wt j) = 1) (D : K) (x y : Arr (K × K))
    (hxy : ∀ t, t < 2 ^ m → Bnd (csub (x t) (y t)) D) :
    ∀ k, k < 2 ^ m → Bnd (csub
      (fftNew exactBf wt m (FftDft.bitrev m) id x k)
      (fftNew exactBf wt m (FftDft.bitrev m) id y k)) ((2 : K)^m * D) := by
  refine run_rel exactBf exactBf wt wt m (fun p a b => Bnd (csub a b) ((2 : K)^p * D))
    ?_ (FftDft.bitrev m x) (FftDft.bitrev m y) ?_ m (Nat.le_refl m)
  · intro p hp k hk a b z w ha hz
    have hm := bnd_cmul (bnd_one (hw _ (twiddle_index_lt m p k hp hk))) hz
    rw [Semiring.one_mul] at hm
    rw [show (2 : K)^(p+1) * D = 2^p * D + 2^p * D by rw [Semiring.pow_succ]; grind]
    constructor
    · refine bnd_congr (bnd_add ha hm) ?_
      unfold exactBf rustButterfly cadd csub cmul
      apply Prod.ext <;> simp only <;> grind
    · refine bnd_congr (bnd_sub ha hm) ?_
      unfold exactBf rustButterfly csub cmul
      apply Prod.ext <;> simp only <;> grind
  · intro j _
    rw [Semiring.pow_zero, Semiring.one_mul]
    exact hxy _ (FftDft.rev_lt m j)

omit [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K] in
private theorem cx_length (m : Nat) :
    @FftDft.nat (K × K) cxRing (2^m) = ((2 : K)^m, 0) := by
  have hn (n : Nat) : @FftDft.nat (K × K) cxRing n = ((n : K), 0) := by
    induction n with
    | zero =>
      show (0 : K × K) = (((0 : Nat) : K), 0)
      rw [cx_ofNat, Semiring.natCast_zero]
    | succ n ih =>
      show @FftDft.nat (K × K) cxRing n + 1 = (((n+1 : Nat) : K), 0)
      rw [ih, cx_add, cx_ofNat, Semiring.natCast_succ]
      apply Prod.ext <;> simp only <;> grind [Semiring.natCast_succ, Semiring.natCast_zero]
  have h2 : ((2 : Nat) : K) = 2 := by grind [Semiring.natCast_succ, Semiring.natCast_zero]
  rw [hn, Semiring.natCast_pow, h2]

omit [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K] in
private theorem exact_recovery (m : Nat) (c : K) (hs : c * (2 : K)^m = 1)
    (ω ω' : K × K) (hω : 0 < m → cpow ω (2 ^ (m - 1)) = ((-1 : K), 0))
    (hinv : cmul ω ω' = (1, 0)) (x : Arr (K × K)) (k : Nat) (hk : k < 2 ^ m) :
    let y := fftNew exactBf (cpow ω) m (FftDft.bitrev m) id x
    let z := fftNew exactBf (cpow ω') m (FftDft.bitrev m) id y k
    (c * z.1, c * z.2) = x k := by
  have hroot : 0 < m → ω ^ 2 ^ (m - 1) = -1 := fun hm => by rw [cx_pow, hω hm, cx_neg_one]
  have one : (1 : K × K) = ((1 : K), 0) := by cx_tac
  have hi : ω * ω' = 1 := by
    rw [cx_mul, one, ← hinv]
    unfold cmul
    apply Prod.ext <;> simp only <;> grind
  have hc : (c, (0 : K)) * @FftDft.nat (K × K) cxRing (2^m) = 1 := by
    rw [cx_length, cx_mul, one]
    apply Prod.ext <;> simp only <;> grind
  have h := @FftDft.fft_inverse (K × K) cxRing ω ω' (c, 0) m hroot hi hc x k hk
  have e : (exactBf : K × K → K × K → K × K → (K × K) × (K × K)) = @FftDft.bf (K × K) cxRing := by
    funext w a b; exact exactBf_eq_bf w a b
  dsimp only
  rw [e]
  let z := fftNew (@FftDft.bf (K × K) cxRing) (cpow ω') m (FftDft.bitrev m) id
    (fftNew (@FftDft.bf (K × K) cxRing) (cpow ω) m (FftDft.bitrev m) id x) k
  change (c, (0 : K)) * z = x k at h
  change (c * z.1, c * z.2) = x k
  rw [← h, cx_mul]
  apply Prod.ext <;> simp only <;> grind

private theorem recover_bnd {c N M : K} {y x : K × K}
    (hN : 1 ≤ N) (hs : c * N = 1) (he : (c * y.1, c * y.2) = x)
    (hx : Bnd x M) : Bnd y (N * M) := by
  refine bnd_congr (bnd_cmul (show Bnd (N, 0) N from ⟨by grind, by unfold sq; grind⟩) hx) ?_
  rw [← he]
  unfold cmul
  apply Prod.ext <;> simp only <;> grind

/-- **Rounded round trip.** The inverse receives the computed forward bins, whose magnitude is
at most `P = n·M + D` for forward error `D`. Exact inverse stages propagate at most `n·D` of
that error before normalization. The final division rounds once per component. -/
theorem round_trip_error {fl : K → K} {u η r τ : K} (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η)
    (hr : 0 ≤ r) (hr2 : 2 ≤ r * r) (hτ : 0 ≤ τ) (M L H : K) (hM : 0 ≤ M) (hL : 0 ≤ L) (hH : 0 ≤ H)
    (m : Nat) (c : K) (hs : c * (2 : K)^m = 1)
    (h1 : (cA u r τ - 2) * (m : K) * L + cB u r τ ≤ 2 * L)
    (h2 : (cA u r τ - 2) * (m : K) * H + cC u η r ≤ 2 * H)
    (ω ω' : K × K) (hw : sq ω = 1) (hw' : sq ω' = 1)
    (hω : 0 < m → cpow ω (2 ^ (m - 1)) = ((-1 : K), 0)) (hinv : cmul ω ω' = (1, 0))
    (ct ct' : Nat → K × K) (hc : ∀ j, j < 2 ^ m / 2 → Bnd (csub (ct j) (cpow ω j)) τ)
    (hc' : ∀ j, j < 2 ^ m / 2 → Bnd (csub (ct' j) (cpow ω' j)) τ)
    (x : Arr (K × K)) (hx : ∀ t, t < 2 ^ m → Bnd (x t) M) :
    ∀ k, k < 2 ^ m →
      let D := (2 : K)^m * ((m : K) * (L * M + H))
      let P := (2 : K)^m * M + D
      let y := fftNew (compBf fl) ct m (FftDft.bitrev m) id x
      Bnd (csub (fftNew (compBf fl) ct' m (FftDft.bitrev m)
        (fun z j => (fl (c * (z j).1), fl (c * (z j).2))) y k) (x k))
        ((1 + u) * ((m : K) * (L * P + H) + D) + u * M + r * η) := by
  intro k hk
  let D := (2 : K)^m * ((m : K) * (L * M + H))
  let P := (2 : K)^m * M + D
  let y := fftNew (compBf fl) ct m (FftDft.bitrev m) id x
  let Y := fftNew exactBf (cpow ω) m (FftDft.bitrev m) id x
  have hf (j : Nat) (hj : j < 2^m) : Bnd (csub (y j) (Y j)) D ∧ Bnd (y j) P := by
    have h := run_error hfl hu hη hr hr2 M (cpow ω) ct m (fun i _ => sq_cpow ω hw i) hc
      (FftDft.bitrev m x) (fun i _ => hx _ (FftDft.rev_lt m i)) j hj
    have hd := bnd_mono h.1 (errB_le hu hη hr hτ hM hL hH m h1 h2 m (Nat.le_refl m))
    refine ⟨hd, bnd_congr (bnd_add h.2 hd) ?_⟩
    change cadd (Y j) (csub (y j) (Y j)) = y j
    unfold cadd csub
    apply Prod.ext <;> simp only <;> grind
  have hP := (hf k hk).2.1
  have hi := fft_error_closed hfl hu hη hr hr2 hτ P L H hP hL hH (cpow ω') ct' m h1 h2
    (fun j _ => sq_cpow ω' hw' j) hc' y (fun j hj => (hf j hj).2) k hk
  have hp := exact_stability m (cpow ω') (fun j _ => sq_cpow ω' hw' j) D y Y
    (fun j hj => (hf j hj).1) k hk
  let z := fftNew (compBf fl) ct' m (FftDft.bitrev m) id y k
  let Z := fftNew exactBf (cpow ω') m (FftDft.bitrev m) id Y k
  have he : Bnd (csub z Z) ((2 : K)^m * ((m : K) * (L * P + H) + D)) := by
    rw [Semiring.left_distrib]
    refine bnd_congr (bnd_add hi hp) ?_
    let t := fftNew exactBf (cpow ω') m (FftDft.bitrev m) id y k
    change cadd (csub z t) (csub t Z) = csub z Z
    unfold cadd csub
    apply Prod.ext <;> simp only <;> grind
  have hrec : (c * Z.1, c * Z.2) = x k := exact_recovery m c hs ω ω' hω hinv x k hk
  have hZ := recover_bnd (two_pow_ge_one m) hs hrec (hx k hk)
  have h := inverse_scale_error hfl hu hη hr hr2 (two_pow_ge_one m) hs he hZ
  rw [hrec] at h
  exact h

end Dft

end Morlet.FftError
