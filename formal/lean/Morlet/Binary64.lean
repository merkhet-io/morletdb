import Morlet.Fft

/-! # A binary64 model for the FFT twiddle angles (issue #739)

`Morlet.Fft.table_entry_eq` states that the twiddle table of the reordered FFT holds the old twiddles, under the
hypothesis `ScalesExactly`. This file defines a model of IEEE 754 binary64 numbers and of the operations the angle
expression `sign * 2.0 * PI * j as f64 / n as f64` uses, and proves the hypothesis for it. This removes the
floating-point assumption for every size the callers use.

**The model.**
- A finite nonzero value is `fin neg m e`, with value `(-1)^neg * m * 2^e`, `2^52 ≤ m < 2^53` and
  `-1074 ≤ e ≤ 971`. These are exactly the normal binary64 numbers: the biased exponent is `e + 1075`, in `1 ..= 2046`.
- `zero neg` is a signed zero.
- `out` stands for every result the model does not represent: overflow to infinity, a subnormal or underflowing
  result, NaN, and division by zero. `out` is absorbing. The theorems below show that no value on the FFT's domain is
  `out` (`angle_ne_out`), so on that domain the model never leaves the normal range.
- `mul` and `div` round the exact product or quotient of the significands to 53 bits, to nearest with ties to even
  (`round`), and add or subtract the exponents. `ofNat` converts an integer in the same way, which is what Rust's
  `j as f64` does.

**What is proved.**
- `scalesExactly`: every normal `c` with exponent in `-800 ..= 800` satisfies `Fft.ScalesExactly`.
- `twoPi_eq`: Rust's `sign * 2.0 * PI` is `∓2π` exactly, with PI as the binary64 constant `std::f64::consts::PI`.
- `table_entry_eq_binary64`: `Fft.table_entry_eq` holds for it with no floating-point hypothesis.

The identity does not depend on how well `round` approximates: any rounding of the exact significand quotient
that adds exponents would give it. `round_one_pow2` and `rne_spec` nevertheless show it is round to nearest, ties to
even, and `Morlet/Binary64Check.lean` compares the model with IEEE binary64 results computed outside Lean.

`sin_cos` is not modelled: the claim is that both table versions pass it the same double. -/
namespace Morlet.Binary64

inductive F where
  | zero (neg : Bool)
  | fin (neg : Bool) (m : Nat) (e : Int)
  | out
  deriving DecidableEq, Repr

/-- `a / b` rounded to the nearest integer, ties to even (`b > 0`). -/
def rne (a b : Nat) : Nat :=
  if 2 * (a % b) < b then a / b
  else if b < 2 * (a % b) then a / b + 1
  else if (a / b) % 2 = 0 then a / b else a / b + 1

/-- The rounded significand reaches `2^53` only by rounding up; it is then `2^52` with the exponent one larger. -/
def norm (M : Nat) : Nat := if M = 2 ^ 53 then 2 ^ 52 else M

def carry (M : Nat) : Int := if M = 2 ^ 53 then 1 else 0

/-- `a / b` (`a, b > 0`) rounded to 53 significant bits: `(M, D)` with `a / b ≈ M * 2^D` and `2^52 ≤ M < 2^53`.
`s` scales a quotient below 1 up first; `L` is `⌊log2 (a / b)⌋ + s`. -/
def shift (a b : Nat) : Nat := if a < b then Nat.log2 b + 1 else 0

