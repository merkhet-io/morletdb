import Morlet.Fft

/-! # The radix-2 FFT computes the discrete Fourier transform (issue #741)

`Morlet.Fft.fft_eq` proves that the reordered FFT of #737 equals the previous loop order for any butterfly,
**provided** each table entry the new order reads equals the twiddle the old order computed. For Rust's floating-point
angles that premise is `Fft.ScalesExactly`, proved in the binary64 model of `Morlet.Binary64` and checked by the Rust
test `twiddle_angles_match_for_every_size`. Here the twiddles are exact powers `ω^j`, so the premise holds by
definition (`fft_is_dft` uses `fft_eq` with `rfl`). This file proves what both orders compute, over exact
arithmetic: with the bit-reversal permutation first, butterflies
`(a, b) ↦ (a + w·b, a − w·b)` and stage `p` twiddles `ω^(k·2^(m−p−1))`, the transform of length `n = 2^m` is the
DFT `X[u] = Σ_{t<n} x[t]·ω^(t·u)` (`fft_is_dft`, and `fftNew_is_dft` for the shipped loop order), and the
transform with `ω'` (`ω·ω' = 1`) followed by scaling with `c` (`c·n = 1`) inverts it (`fft_inverse`).

**Algebra.** Any commutative ring (`Lean.Grind.CommRing`, in Lean core) with an element `ω` such that
`ω^(n/2) = −1`. For complex numbers this is `ω = e^(∓2πi/n)`, Rust's forward and inverse directions; the same
theorem holds in finite fields. `n` is written as `nat n = 1 + … + 1`.

**Correspondence to Rust.** Rust's butterfly on `(re, im)` pairs (`Fft.rustButterfly`) is this butterfly for
complex numbers written as pairs, and its twiddle for stage `p`, `sin_cos(sign·2π·k/len)`, is `ω^(k·n/len)`.
Exact arithmetic is assumed: this is **not** a floating-point error bound. Rust performs the permutation with
an in-place swap loop, which is not modelled; here it is the function `bitrev`. -/
namespace Morlet.FftDft
open Lean.Grind Morlet.Fft

variable {α : Type} [CommRing α]

/-! ## Powers and finite sums -/

theorem pow_add (w : α) (a b : Nat) : w ^ (a + b) = w ^ a * w ^ b := by
  induction b with
  | zero => rw [Nat.add_zero, Semiring.pow_zero]; grind
  | succ b ih => rw [← Nat.add_assoc, Semiring.pow_succ, Semiring.pow_succ, ih]; grind

theorem pow_mul (w : α) (a b : Nat) : w ^ (a * b) = (w ^ a) ^ b := by
  induction b with
  | zero => rw [Nat.mul_zero, Semiring.pow_zero, Semiring.pow_zero]
  | succ b ih => rw [Nat.mul_succ, pow_add, ih, Semiring.pow_succ]

theorem one_pow (b : Nat) : (1 : α) ^ b = 1 := by
  induction b with
  | zero => rw [Semiring.pow_zero]
  | succ b ih => rw [Semiring.pow_succ, ih]; grind

theorem mul_pow (a b : α) (k : Nat) : (a * b) ^ k = a ^ k * b ^ k := by
  induction k with
  | zero => rw [Semiring.pow_zero, Semiring.pow_zero, Semiring.pow_zero]; grind
  | succ k ih => rw [Semiring.pow_succ, Semiring.pow_succ, Semiring.pow_succ, ih]; grind

theorem neg_one_sq : (-1 : α) * (-1) = 1 := by grind

/-- `Σ_{t<n} f t`. -/
def sum : Nat → (Nat → α) → α
  | 0, _ => 0
  | n + 1, f => sum n f + f n

/-- `n` in the ring, as `1 + … + 1`. -/
def nat (n : Nat) : α := sum n (fun _ => 1)

theorem sum_congr (n : Nat) (f g : Nat → α) (h : ∀ t, t < n → f t = g t) : sum n f = sum n g := by
  induction n with
  | zero => rfl
  | succ n ih => simp only [sum]; rw [ih (fun t ht => h t (by omega)), h n (by omega)]

theorem sum_add (n : Nat) (f g : Nat → α) : sum n (fun t => f t + g t) = sum n f + sum n g := by
  induction n with
  | zero => simp only [sum]; grind
  | succ n ih => simp only [sum]; rw [ih]; grind

theorem mul_sum (c : α) (n : Nat) (f : Nat → α) : c * sum n f = sum n (fun t => c * f t) := by
  induction n with
  | zero => simp only [sum]; grind
  | succ n ih => simp only [sum]; rw [← ih]; grind

