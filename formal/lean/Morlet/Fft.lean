import Std

/-! FFT loop order and twiddle table (#737).

`crates/morlet-core/src/envelope.rs::fft` used to run each radix-2 stage with the twiddle index `k` outside and
the block index `i` inside, computing the twiddle with `sin_cos` per `k`. It now runs the block loop outside and
reads the twiddle from a table entry `k * step`. This file proves that the new stage computes the same array as
the old one:

* `stage_eq`: for **any** element type and **any** butterfly function, the two loop orders produce the same
  array, provided the table entry equals the old twiddle. Nothing is assumed about the arithmetic, so the result
  covers IEEE-754 doubles (including rounding, signed zeros and NaNs) exactly as Rust evaluates them.
* `fft_eq`: the whole transform (shared bit reversal, all stages, shared scaling) is equal under the same
  per-stage condition.
* `table_index_lt`, `table_step_mul`: the table index is in range and matches the old stage geometry.
* `table_angle_eq`, `table_entry_eq`: the table angle equals the old angle for every size up to 2^17, given two
  floating-point facts about scaling by powers of two on that bounded domain (`ScalesExactly`). They are
  hypotheses in this file; `Morlet/Binary64.lean` proves them in a binary64 model (`table_entry_eq_binary64`),
  and the Rust test `twiddle_angles_match_for_every_size` checks the resulting angle identity bit for bit on
  exactly that domain. `sin_cos` is then applied to identical inputs.

The model indexes the work array by natural numbers (the Rust slices have length n; every position used is below
n) and writes block starts as `i * len` for `i < n / len`, which is what `(0..n).step_by(len)` enumerates. -/
namespace Morlet.Fft

/-! ## Generic folds over commuting actions -/

section Folds
variable {σ : Type}

theorem fold_id (L : List Nat) (x : σ) : L.foldl (fun x _ => x) x = x := by
  induction L generalizing x with
  | nil => rfl
  | cons _ L ih => exact ih x

theorem fold_congr (L : List Nat) (f g : Nat → σ → σ) (h : ∀ j ∈ L, ∀ x, f j x = g j x) (x : σ) :
    L.foldl (fun x j => f j x) x = L.foldl (fun x j => g j x) x := by
  induction L generalizing x with
  | nil => rfl
  | cons j L ih =>
    simp only [List.foldl]
    rw [h j (by simp) x]
    exact ih (fun j hj => h j (by simp [hj])) (g j x)

/-- An action that commutes with every step of a fold commutes with the fold. -/
theorem fold_pass (h : σ → σ) (f : Nat → σ → σ) (L : List Nat)
    (hc : ∀ j ∈ L, ∀ x, h (f j x) = f j (h x)) (x : σ) :
    L.foldl (fun x j => f j x) (h x) = h (L.foldl (fun x j => f j x) x) := by
  induction L generalizing x with
  | nil => rfl
  | cons j L ih =>
    simp only [List.foldl]
    rw [← hc j (by simp) x]
    exact ih (fun j' hj' => hc j' (by simp [hj'])) (f j x)

/-- Two folds whose steps pairwise commute can be applied in either order. -/
theorem fold_comm (f g : Nat → σ → σ) (A B : List Nat)
    (hc : ∀ a ∈ A, ∀ b ∈ B, ∀ x, f a (g b x) = g b (f a x)) (x : σ) :
    A.foldl (fun x a => f a x) (B.foldl (fun x b => g b x) x) =
      B.foldl (fun x b => g b x) (A.foldl (fun x a => f a x) x) := by
  induction A generalizing x with
  | nil => rfl
  | cons a A ih =>
    simp only [List.foldl]
    rw [← fold_pass (f a) g B (fun b hb y => hc a (by simp) b hb y) x]
    exact ih (fun a' ha' b hb y => hc a' (by simp [ha']) b hb y) (f a x)

/-- Moving block `i`'s steps in front of the other blocks' steps, with the order within each block kept. -/
theorem interchange_head (g : Nat → Nat → σ → σ) (i : Nat) (I K : List Nat)
    (hc : ∀ i' ∈ I, ∀ k ∈ K, ∀ k' ∈ K, ∀ x, g i' k (g i k' x) = g i k' (g i' k x)) (x : σ) :
    K.foldl (fun x k => I.foldl (fun x i' => g i' k x) (g i k x)) x =
      K.foldl (fun x k => I.foldl (fun x i' => g i' k x) x) (K.foldl (fun x k => g i k x) x) := by
  induction K generalizing x with
  | nil => rfl
  | cons k K ih =>
    simp only [List.foldl]
    rw [fold_comm (fun i' y => g i' k y) (fun k' y => g i k' y) I K
      (fun i' hi' k' hk' y => hc i' hi' k (by simp) k' (by simp [hk']) y) (g i k x)]
    exact ih (fun i' hi' a ha b hb y => hc i' hi' a (by simp [ha]) b (by simp [hb]) y)
      (I.foldl (fun x i' => g i' k x) (g i k x))