def round (a b : Nat) : Nat × Int :=
  let s := shift a b
  let a' := a * 2 ^ s
  let L := Nat.log2 (a' / b)
  let M := if L ≤ 52 then rne (a' * 2 ^ (52 - L)) b else rne a' (b * 2 ^ (L - 52))
  (norm M, (L : Int) - s - 52 + carry M)

/-- A rounded significand and exponent, shifted by `k`, as a normal number if its exponent is in range. -/
def mk (neg : Bool) (r : Nat × Int) (k : Int) : F :=
  if -1074 ≤ r.2 + k ∧ r.2 + k ≤ 971 then .fin neg r.1 (r.2 + k) else .out

/-- `n as f64`. -/
def ofNat (n : Nat) : F := if n = 0 then .zero false else mk false (round n 1) 0

def mul : F → F → F
  | .fin s a e, .fin t b f => mk (s != t) (round (a * b) 1) (e + f)
  | .fin s _ _, .zero t => .zero (s != t)
  | .zero s, .fin t _ _ => .zero (s != t)
  | .zero s, .zero t => .zero (s != t)
  | _, _ => .out

def div : F → F → F
  | .fin s a e, .fin t b f => mk (s != t) (round a b) (e - f)
  | .zero s, .fin t _ _ => .zero (s != t)
  | _, _ => .out

/-- Exact multiplication by `2^k`, the helper in `Fft.ScalesExactly` (not a Rust operation). -/
def scale : F → Nat → F
  | .fin s m e, k => mk s (m, e) k
  | x, _ => x

/-! ## Rounding -/

theorem rne_one (a : Nat) : rne a 1 = a := by simp [rne, Nat.mod_one]

theorem rne_exact (q b : Nat) (hb : 0 < b) : rne (q * b) b = q := by
  simp [rne, Nat.mul_mod_left, Nat.mul_div_cancel _ hb, hb]

theorem rne_bounds (a b : Nat) : a / b ≤ rne a b ∧ rne a b ≤ a / b + 1 := by
  unfold rne; split <;> (try split) <;> (try split) <;> omega

/-- `rne` is round to nearest (`|rne a b * b - a| ≤ b / 2`), ties to an even result. -/
theorem rne_spec (a b : Nat) (hb : 0 < b) :
    2 * (if a ≤ rne a b * b then rne a b * b - a else a - rne a b * b) ≤ b ∧
      (2 * (a % b) = b → rne a b % 2 = 0) := by
  have hd := Nat.div_add_mod a b
  have hr := Nat.mod_lt a hb
  have hq : a / b * b + a % b = a := by rw [Nat.mul_comm]; exact hd
  unfold rne
  refine ⟨?_, ?_⟩
  · split
    · split <;> omega
    · split
      · rw [Nat.add_mul, Nat.one_mul]; split <;> omega
      · split
        · split <;> omega
        · rw [Nat.add_mul, Nat.one_mul]; split <;> omega
  · intro h
    rw [if_neg (by omega), if_neg (by omega)]
    split <;> omega

theorem log2_mul_pow (n e : Nat) (h : n ≠ 0) : (n * 2 ^ e).log2 = n.log2 + e := by
  induction e with
  | zero => simp
  | succ e ih =>
    have hne : n * 2 ^ e ≠ 0 := Nat.mul_ne_zero h (Nat.pos_iff_ne_zero.mp (Nat.pow_pos (by decide)))
    rw [Nat.pow_succ, ← Nat.mul_assoc, Nat.mul_comm _ 2, Nat.log2_two_mul hne, ih]
    omega

theorem mant_lt (n : Nat) (h1 : 1 ≤ n) (h2 : n < 2 ^ 53) : n * 2 ^ (52 - n.log2) < 2 ^ 53 := by
  have hlt : n < 2 ^ (n.log2 + 1) := Nat.lt_log2_self
  have hL : n.log2 < 53 := (Nat.log2_lt (by omega)).2 h2
  have : 2 ^ (n.log2 + 1) * 2 ^ (52 - n.log2) = 2 ^ 53 := by rw [← Nat.pow_add]; congr 1; omega
  rw [← this]; exact Nat.mul_lt_mul_of_pos_right hlt (Nat.pow_pos (by decide))

/-- The unrounded significand of an integer `a ≥ 1`. -/
def sig1 (a : Nat) : Nat := if a.log2 ≤ 52 then rne (a * 2 ^ (52 - a.log2)) 1 else rne a (2 ^ (a.log2 - 52))

theorem round_one (a : Nat) (h : 1 ≤ a) : round a 1 = (norm (sig1 a), (a.log2 : Int) - 52 + carry (sig1 a)) := by
  simp only [round, sig1, shift, show ¬ a < 1 from by omega, if_false, Nat.pow_zero, Nat.mul_one, Nat.div_one,
    Nat.one_mul]
  rfl

theorem carry_01 (M : Nat) : carry M = 0 ∨ carry M = 1 := by unfold carry; split <;> simp

/-- The exponent of a rounded integer lies between `-52` and `⌊log2 a⌋ - 51`. -/
theorem round_one_exp (a : Nat) (h : 1 ≤ a) : -52 ≤ (round a 1).2 ∧ (round a 1).2 ≤ (a.log2 : Int) - 51 := by
  rw [round_one a h]
  rcases carry_01 (sig1 a) with hc | hc <;> simp only [hc] <;> omega

/-- An integer below `2^53` converts exactly: its significand is `n` shifted left to 53 bits. -/
theorem round_nat (n : Nat) (h1 : 1 ≤ n) (h2 : n < 2 ^ 53) :
    round n 1 = (n * 2 ^ (52 - n.log2), (n.log2 : Int) - 52) := by
  have hL : n.log2 < 53 := (Nat.log2_lt (by omega)).2 h2
  have hm := mant_lt n h1 h2
  have hs : sig1 n = n * 2 ^ (52 - n.log2) := by simp only [sig1, if_pos (show n.log2 ≤ 52 by omega), rne_one]
  rw [round_one n h1, hs]
  simp [norm, carry, Nat.ne_of_lt hm]

/-- A normal significand times `2^j` rounds to itself with exponent `j`. -/
theorem round_one_pow2 (n j : Nat) (h1 : 2 ^ 52 ≤ n) (h2 : n < 2 ^ 53) : round (n * 2 ^ j) 1 = (n, (j : Int)) := by
  have hn : n ≠ 0 := by omega
  have hlog : n.log2 = 52 := (Nat.log2_eq_iff hn).2 ⟨h1, h2⟩
  have hpos : 0 < 2 ^ j := Nat.pow_pos (by decide)
  have ha : 1 ≤ n * 2 ^ j := Nat.mul_pos (by omega) hpos
  have hs : sig1 (n * 2 ^ j) = n := by
    unfold sig1
    rw [log2_mul_pow n j hn, hlog]
    rcases Nat.eq_zero_or_pos j with rfl | hj
    · simp [rne_one]
    · rw [if_neg (by omega), show 52 + j - 52 = j by omega, rne_exact n _ hpos]
  rw [round_one _ ha, hs, log2_mul_pow n j hn, hlog]
  simp [norm, carry, show n ≠ 2 ^ 53 by omega]
  omega

/-! ## Conversions and the two identities -/

theorem ofNat_eq (n : Nat) (h1 : 1 ≤ n) (h2 : n < 2 ^ 53) :
    ofNat n = .fin false (n * 2 ^ (52 - n.log2)) ((n.log2 : Int) - 52) := by
  have hL : n.log2 < 53 := (Nat.log2_lt (by omega)).2 h2
  simp only [ofNat, show n ≠ 0 from by omega, if_false, mk, round_nat n h1 h2]
  rw [if_pos (by omega)]; simp

/-- `(n * 2^e) as f64` has the significand of `n as f64` and an exponent larger by `e`. -/
theorem ofNat_pow2 (n e : Nat) (h1 : 1 ≤ n) (h2 : n * 2 ^ e < 2 ^ 53) :
    ofNat (n * 2 ^ e) = .fin false (n * 2 ^ (52 - n.log2)) ((n.log2 : Int) + e - 52) := by
  have hn : n ≠ 0 := by omega
  have hpos : 0 < 2 ^ e := Nat.pow_pos (by decide)
  have hlog := log2_mul_pow n e hn
  have hL : (n * 2 ^ e).log2 < 53 := (Nat.log2_lt (Nat.pos_iff_ne_zero.mp (Nat.mul_pos (by omega) hpos))).2 h2
  rw [ofNat_eq _ (Nat.mul_pos (by omega) hpos) h2, hlog, Nat.mul_assoc, ← Nat.pow_add,
    show e + (52 - (n.log2 + e)) = 52 - n.log2 by omega]
  congr 1

theorem mk_in (s : Bool) (r : Nat × Int) (k : Int) (h : -1074 ≤ r.2 + k ∧ r.2 + k ≤ 971) :
    mk s r k = .fin s r.1 (r.2 + k) := if_pos h

/-- The multiplication half of `ScalesExactly`. -/
theorem mul_pow2 (s : Bool) (Mc : Nat) (Ec : Int) (h1 : 2 ^ 52 ≤ Mc) (h2 : Mc < 2 ^ 53)
    (hE : -800 ≤ Ec ∧ Ec ≤ 800) (k e : Nat) (hk : k < 2 ^ 16) (he : e ≤ 16) :
    mul (.fin s Mc Ec) (ofNat (k * 2 ^ e)) = scale (mul (.fin s Mc Ec) (ofNat k)) e := by
  rcases Nat.eq_zero_or_pos k with rfl | hk0
  · simp [ofNat, mul, scale]
  have hL : k.log2 < 16 := (Nat.log2_lt (by omega)).2 hk
  have hpow : k * 2 ^ e < 2 ^ 53 := by
    have : k * 2 ^ e < 2 ^ 16 * 2 ^ 16 :=
      Nat.mul_lt_mul_of_lt_of_le hk (Nat.pow_le_pow_right (by decide) he) (Nat.pow_pos (by decide))
    exact Nat.lt_of_lt_of_le this (by decide)
  rw [ofNat_pow2 k e hk0 hpow, ofNat_eq k hk0 (by omega)]
  have hM := mant_lt k hk0 (by omega)
  have hM0 : 1 ≤ k * 2 ^ (52 - k.log2) := Nat.mul_pos hk0 (Nat.pow_pos (by decide))
  have hA : 1 ≤ Mc * (k * 2 ^ (52 - k.log2)) := Nat.mul_pos (by omega) hM0
  have hA2 : Mc * (k * 2 ^ (52 - k.log2)) < 2 ^ 106 := by
    have := Nat.mul_lt_mul_of_lt_of_le h2 (Nat.le_of_lt hM) (by omega)
    exact Nat.lt_of_lt_of_le this (by decide)
  have hLA : (Mc * (k * 2 ^ (52 - k.log2))).log2 < 106 := (Nat.log2_lt (by omega)).2 hA2
  obtain ⟨hD1, hD2⟩ := round_one_exp _ hA
  simp only [mul]
  rw [mk_in _ _ _ (by omega), mk_in _ _ _ (by omega)]
  simp only [scale]
  rw [mk_in _ _ _ (by simp; omega)]
  simp; omega

/-- The division half of `ScalesExactly`. -/
theorem div_pow2 (s : Bool) (Mc : Nat) (Ec : Int) (h1 : 2 ^ 52 ≤ Mc) (h2 : Mc < 2 ^ 53)
    (hE : -800 ≤ Ec ∧ Ec ≤ 800) (k m e : Nat) (hk : k < 2 ^ 16) (hm : m ≤ 2 ^ 17) (he : e ≤ 16) :
    div (scale (mul (.fin s Mc Ec) (ofNat k)) e) (ofNat (m * 2 ^ e)) =
      div (mul (.fin s Mc Ec) (ofNat k)) (ofNat m) := by
  rcases Nat.eq_zero_or_pos k with rfl | hk0
  · rcases Nat.eq_zero_or_pos m with rfl | hm0
    · simp [ofNat, mul, scale, div]
    · have hp : m * 2 ^ e < 2 ^ 53 := by
        have : m * 2 ^ e ≤ 2 ^ 17 * 2 ^ 16 := Nat.mul_le_mul hm (Nat.pow_le_pow_right (by decide) he)
        exact Nat.lt_of_le_of_lt this (by decide)
      rw [ofNat_pow2 m e hm0 hp, ofNat_eq m hm0 (by omega)]
      simp [ofNat, mul, scale, div]
  have hL : k.log2 < 16 := (Nat.log2_lt (by omega)).2 hk
  have hM := mant_lt k hk0 (by omega)
  have hM0 : 1 ≤ k * 2 ^ (52 - k.log2) := Nat.mul_pos hk0 (Nat.pow_pos (by decide))
  have hA : 1 ≤ Mc * (k * 2 ^ (52 - k.log2)) := Nat.mul_pos (by omega) hM0
  have hA2 : Mc * (k * 2 ^ (52 - k.log2)) < 2 ^ 106 := by
    have := Nat.mul_lt_mul_of_lt_of_le h2 (Nat.le_of_lt hM) (by omega)
    exact Nat.lt_of_lt_of_le this (by decide)
  have hLA : (Mc * (k * 2 ^ (52 - k.log2))).log2 < 106 := (Nat.log2_lt (by omega)).2 hA2
  obtain ⟨hD1, hD2⟩ := round_one_exp _ hA
  rw [ofNat_eq k hk0 (by omega)]
  simp only [mul]
  rw [mk_in _ _ _ (by omega)]
  simp only [scale]
  rw [mk_in _ _ _ (by simp; omega)]
  rcases Nat.eq_zero_or_pos m with rfl | hm0
  · simp [ofNat, div]
  have hp : m * 2 ^ e < 2 ^ 53 := by
    have : m * 2 ^ e ≤ 2 ^ 17 * 2 ^ 16 := Nat.mul_le_mul hm (Nat.pow_le_pow_right (by decide) he)
    exact Nat.lt_of_le_of_lt this (by decide)
  rw [ofNat_pow2 m e hm0 hp, ofNat_eq m hm0 (by omega)]
  simp only [div]
  congr 1; omega

/-- The hypothesis of `Fft.table_entry_eq` holds in the model for every normal `c` with exponent in
`-800 ..= 800`. -/
theorem scalesExactly (s : Bool) (Mc : Nat) (Ec : Int) (h1 : 2 ^ 52 ≤ Mc) (h2 : Mc < 2 ^ 53)
    (hE : -800 ≤ Ec ∧ Ec ≤ 800) : Fft.ScalesExactly mul div ofNat scale (.fin s Mc Ec) where
  mul_pow2 k e hk he := mul_pow2 s Mc Ec h1 h2 hE k e hk he
  div_pow2 k m e hk hm he := div_pow2 s Mc Ec h1 h2 hE k m e hk hm he

/-! ## No angle leaves the normal range -/

theorem log2_mono {x y : Nat} (h : x ≤ y) : x.log2 ≤ y.log2 := by
  by_cases hx : x = 0
  · simp [hx]
  · exact (Nat.le_log2 (by omega)).2 (Nat.le_trans (Nat.log2_self_le hx) h)

/-- Crude exponent bounds for any rounded quotient. -/
theorem round_exp_bounds (a b : Nat) :
    -(b.log2 : Int) - 53 ≤ (round a b).2 ∧ (round a b).2 ≤ (a.log2 : Int) - 51 := by
  have key : ∀ (L s : Nat) (c : Int), (c = 0 ∨ c = 1) → s ≤ b.log2 + 1 → L ≤ a.log2 + s →
      -(b.log2 : Int) - 53 ≤ (L : Int) - s - 52 + c ∧ (L : Int) - s - 52 + c ≤ a.log2 - 51 := by
    intros; omega
  have hs : shift a b ≤ b.log2 + 1 := by unfold shift; split <;> omega
  have hL : (a * 2 ^ shift a b / b).log2 ≤ a.log2 + shift a b := by
    by_cases ha : a = 0
    · simp [ha]
    · rw [← log2_mul_pow a _ ha]; exact log2_mono (Nat.div_le_self _ _)
  exact key _ _ _ (carry_01 _) hs hL

/-- A rounded integer's significand is at most `2^53`. -/
theorem round_one_sig_le (a : Nat) (h : 1 ≤ a) : (round a 1).1 ≤ 2 ^ 53 := by
  rw [round_one a h]
  unfold norm
  split
  · show 2 ^ 52 ≤ 2 ^ 53; exact Nat.pow_le_pow_right (by decide) (by decide)
  · show sig1 a ≤ 2 ^ 53
    unfold sig1
    have hlt : a < 2 ^ (a.log2 + 1) := Nat.lt_log2_self
    split
    · rw [rne_one]
      have : a < 2 ^ 53 := Nat.lt_of_lt_of_le hlt (Nat.pow_le_pow_right (by decide) (by omega))
      exact Nat.le_of_lt (mant_lt a h this)
    · have hpos : 0 < 2 ^ (a.log2 - 52) := Nat.pow_pos (by decide)
      have hq : a / 2 ^ (a.log2 - 52) < 2 ^ 53 := by
        rw [Nat.div_lt_iff_lt_mul hpos, ← Nat.pow_add]
        exact Nat.lt_of_lt_of_le hlt (Nat.pow_le_pow_right (by decide) (by omega))
      have := (rne_bounds a (2 ^ (a.log2 - 52))).2
      omega

/-- Every angle `c * k / n` on the FFT's domain (`k < 2^16`, `1 ≤ n ≤ 2^33`) is a normal number or zero: the
model's `out` never occurs there, so the model agrees with IEEE binary64 on that domain. -/
theorem angle_ne_out (s : Bool) (Mc : Nat) (Ec : Int) (h1 : 2 ^ 52 ≤ Mc) (h2 : Mc < 2 ^ 53)
    (hE : -800 ≤ Ec ∧ Ec ≤ 800) (k n : Nat) (hk : k < 2 ^ 16) (hn1 : 1 ≤ n) (hn : n ≤ 2 ^ 33) :
    div (mul (.fin s Mc Ec) (ofNat k)) (ofNat n) ≠ .out := by
  have hN : n < 2 ^ 53 := Nat.lt_of_le_of_lt hn (by decide)
  have hLn : n.log2 < 34 := (Nat.log2_lt (by omega)).2 (Nat.lt_of_le_of_lt hn (by decide))
  have hNm := mant_lt n hn1 hN
  have hlogN : (n * 2 ^ (52 - n.log2)).log2 < 53 :=
    (Nat.log2_lt (Nat.pos_iff_ne_zero.mp (Nat.mul_pos hn1 (Nat.pow_pos (by decide))))).2 hNm
  rw [ofNat_eq n hn1 hN]
  rcases Nat.eq_zero_or_pos k with rfl | hk0
  · simp [ofNat, mul, div]
  have hL : k.log2 < 16 := (Nat.log2_lt (by omega)).2 hk
  have hM := mant_lt k hk0 (by omega)
  have hM0 : 1 ≤ k * 2 ^ (52 - k.log2) := Nat.mul_pos hk0 (Nat.pow_pos (by decide))
  have hA : 1 ≤ Mc * (k * 2 ^ (52 - k.log2)) := Nat.mul_pos (by omega) hM0
  have hA2 : Mc * (k * 2 ^ (52 - k.log2)) < 2 ^ 106 := by
    have := Nat.mul_lt_mul_of_lt_of_le h2 (Nat.le_of_lt hM) (by omega)
    exact Nat.lt_of_lt_of_le this (by decide)
  have hLA : (Mc * (k * 2 ^ (52 - k.log2))).log2 < 106 := (Nat.log2_lt (by omega)).2 hA2
  obtain ⟨hD1, hD2⟩ := round_one_exp _ hA
  have hP : ((round (Mc * (k * 2 ^ (52 - k.log2))) 1).1).log2 < 54 := by
    have := round_one_sig_le _ hA
    rcases Nat.eq_zero_or_pos (round (Mc * (k * 2 ^ (52 - k.log2))) 1).1 with h0 | h0
    · rw [h0]; decide
    · exact (Nat.log2_lt (by omega)).2 (by omega)
  rw [ofNat_eq k hk0 (by omega)]
  simp only [mul]
  rw [mk_in _ _ _ (by omega)]
  simp only [div]
  obtain ⟨hq1, hq2⟩ := round_exp_bounds (round (Mc * (k * 2 ^ (52 - k.log2))) 1).1 (n * 2 ^ (52 - n.log2))
  rw [mk_in _ _ _ (by omega)]
  simp

/-! ## The Rust constant and the table without hypothesis -/

/-- `std::f64::consts::PI`: significand 7074237752028440, exponent -51 (bits 0x400921FB54442D18). -/
def pi : F := .fin false 7074237752028440 (-51)

/-- Rust's `sign * 2.0 * PI` with `sign = if inverse { 1.0 } else { -1.0 }`, evaluated left to right. -/
def twoPi (inverse : Bool) : F :=
  mul (mul (.fin (!inverse) (2 ^ 52) (-52)) (.fin false (2 ^ 52) (-51))) pi

theorem twoPi_eq (inverse : Bool) : twoPi inverse = .fin (!inverse) 7074237752028440 (-50) := by
  have h2 : round (2 ^ 52 * 2 ^ 52) 1 = (2 ^ 52, 52) := round_one_pow2 (2 ^ 52) 52 (by decide) (by decide)
  have hp : round (2 ^ 52 * 7074237752028440) 1 = (7074237752028440, 52) := by
    rw [Nat.mul_comm]; exact round_one_pow2 _ 52 (by decide) (by decide)
  simp only [twoPi, pi, mul, h2, mk]
  rw [if_pos (by decide)]
  simp only [hp]
  rw [if_pos (by decide)]
  simp

/-- `Fft.table_entry_eq` for the Rust angle expression in the binary64 model, with no floating-point
hypothesis: for every transform size `2^m ≤ 2^17`, stage `p` and butterfly index `k < 2^p`, the table entry
the new stage reads equals the old twiddle, in both directions. -/
theorem table_entry_eq_binary64 (inverse : Bool) (sinCos : F → F × F) (m p k : Nat) (hm : m ≤ 17) (hp : p < m)
    (hk : k < 2 ^ p) :
    sinCos (div (mul (twoPi inverse) (ofNat (k * 2 ^ (m - p - 1)))) (ofNat (2 ^ m))) =
      sinCos (div (mul (twoPi inverse) (ofNat k)) (ofNat (2 ^ (p + 1)))) :=
  Fft.table_entry_eq mul div ofNat scale (twoPi inverse) sinCos
    (by rw [twoPi_eq]; exact scalesExactly _ _ _ (by decide) (by decide) (by decide)) m p k hm hp hk

/-- `angle_ne_out` for Rust's constant, both directions. -/
theorem twoPi_angle_ne_out (inverse : Bool) (k n : Nat) (hk : k < 2 ^ 16) (hn1 : 1 ≤ n) (hn : n ≤ 2 ^ 33) :
    div (mul (twoPi inverse) (ofNat k)) (ofNat n) ≠ .out := by
  rw [twoPi_eq]; exact angle_ne_out _ _ _ (by decide) (by decide) (by decide) k n hk hn1 hn

end Morlet.Binary64