theorem sum_zero (n : Nat) : sum n (fun _ => (0 : α)) = 0 := by
  induction n with
  | zero => rfl
  | succ n ih => simp only [sum]; rw [ih]; grind

/-- Splitting the range `a + b` into `[0, a)` and `[a, a + b)`. -/
theorem sum_split (a b : Nat) (f : Nat → α) : sum (a + b) f = sum a f + sum b (fun t => f (a + t)) := by
  induction b with
  | zero => simp only [sum, Nat.add_zero]; grind
  | succ b ih => rw [← Nat.add_assoc]; simp only [sum]; rw [ih]; grind

/-- Splitting `[0, 2h)` into even and odd indices. -/
theorem sum_even_odd (h : Nat) (f : Nat → α) :
    sum (2 * h) f = sum h (fun t => f (2 * t)) + sum h (fun t => f (2 * t + 1)) := by
  induction h with
  | zero => simp only [sum]; grind
  | succ h ih =>
    rw [show 2 * (h + 1) = 2 * h + 1 + 1 by omega]
    simp only [sum]; rw [ih]; grind

theorem sum_comm (n k : Nat) (f : Nat → Nat → α) :
    sum n (fun u => sum k (fun t => f u t)) = sum k (fun t => sum n (fun u => f u t)) := by
  induction n with
  | zero => simp only [sum]; rw [sum_zero]
  | succ n ih => simp only [sum]; rw [ih, ← sum_add]

/-- A sum with a single nonzero term. -/
theorem sum_single (n s : Nat) (hs : s < n) (f : Nat → α) (h : ∀ t, t < n → t ≠ s → f t = 0) : sum n f = f s := by
  induction n with
  | zero => omega
  | succ n ih =>
    simp only [sum]
    by_cases hsn : s = n
    · subst hsn
      rw [sum_congr s f (fun _ => 0) (fun t ht => h t (by omega) (by omega)), sum_zero]; grind
    · rw [ih (by omega) (fun t ht hts => h t (by omega) hts), h n (by omega) (Ne.symm hsn)]; grind

/-! ## Bit reversal -/

/-- The low `q` bits of `t` in reverse order. -/
def rev : Nat → Nat → Nat
  | 0, _ => 0
  | q + 1, t => t % 2 * 2 ^ q + rev q (t / 2)

theorem rev_lt (q t : Nat) : rev q t < 2 ^ q := by
  induction q generalizing t with
  | zero => simp [rev]
  | succ q ih =>
    have := ih (t / 2)
    have : t % 2 = 0 ∨ t % 2 = 1 := by omega
    simp only [rev, Nat.pow_succ]
    rcases this with h | h <;> rw [h] <;> omega

theorem rev_even (q t : Nat) : rev (q + 1) (2 * t) = rev q t := by
  simp [rev, Nat.mul_mod_right, Nat.mul_div_cancel_left t (by decide : 0 < 2)]

theorem rev_odd (q t : Nat) : rev (q + 1) (2 * t + 1) = 2 ^ q + rev q t := by
  simp only [rev]
  rw [show (2 * t + 1) % 2 = 1 by omega, show (2 * t + 1) / 2 = t by omega, Nat.one_mul]

/-- Peeling the top bit instead of the bottom one. -/
theorem rev_top (q t : Nat) : rev (q + 1) t = 2 * rev q (t % 2 ^ q) + t / 2 ^ q % 2 := by
  induction q generalizing t with
  | zero => simp [rev]
  | succ q ih =>
    have e1 : t % 2 ^ (q + 1) % 2 = t % 2 := by
      rw [Nat.pow_succ, Nat.mod_mul_left_mod]
    have e2 : t % 2 ^ (q + 1) / 2 = t / 2 % 2 ^ q := by
      rw [Nat.pow_succ, Nat.mul_comm, Nat.mod_mul_right_div_self]
    have e3 : t / 2 / 2 ^ q = t / 2 ^ (q + 1) := by
      rw [Nat.div_div_eq_div_mul, Nat.pow_succ, Nat.mul_comm]
    conv => lhs; rw [rev, ih (t / 2)]
    conv => rhs; rw [rev, e1, e2]
    rw [e3, Nat.pow_succ]
    have : t % 2 = 0 ∨ t % 2 = 1 := by omega
    rcases this with h | h <;> rw [h] <;> omega