/-- Loop interchange: if steps of different blocks commute, running the index loop outside (old) or the block
loop outside (new) gives the same state. Steps of one block are never reordered, so they need not commute. -/
theorem interchange (g : Nat → Nat → σ → σ) (I K : List Nat) (hI : I.Nodup)
    (hc : ∀ i ∈ I, ∀ i' ∈ I, i ≠ i' → ∀ k ∈ K, ∀ k' ∈ K, ∀ x, g i k (g i' k' x) = g i' k' (g i k x))
    (x : σ) :
    K.foldl (fun x k => I.foldl (fun x i => g i k x) x) x =
      I.foldl (fun x i => K.foldl (fun x k => g i k x) x) x := by
  induction I generalizing x with
  | nil => exact fold_id K x
  | cons i I ih =>
    have hnodup := List.nodup_cons.mp hI
    simp only [List.foldl]
    rw [interchange_head g i I K
      (fun i' hi' k hk k' hk' y => hc i' (by simp [hi']) i (by simp)
        (fun he => hnodup.1 (he ▸ hi')) k hk k' hk' y) x]
    exact (ih hnodup.2 (fun a ha b hb hab k hk k' hk' y =>
      hc a (by simp [ha]) b (by simp [hb]) hab k hk k' hk' y) (K.foldl (fun x k => g i k x) x))
end Folds

/-! ## Butterflies on an array -/

/-- The work array by position. -/
abbrev Arr (α : Type) := Nat → α

/-- One butterfly on positions `a < b`: both results are computed from the old values, then both are written.
In Rust, `tr`/`ti` read `re[b]`/`im[b]` before any write, and `re[b] = re[a] - tr` reads `re[a]` before
`re[a] += tr`, so the element `(re, im)` at each position follows exactly this rule. -/
def butterfly {α τ : Type} (bf : τ → α → α → α × α) (w : τ) (a b : Nat) (x : Arr α) : Arr α :=
  fun j => if j = a then (bf w (x a) (x b)).1 else if j = b then (bf w (x a) (x b)).2 else x j

/-- The Rust butterfly over any arithmetic (`add`, `sub`, `mul` are whatever the machine does). -/
def rustButterfly {F : Type} (add sub mul : F → F → F) (w : F × F) (xa xb : F × F) : (F × F) × (F × F) :=
  let (c, s) := w
  let tr := sub (mul xb.1 c) (mul xb.2 s)
  let ti := add (mul xb.1 s) (mul xb.2 c)
  ((add xa.1 tr, add xa.2 ti), (sub xa.1 tr, sub xa.2 ti))

/-- Butterflies on disjoint position pairs commute, whatever the butterfly computes. -/
theorem butterfly_comm {α τ : Type} (bf : τ → α → α → α × α) (w w' : τ) (a b a' b' : Nat)
    (h1 : a ≠ a') (h2 : a ≠ b') (h3 : b ≠ a') (h4 : b ≠ b') (x : Arr α) :
    butterfly bf w a b (butterfly bf w' a' b' x) = butterfly bf w' a' b' (butterfly bf w a b x) := by
  funext j
  simp only [butterfly, if_neg h1, if_neg h2, if_neg h3, if_neg h4, if_neg (Ne.symm h1),
    if_neg (Ne.symm h2), if_neg (Ne.symm h3), if_neg (Ne.symm h4)]
  by_cases ja : j = a
  · subst ja
    simp [h1, h2]
  · by_cases jb : j = b
    · subst jb
      simp [ja, h3, h4]
    · by_cases ja' : j = a'
      · subst ja'
        simp [ja, jb]
      · by_cases jb' : j = b'
        · subst jb'
          simp [ja, jb, ja']
        · simp [ja, jb, ja', jb']

/-- Positions of butterfly `k` in block `i` of a stage with half-length `half` (`len = 2 * half`). -/
def lo (half i k : Nat) : Nat := i * (2 * half) + k
def hi (half i k : Nat) : Nat := i * (2 * half) + k + half

theorem blocks_disjoint (half i i' k k' : Nat) (hii : i < i') (hk : k < half) :
    lo half i k ≠ lo half i' k' ∧ lo half i k ≠ hi half i' k' ∧
      hi half i k ≠ lo half i' k' ∧ hi half i k ≠ hi half i' k' := by
  have hmul : (i + 1) * (2 * half) ≤ i' * (2 * half) := Nat.mul_le_mul_right _ hii
  rw [Nat.succ_mul] at hmul
  simp only [lo, hi]
  omega

/-- One stage as Rust ran it before #737: twiddle index outside, blocks inside. -/
def stageOld {α τ : Type} (bf : τ → α → α → α × α) (tw : Nat → τ) (half blocks : Nat) (x : Arr α) : Arr α :=
  (List.range half).foldl
    (fun x k => (List.range blocks).foldl (fun x i => butterfly bf (tw k) (lo half i k) (hi half i k) x) x) x

/-- One stage as Rust runs it now: blocks outside, twiddle from table entry `k * step`. -/
def stageNew {α τ : Type} (bf : τ → α → α → α × α) (table : Nat → τ) (step half blocks : Nat) (x : Arr α) :
    Arr α :=
  (List.range blocks).foldl
    (fun x i => (List.range half).foldl
      (fun x k => butterfly bf (table (k * step)) (lo half i k) (hi half i k) x) x) x

/-- **The reordered stage computes the same array as the old one**, for any element type and butterfly. -/
theorem stage_eq {α τ : Type} (bf : τ → α → α → α × α) (tw table : Nat → τ) (step half blocks : Nat)
    (ht : ∀ k, k < half → table (k * step) = tw k) (x : Arr α) :
    stageNew bf table step half blocks x = stageOld bf tw half blocks x := by
  unfold stageNew stageOld
  have hinner : ∀ i ∈ List.range blocks, ∀ y : Arr α,
      (List.range half).foldl (fun x k => butterfly bf (table (k * step)) (lo half i k) (hi half i k) x) y =
        (List.range half).foldl (fun x k => butterfly bf (tw k) (lo half i k) (hi half i k) x) y := by
    intro i _ y
    exact fold_congr (List.range half) _ _
      (fun k hk z => by rw [ht k (List.mem_range.mp hk)]) y
  rw [fold_congr (List.range blocks) _ _ hinner x]
  refine (interchange (fun i k x => butterfly bf (tw k) (lo half i k) (hi half i k) x)
    (List.range blocks) (List.range half) List.nodup_range ?_ x).symm
  intro i _ i' _ hne k hk k' hk' y
  have hk := List.mem_range.mp hk
  have hk' := List.mem_range.mp hk'
  rcases Nat.lt_or_gt_of_ne hne with hlt | hgt
  · obtain ⟨d1, d2, d3, d4⟩ := blocks_disjoint half i i' k k' hlt hk
    exact butterfly_comm bf (tw k) (tw k') _ _ _ _ d1 d2 d3 d4 y
  · obtain ⟨d1, d2, d3, d4⟩ := blocks_disjoint half i' i k' k hgt hk'
    exact butterfly_comm bf (tw k) (tw k') _ _ _ _ (Ne.symm d1) (Ne.symm d3) (Ne.symm d2) (Ne.symm d4) y

/-- The whole transform: a shared bit reversal, stages `p = 0 … m-1` (`half = 2^p`, `len = 2^(p+1)`,
`blocks = 2^(m-p-1)`, so `n = 2^m`), and a shared final step (the inverse's `1/n` scaling, or nothing). -/
def fftOld {α τ : Type} (bf : τ → α → α → α × α) (tw : Nat → Nat → τ) (m : Nat)
    (pre post : Arr α → Arr α) (x : Arr α) : Arr α :=
  post ((List.range m).foldl (fun x p => stageOld bf (tw p) (2 ^ p) (2 ^ (m - p - 1)) x) (pre x))

def fftNew {α τ : Type} (bf : τ → α → α → α × α) (table : Nat → τ) (m : Nat)
    (pre post : Arr α → Arr α) (x : Arr α) : Arr α :=
  post ((List.range m).foldl
    (fun x p => stageNew bf table (2 ^ (m - p - 1)) (2 ^ p) (2 ^ (m - p - 1)) x) (pre x))

/-- **The new transform equals the old one** whenever each table entry the new code reads equals the twiddle
the old code computed at that stage. -/
theorem fft_eq {α τ : Type} (bf : τ → α → α → α × α) (tw : Nat → Nat → τ) (table : Nat → τ) (m : Nat)
    (pre post : Arr α → Arr α)
    (ht : ∀ p, p < m → ∀ k, k < 2 ^ p → table (k * 2 ^ (m - p - 1)) = tw p k) (x : Arr α) :
    fftNew bf table m pre post x = fftOld bf tw m pre post x := by
  unfold fftNew fftOld
  congr 1
  exact fold_congr (List.range m) _ _
    (fun p hp y => stage_eq bf (tw p) table _ _ _ (ht p (List.mem_range.mp hp)) y) (pre x)

/-! ## The twiddle table -/

/-- The table index `k * step` read at a stage is below the table length `n / 2 = half * step`. -/
theorem table_index_lt (k half step : Nat) (hk : k < half) (hs : 0 < step) : k * step < half * step :=
  Nat.mul_lt_mul_of_pos_right hk hs

/-- The stride of stage `p` is `n / len`: `2^(m-p-1) * 2^(p+1) = 2^m`. -/
theorem table_step_mul (m p : Nat) (hp : p < m) : 2 ^ (m - p - 1) * 2 ^ (p + 1) = 2 ^ m := by
  rw [← Nat.pow_add]
  congr 1
  omega

/-- The two floating-point facts the angle argument uses, for the constant `c = sign * 2.0 * PI`, **only on the
domain the FFT uses** (`k < 2^16`, `e ≤ 16`, `m ≤ 2^17`, from sizes up to `spectrum::MAX_SEGMENT = 2^17`):
multiplying `c` by `k * 2^e` is the product by `k` scaled by `2^e`, and dividing a value scaled by `2^e` by
`m * 2^e` is dividing the unscaled value by `m`. In IEEE-754 binary64 both hold there: every integer converts
exactly, and no product or quotient overflows or becomes subnormal (`|c·k·2^e| < 2^36`, nonzero results are at
least `|c|/2^17`). This file does not prove them from a binary64 model; the Rust test
`twiddle_angles_match_for_every_size` checks the resulting angle identity bit for bit on exactly this domain. -/
structure ScalesExactly {F : Type} (mul div : F → F → F) (ofNat : Nat → F) (scale : F → Nat → F) (c : F) :
    Prop where
  mul_pow2 : ∀ k e, k < 2 ^ 16 → e ≤ 16 → mul c (ofNat (k * 2 ^ e)) = scale (mul c (ofNat k)) e
  div_pow2 : ∀ k m e, k < 2 ^ 16 → m ≤ 2 ^ 17 → e ≤ 16 →
    div (scale (mul c (ofNat k)) e) (ofNat (m * 2 ^ e)) = div (mul c (ofNat k)) (ofNat m)

/-- The angle of table entry `j = k * 2^e` over `n = len * 2^e` is the old angle of `k` over `len`, written as
Rust evaluates `sign * 2.0 * PI * j as f64 / n as f64`. -/
theorem table_angle_eq {F : Type} (mul div : F → F → F) (ofNat : Nat → F) (scale : F → Nat → F) (c : F)
    (h : ScalesExactly mul div ofNat scale c) (k len e : Nat)
    (hk : k < 2 ^ 16) (hlen : len ≤ 2 ^ 17) (he : e ≤ 16) :
    div (mul c (ofNat (k * 2 ^ e))) (ofNat (len * 2 ^ e)) = div (mul c (ofNat k)) (ofNat len) := by
  rw [h.mul_pow2 k e hk he, h.div_pow2 k len e hk hlen he]

/-- Composition: for every transform size `2^m ≤ 2^17`, stage `p` and butterfly index `k < 2^p`, the table entry
the new stage reads (same angle expression, same `sin_cos`) equals the old twiddle, so `fft_eq` applies. -/
theorem table_entry_eq {F : Type} (mul div : F → F → F) (ofNat : Nat → F) (scale : F → Nat → F) (c : F)
    (sinCos : F → F × F) (h : ScalesExactly mul div ofNat scale c) (m p k : Nat)
    (hm : m ≤ 17) (hp : p < m) (hk : k < 2 ^ p) :
    sinCos (div (mul c (ofNat (k * 2 ^ (m - p - 1)))) (ofNat (2 ^ m))) =
      sinCos (div (mul c (ofNat k)) (ofNat (2 ^ (p + 1)))) := by
  have hk16 : k < 2 ^ 16 := Nat.lt_of_lt_of_le hk (Nat.pow_le_pow_right (by decide) (by omega))
  have hlen : 2 ^ (p + 1) ≤ 2 ^ 17 := Nat.pow_le_pow_right (by decide) (by omega)
  rw [← table_step_mul m p hp, Nat.mul_comm (2 ^ (m - p - 1)) (2 ^ (p + 1)),
    table_angle_eq mul div ofNat scale c h k (2 ^ (p + 1)) (m - p - 1) hk16 hlen (by omega)]

end Morlet.Fft