theorem rev_rev (q t : Nat) (ht : t < 2 ^ q) : rev q (rev q t) = t := by
  induction q generalizing t with
  | zero => simp [rev]; omega
  | succ q ih =>
    have hr := rev_lt q (t / 2)
    have hb : t % 2 = 0 ∨ t % 2 = 1 := by omega
    have hpos : 0 < 2 ^ q := Nat.pow_pos (by decide)
    have hmod : (t % 2 * 2 ^ q + rev q (t / 2)) % 2 ^ q = rev q (t / 2) := by
      rcases hb with h | h <;> rw [h] <;> simp [Nat.mod_eq_of_lt hr]
    have hdiv : (t % 2 * 2 ^ q + rev q (t / 2)) / 2 ^ q = t % 2 := by
      rw [Nat.add_comm, Nat.add_mul_div_right _ _ hpos, Nat.div_eq_of_lt hr, Nat.zero_add]
    rw [rev_top, show rev (q + 1) t = t % 2 * 2 ^ q + rev q (t / 2) from rfl, hmod, hdiv,
      ih (t / 2) (by rw [Nat.pow_succ] at ht; omega)]
    omega

/-! ## A fold of steps with disjoint supports -/

/-- Steps that each change only their own positions, read only those, and have pairwise disjoint supports: after
the fold, every position holds what its own step computes from the initial array. -/
theorem fold_local {β : Type} (L : List Nat) (hnd : L.Nodup) (f : Nat → Arr β → Arr β) (S : Nat → Nat → Prop)
    (hout : ∀ s ∈ L, ∀ x j, ¬ S s j → f s x j = x j)
    (hloc : ∀ s ∈ L, ∀ x y, (∀ j, S s j → x j = y j) → ∀ j, S s j → f s x j = f s y j)
    (hdisj : ∀ s ∈ L, ∀ s' ∈ L, s ≠ s' → ∀ j, S s j → ¬ S s' j) (x : Arr β) :
    (∀ s ∈ L, ∀ j, S s j → L.foldl (fun x s => f s x) x j = f s x j) ∧
      (∀ j, (∀ s ∈ L, ¬ S s j) → L.foldl (fun x s => f s x) x j = x j) := by
  induction L generalizing x with
  | nil => exact ⟨fun s hs => absurd hs List.not_mem_nil, fun _ _ => rfl⟩
  | cons s0 L ih =>
    have hnd' := List.nodup_cons.mp hnd
    have ih' := ih hnd'.2 (fun s hs => hout s (List.mem_cons_of_mem _ hs))
      (fun s hs => hloc s (List.mem_cons_of_mem _ hs))
      (fun s hs s' hs' => hdisj s (List.mem_cons_of_mem _ hs) s' (List.mem_cons_of_mem _ hs')) (f s0 x)
    simp only [List.foldl_cons]
    refine ⟨fun s hs j hj => ?_, fun j hj => ?_⟩
    · rcases List.mem_cons.mp hs with rfl | hs
      · refine ih'.2 j (fun s' hs' hjs' => ?_)
        exact hdisj s (List.mem_cons_self) s' (List.mem_cons_of_mem _ hs')
          (fun h => hnd'.1 (h ▸ hs')) j hj hjs'
      · rw [ih'.1 s hs j hj]
        refine hloc s (List.mem_cons_of_mem _ hs) _ _ (fun j' hj' => ?_) j hj
        exact hout s0 List.mem_cons_self x j'
          (fun h0 => hdisj s0 List.mem_cons_self s (List.mem_cons_of_mem _ hs)
            (fun h => hnd'.1 (h ▸ hs)) j' h0 hj')
    · rw [ih'.2 j (fun s hs => hj s (List.mem_cons_of_mem _ hs))]
      exact hout s0 List.mem_cons_self x j (hj s0 List.mem_cons_self)

/-! ## One stage with the exact butterfly -/

/-- The butterfly over a ring: `(a, b) ↦ (a + w·b, a − w·b)`. -/
def bf (w a b : α) : α × α := (a + w * b, a - w * b)

/-- The butterflies of one block, in the shipped (#737) order. -/
def blockNew (table : Nat → α) (step half i : Nat) (x : Arr α) : Arr α :=
  (List.range half).foldl (fun x k => butterfly bf (table (k * step)) (lo half i k) (hi half i k) x) x

theorem blockNew_spec (table : Nat → α) (step half i : Nat) (x : Arr α) :
    (∀ k, k < half → blockNew table step half i x (lo half i k) =
        x (lo half i k) + table (k * step) * x (hi half i k)) ∧
    (∀ k, k < half → blockNew table step half i x (hi half i k) =
        x (lo half i k) - table (k * step) * x (hi half i k)) ∧
    (∀ j, (j < i * (2 * half) ∨ (i + 1) * (2 * half) ≤ j) → blockNew table step half i x j = x j) := by
  have hsucc : (i + 1) * (2 * half) = i * (2 * half) + 2 * half := Nat.succ_mul _ _
  have F := fold_local (List.range half) List.nodup_range
    (fun k x => butterfly bf (table (k * step)) (lo half i k) (hi half i k) x)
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
  · have hlh : lo half i k ≠ hi half i k := by simp only [lo, hi]; omega
    rw [blockNew, F.1 k (List.mem_range.mpr hk) _ (Or.inl rfl)]
    simp [butterfly, bf]
  · have hlh : hi half i k ≠ lo half i k := by simp only [lo, hi]; omega
    rw [blockNew, F.1 k (List.mem_range.mpr hk) _ (Or.inr rfl)]
    simp [butterfly, bf, hlh]
  · rw [blockNew, F.2 j (fun k hk h => by
      have := List.mem_range.mp hk; simp only [lo, hi] at h; omega)]

/-- One whole stage, in the shipped order: each pair `(lo, hi)` gets its butterfly from the stage's input. -/
theorem stageNew_spec (table : Nat → α) (step half blocks : Nat) (x : Arr α) (i k : Nat) (hi' : i < blocks)
    (hk : k < half) :
    stageNew bf table step half blocks x (lo half i k) = x (lo half i k) + table (k * step) * x (hi half i k) ∧
      stageNew bf table step half blocks x (hi half i k) =
        x (lo half i k) - table (k * step) * x (hi half i k) := by
  have hblk : ∀ i j, i * (2 * half) ≤ j ∧ j < (i + 1) * (2 * half) → j = lo half i (j - i * (2 * half)) ∨
      (j - i * (2 * half) ≥ half ∧ j = hi half i (j - i * (2 * half) - half)) := by
    intro i j hj
    have hsucc : (i + 1) * (2 * half) = i * (2 * half) + 2 * half := Nat.succ_mul _ _
    simp only [lo, hi]; omega
  have F := fold_local (List.range blocks) List.nodup_range (fun i x => blockNew table step half i x)
    (fun i j => i * (2 * half) ≤ j ∧ j < (i + 1) * (2 * half))
    (fun i _ x j hj => (blockNew_spec table step half i x).2.2 j (by omega))
    (fun i _ x y hxy j hj => by
      have hsucc : (i + 1) * (2 * half) = i * (2 * half) + 2 * half := Nat.succ_mul _ _
      rcases hblk i j hj with h | ⟨hge, h⟩
      · rw [h]
        have hk : j - i * (2 * half) < half ∨ j - i * (2 * half) ≥ half := by omega
        rcases hk with hk | hk
        · rw [(blockNew_spec table step half i x).1 _ hk, (blockNew_spec table step half i y).1 _ hk,
            hxy _ (by simp only [lo]; omega), hxy _ (by simp only [hi]; omega)]
        · -- `j` is also `hi` of `j - i*2h - half`
          have h2 : lo half i (j - i * (2 * half)) = hi half i (j - i * (2 * half) - half) := by
            simp only [lo, hi]; omega
          rw [h2, (blockNew_spec table step half i x).2.1 _ (by omega),
            (blockNew_spec table step half i y).2.1 _ (by omega),
            hxy _ (by simp only [lo]; omega), hxy _ (by simp only [hi]; omega)]
      · rw [h, (blockNew_spec table step half i x).2.1 _ (by omega),
          (blockNew_spec table step half i y).2.1 _ (by omega),
          hxy _ (by simp only [lo]; omega), hxy _ (by simp only [hi]; omega)])
    (fun i hi1 i' hi2 hne j hj hj' => by
      rcases Nat.lt_or_gt_of_ne hne with h | h
      · have := Nat.mul_le_mul_right (2 * half) (show i + 1 ≤ i' by omega); omega
      · have := Nat.mul_le_mul_right (2 * half) (show i' + 1 ≤ i by omega); omega) x
  have hsucc : (i + 1) * (2 * half) = i * (2 * half) + 2 * half := Nat.succ_mul _ _
  have hm := List.mem_range.mpr hi'
  have hst : stageNew bf table step half blocks x =
      (List.range blocks).foldl (fun x s => blockNew table step half s x) x := rfl
  constructor
  · rw [hst, F.1 i hm _ (by simp only [lo]; omega), (blockNew_spec table step half i x).1 k hk]
  · rw [hst, F.1 i hm _ (by simp only [hi]; omega), (blockNew_spec table step half i x).2.1 k hk]

/-! ## The transform -/

/-- The bit-reversal permutation of the input, `y[j] = x[rev m j]`. -/
def bitrev (m : Nat) (x : Arr α) : Arr α := fun j => x (rev m j)

/-- The discrete Fourier transform of length `n` with root `ω`. -/
def dft (ω : α) (n : Nat) (x : Arr α) : Arr α := fun u => sum n (fun t => x t * ω ^ (t * u))

/-- The twiddle table: entry `j` is `ω^j` (Rust: `sin_cos(sign·2π·j/n)`, the same as `ω^j` for `ω = e^(sign·2πi/n)`). -/
def table (ω : α) : Nat → α := fun j => ω ^ j

/-- The first `p` stages of the shipped loop order on `y`. -/
def stages (ω : α) (m p : Nat) (y : Arr α) : Arr α :=
  (List.range p).foldl (fun x q => stageNew bf (table ω) (2 ^ (m - q - 1)) (2 ^ q) (2 ^ (m - q - 1)) x) y

theorem pow_two_eq (V : α) : V ^ 2 = V * V := by
  rw [Semiring.pow_succ, Semiring.pow_succ, Semiring.pow_zero]; grind

/-- The length-`2^(p+1)` sum over bit-reversed positions splits into the two halves' length-`2^p` sums. -/
theorem split_rev (y : Arr α) (V : α) (p b u : Nat) :
    sum (2 ^ (p + 1)) (fun t => y (b * 2 ^ (p + 1) + rev (p + 1) t) * V ^ (t * u)) =
      sum (2 ^ p) (fun t => y (2 * b * 2 ^ p + rev p t) * (V * V) ^ (t * u)) +
        V ^ u * sum (2 ^ p) (fun t => y ((2 * b + 1) * 2 ^ p + rev p t) * (V * V) ^ (t * u)) := by
  rw [Nat.pow_succ, Nat.mul_comm (2 ^ p) 2, sum_even_odd, mul_sum]
  congr 1
  · refine sum_congr _ _ _ (fun t _ => ?_)
    rw [rev_even, show b * (2 * 2 ^ p) = 2 * b * 2 ^ p by rw [Nat.mul_left_comm, Nat.mul_assoc],
      show 2 * t * u = 2 * (t * u) by rw [Nat.mul_assoc], pow_mul, pow_two_eq]
  · refine sum_congr _ _ _ (fun t _ => ?_)
    rw [rev_odd, show b * (2 * 2 ^ p) + (2 ^ p + rev p t) = (2 * b + 1) * 2 ^ p + rev p t by
        rw [Nat.add_mul, Nat.one_mul, Nat.mul_left_comm, Nat.mul_assoc, Nat.add_assoc],
      show (2 * t + 1) * u = 2 * (t * u) + u by rw [Nat.add_mul, Nat.one_mul, Nat.mul_assoc],
      pow_add, pow_mul, pow_two_eq]
    grind

/-- Periodicity: if `W^P = 1` then `W^(t·(k+P)) = W^(t·k)`. -/
theorem pow_period (W : α) (P t k : Nat) (h : W ^ P = 1) : W ^ (t * (k + P)) = W ^ (t * k) := by
  rw [Nat.mul_add, pow_add, show t * P = P * t from Nat.mul_comm t P, pow_mul W P t, h, one_pow]; grind

/-- **Stage invariant.** After `p` stages, block `b` of length `2^p` holds the length-`2^p` DFT, with root
`ω^(2^(m-p))`, of its bit-reversed entries. -/
theorem stages_inv (ω : α) (m : Nat) (hω : 0 < m → ω ^ 2 ^ (m - 1) = -1) (y : Arr α) (p : Nat) (hp : p ≤ m) :
    ∀ b u, b < 2 ^ (m - p) → u < 2 ^ p →
      stages ω m p y (b * 2 ^ p + u) = sum (2 ^ p) (fun t => y (b * 2 ^ p + rev p t) * (ω ^ 2 ^ (m - p)) ^ (t * u)) := by
  induction p with
  | zero =>
    intro b u _ hu
    have hu0 : u = 0 := by simp at hu; omega
    subst hu0
    simp only [stages, List.range_zero, List.foldl_nil, Nat.mul_one, Nat.add_zero, sum, rev,
      Nat.zero_mul, Semiring.pow_zero]
    grind
  | succ p ih =>
    intro b u hb hu
    have hpm : p < m := by omega
    have ih := ih (by omega)
    -- one more stage
    have hstep : stages ω m (p + 1) y =
        stageNew bf (table ω) (2 ^ (m - p - 1)) (2 ^ p) (2 ^ (m - p - 1)) (stages ω m p y) := by
      simp only [stages, List.range_succ, List.foldl_append, List.foldl_cons, List.foldl_nil]
    -- roots: V of order 2^(p+1), W = V*V of order 2^p
    have hmp : m - p = (m - p - 1) + 1 := by omega
    have hsub : m - (p + 1) = m - p - 1 := by omega
    have hV : (ω ^ 2 ^ (m - p - 1)) ^ 2 ^ p = -1 := by
      rw [← pow_mul, ← Nat.pow_add, show m - p - 1 + p = m - 1 by omega]; exact hω (by omega)
    have hW : ω ^ 2 ^ (m - p) = ω ^ 2 ^ (m - p - 1) * ω ^ 2 ^ (m - p - 1) := by
      rw [hmp, Nat.pow_succ, pow_mul, pow_two_eq, show m - p - 1 + 1 - 1 = m - p - 1 by omega]
    have hW1 : (ω ^ 2 ^ (m - p)) ^ 2 ^ p = 1 := by
      rw [hW, mul_pow, hV]; grind
    have hb2 : 2 * b + 1 < 2 ^ (m - p) := by rw [hmp, Nat.pow_succ]; rw [hsub] at hb; omega
    have hP : 0 < 2 ^ p := Nat.pow_pos (by decide)
    have htw : ∀ k, table ω (k * 2 ^ (m - p - 1)) = (ω ^ 2 ^ (m - p - 1)) ^ k := by
      intro k; simp only [table]; rw [Nat.mul_comm, pow_mul]
    rw [hstep, hsub, split_rev, ← hW]
    have hb' : b < 2 ^ (m - p - 1) := by rw [hsub] at hb; exact hb
    rcases Nat.lt_or_ge u (2 ^ p) with hu1 | hu1
    · -- the `lo` output of butterfly `u`
      have hpos : b * 2 ^ (p + 1) + u = lo (2 ^ p) b u := by
        simp only [lo]; rw [Nat.pow_succ, Nat.mul_comm (2 ^ p) 2]
      rw [hpos, (stageNew_spec _ _ _ _ _ b u hb' hu1).1, htw]
      have el : lo (2 ^ p) b u = 2 * b * 2 ^ p + u := by
        simp only [lo]; rw [Nat.mul_left_comm, Nat.mul_assoc]
      have eh : hi (2 ^ p) b u = (2 * b + 1) * 2 ^ p + u := by
        simp only [hi]; rw [Nat.add_mul, Nat.one_mul, Nat.mul_left_comm, Nat.mul_assoc]; omega
      rw [el, eh, ih (2 * b) u (by omega) hu1, ih (2 * b + 1) u hb2 hu1]
    · -- the `hi` output of butterfly `u - 2^p`
      have hk : u - 2 ^ p < 2 ^ p := by rw [Nat.pow_succ] at hu; omega
      have hpos : b * 2 ^ (p + 1) + u = hi (2 ^ p) b (u - 2 ^ p) := by
        simp only [hi]; rw [Nat.pow_succ, Nat.mul_comm (2 ^ p) 2]; omega
      rw [hpos, (stageNew_spec _ _ _ _ _ b (u - 2 ^ p) hb' hk).2, htw]
      have el : lo (2 ^ p) b (u - 2 ^ p) = 2 * b * 2 ^ p + (u - 2 ^ p) := by
        simp only [lo]; rw [Nat.mul_left_comm, Nat.mul_assoc]
      have eh : hi (2 ^ p) b (u - 2 ^ p) = (2 * b + 1) * 2 ^ p + (u - 2 ^ p) := by
        simp only [hi]; rw [Nat.add_mul, Nat.one_mul, Nat.mul_left_comm, Nat.mul_assoc]; omega
      rw [el, eh, ih (2 * b) _ (by omega) hk, ih (2 * b + 1) _ hb2 hk]
      have hu' : u = (u - 2 ^ p) + 2 ^ p := by omega
      have e1 := sum_congr (2 ^ p) (fun t => y (2 * b * 2 ^ p + rev p t) * (ω ^ 2 ^ (m - p)) ^ (t * u))
        (fun t => y (2 * b * 2 ^ p + rev p t) * (ω ^ 2 ^ (m - p)) ^ (t * (u - 2 ^ p)))
        (fun t _ => by rw [hu', pow_period _ _ _ _ hW1, ← hu'])
      have e2 := sum_congr (2 ^ p) (fun t => y ((2 * b + 1) * 2 ^ p + rev p t) * (ω ^ 2 ^ (m - p)) ^ (t * u))
        (fun t => y ((2 * b + 1) * 2 ^ p + rev p t) * (ω ^ 2 ^ (m - p)) ^ (t * (u - 2 ^ p)))
        (fun t _ => by rw [hu', pow_period _ _ _ _ hW1, ← hu'])
      have e3 : (ω ^ 2 ^ (m - p - 1)) ^ u = -((ω ^ 2 ^ (m - p - 1)) ^ (u - 2 ^ p) : α) := by
        conv => lhs; rw [hu', pow_add, hV]
        grind
      rw [e1, e2, e3]
      grind

/-- **The shipped FFT computes the DFT**: bit reversal, then the stages in the #737 loop order, gives
`X[u] = Σ_{t<2^m} x[t]·ω^(t·u)` for every `u < 2^m`, whenever `ω^(2^(m-1)) = -1`. -/
theorem fftNew_is_dft (ω : α) (m : Nat) (hω : 0 < m → ω ^ 2 ^ (m - 1) = -1) (x : Arr α) (u : Nat)
    (hu : u < 2 ^ m) : fftNew bf (table ω) m (bitrev m) id x u = dft ω (2 ^ m) x u := by
  have h := stages_inv ω m hω (bitrev m x) m (Nat.le_refl m) 0 u (by simp) hu
  simp only [Nat.zero_mul, Nat.zero_add, Nat.sub_self, Nat.pow_zero] at h
  have hpow : ∀ e : Nat, (ω ^ (1 : Nat)) ^ e = ω ^ e := by
    intro e; rw [show ω ^ (1 : Nat) = ω by rw [Semiring.pow_succ, Semiring.pow_zero]; grind]
  simp only [hpow] at h
  simp only [fftNew, id, dft]
  rw [show (List.range m).foldl (fun x p => stageNew bf (table ω) (2 ^ (m - p - 1)) (2 ^ p) (2 ^ (m - p - 1)) x)
      (bitrev m x) = stages ω m m (bitrev m x) from rfl, h]
  exact sum_congr _ _ _ (fun t ht => by simp only [bitrev]; rw [rev_rev m t ht])

/-- The twiddle the previous loop order computed at stage `p` for index `k`. -/
def twiddle (ω : α) (m p k : Nat) : α := ω ^ (k * 2 ^ (m - p - 1))

/-- The same for the previous loop order, by `Fft.fft_eq`. -/
theorem fft_is_dft (ω : α) (m : Nat) (hω : 0 < m → ω ^ 2 ^ (m - 1) = -1) (x : Arr α) (u : Nat)
    (hu : u < 2 ^ m) : fftOld bf (twiddle ω m) m (bitrev m) id x u = dft ω (2 ^ m) x u := by
  rw [← fft_eq bf (twiddle ω m) (table ω) m (bitrev m) id (fun _ _ _ _ => rfl) x]
  exact fftNew_is_dft ω m hω x u hu

/-! ## The inverse transform -/

theorem sum_mul (n : Nat) (f : Nat → α) (a : α) : sum n f * a = sum n (fun t => f t * a) := by
  rw [show sum n f * a = a * sum n f by grind, mul_sum]
  exact sum_congr _ _ _ (fun t _ => by grind)

theorem neg_one_pow (j : Nat) : (-1 : α) ^ j = if j % 2 = 0 then 1 else -1 := by
  induction j with
  | zero => simp [Semiring.pow_zero]
  | succ j ih =>
    rw [Semiring.pow_succ, ih]
    by_cases h : j % 2 = 0
    · rw [if_pos h, if_neg (by omega)]; grind
    · rw [if_neg h, if_pos (by omega)]; grind

/-- **Orthogonality**: `Σ_{u<n} ω^(u·j) = 0` for `0 < j < n = 2^m`, whenever `ω^(n/2) = -1`, in any commutative
ring (no division: terms cancel in pairs, or the sum is twice a shorter one). -/
theorem sum_roots_zero (m : Nat) (ω : α) (hω : 0 < m → ω ^ 2 ^ (m - 1) = -1) (j : Nat) (hj0 : 0 < j)
    (hj : j < 2 ^ m) : sum (2 ^ m) (fun u => ω ^ (u * j)) = 0 := by
  induction m generalizing ω j with
  | zero => simp at hj; omega
  | succ m ih =>
    have hh : ω ^ 2 ^ m = -1 := by simpa using hω (by omega)
    have hshift : ∀ u, ω ^ ((2 ^ m + u) * j) = ω ^ (u * j) * (-1) ^ j := by
      intro u; rw [Nat.add_mul, pow_add, pow_mul, hh]; grind
    rw [Nat.pow_succ, Nat.mul_two, sum_split]
    rw [sum_congr _ _ (fun u => ω ^ (u * j) * (-1) ^ j) (fun u _ => hshift u), ← sum_mul, neg_one_pow]
    by_cases hodd : j % 2 = 0
    · rw [if_pos hodd]
      obtain ⟨j', rfl⟩ : ∃ j', j = 2 * j' := ⟨j / 2, by omega⟩
      have hω2 : 0 < m → (ω ^ 2) ^ 2 ^ (m - 1) = -1 := by
        intro hm; rw [← pow_mul, ← Nat.pow_succ', Nat.succ_eq_add_one, show m - 1 + 1 = m by omega]; exact hh
      have hsq := ih (ω ^ 2) hω2 j' (by omega) (by rw [Nat.pow_succ] at hj; omega)
      have hre : sum (2 ^ m) (fun u => ω ^ (u * (2 * j'))) = sum (2 ^ m) (fun u => (ω ^ 2) ^ (u * j')) :=
        sum_congr _ _ _ (fun u _ => by rw [← pow_mul, Nat.mul_left_comm])
      rw [hre, hsq]; grind
    · rw [if_neg hodd]; grind

theorem sum_ones (n : Nat) : sum n (fun _ => (1 : α) ^ (0 : Nat)) = nat n := by
  simp only [Semiring.pow_zero]; rfl

/-- **The inverse transform inverts the DFT**: the transform with `ω'` (`ω·ω' = 1`, Rust's inverse direction)
followed by scaling with `c` (`c·n = 1`, Rust's division by `n`) returns the input, for every `s < n = 2^m`. -/
theorem fft_inverse (ω ω' c : α) (m : Nat) (hω : 0 < m → ω ^ 2 ^ (m - 1) = -1) (hinv : ω * ω' = 1)
    (hc : c * nat (2 ^ m) = 1) (x : Arr α) (s : Nat) (hs : s < 2 ^ m) :
    fftNew bf (table ω') m (bitrev m) (fun z j => c * z j) (fftNew bf (table ω) m (bitrev m) id x) s = x s := by
  have hω' : 0 < m → ω' ^ 2 ^ (m - 1) = -1 := by
    intro hm
    have h1 := hω hm
    have h2 : ω ^ 2 ^ (m - 1) * ω' ^ 2 ^ (m - 1) = 1 := by rw [← mul_pow, hinv, one_pow]
    rw [h1] at h2; grind
  have houter := fftNew_is_dft ω' m hω' (fftNew bf (table ω) m (bitrev m) id x) s hs
  show c * fftNew bf (table ω') m (bitrev m) id (fftNew bf (table ω) m (bitrev m) id x) s = x s
  rw [houter]
  simp only [dft]
  rw [sum_congr _ _ (fun u => sum (2 ^ m) (fun t => x t * ((ω ^ t * ω' ^ s) ^ u)))
    (fun u hu => by
      rw [fftNew_is_dft ω m hω x u hu, dft, sum_mul]
      exact sum_congr _ _ _ (fun t _ => by
        rw [mul_pow, ← pow_mul, ← pow_mul, Nat.mul_comm u s]; grind))]
  rw [sum_comm]
  rw [sum_congr _ _ (fun t => x t * sum (2 ^ m) (fun u => (ω ^ t * ω' ^ s) ^ u))
    (fun t _ => by rw [mul_sum])]
  -- the kernel `Σ_u (ω^t ω'^s)^u` is `n` at `t = s` and `0` elsewhere
  have hker : ∀ t, t < 2 ^ m → t ≠ s → sum (2 ^ m) (fun u => (ω ^ t * ω' ^ s) ^ u) = 0 := by
    intro t ht hts
    rcases Nat.lt_or_gt_of_ne hts with hlt | hgt
    · have hb : ω ^ t * ω' ^ s = ω' ^ (s - t) := by
        rw [show s = (s - t) + t by omega, pow_add, show s - t + t - t = s - t by omega]
        rw [show ω ^ t * (ω' ^ (s - t) * ω' ^ t) = ω' ^ (s - t) * (ω * ω') ^ t by rw [mul_pow]; grind, hinv,
          one_pow]; grind
      rw [sum_congr _ _ (fun u => ω' ^ (u * (s - t))) (fun u _ => by rw [hb, ← pow_mul, Nat.mul_comm])]
      exact sum_roots_zero m ω' hω' (s - t) (by omega) (by omega)
    · have hb : ω ^ t * ω' ^ s = ω ^ (t - s) := by
        rw [show t = (t - s) + s by omega, pow_add, show t - s + s - s = t - s by omega]
        rw [show ω ^ (t - s) * ω ^ s * ω' ^ s = ω ^ (t - s) * (ω * ω') ^ s by rw [mul_pow]; grind, hinv,
          one_pow]; grind
      rw [sum_congr _ _ (fun u => ω ^ (u * (t - s))) (fun u _ => by rw [hb, ← pow_mul, Nat.mul_comm])]
      exact sum_roots_zero m ω hω (t - s) (by omega) (by omega)
  have hdiag : sum (2 ^ m) (fun u => (ω ^ s * ω' ^ s) ^ u) = nat (2 ^ m) := by
    rw [← mul_pow, hinv]
    exact (sum_congr _ _ _ (fun u _ => by rw [one_pow (α := α) s, one_pow (α := α) u, Semiring.pow_zero])).trans (sum_ones _)
  rw [sum_single (2 ^ m) s hs _ (fun t ht hts => by rw [hker t ht hts]; grind), hdiag]
  grind

end Morlet.FftDft
