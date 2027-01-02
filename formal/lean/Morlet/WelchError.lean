import Morlet.FftError

/-! # Error propagation for a Welch bin (#749)

The fixed-scale path of `spectrum.rs`. All errors are absolute, so the results also apply at
a spectral null. The arithmetic model is shared with the FFT proof. -/

namespace Morlet.WelchError
open Lean.Grind Morlet.FftError
variable {K : Type} [CommRing K] [LE K] [LT K] [Std.LawfulOrderLT K] [Std.IsLinearOrder K] [OrderedRing K]

/-- The computed scalar `x` is within `E` of its reference `y`. -/
def Within (x y E : K) : Prop := x - y ≤ E ∧ y - x ≤ E

variable {a b c d A B D E F : K}

theorem Within.nonneg (h : Within a b E) : 0 ≤ E := by unfold Within at *; grind

theorem Within.mono (h : Within a b E) (he : E ≤ F) : Within a b F := by unfold Within at *; grind

theorem Within.add (ha : Within a b E) (hc : Within c d F) : Within (a+c) (b+d) (E+F) := by
  unfold Within at *; grind

theorem Within.sub (ha : Within a b E) (hc : Within c d F) : Within (a-c) (b-d) (E+F) := by
  unfold Within at *; grind

theorem Within.trans (ha : Within a b E) (hb : Within b c F) : Within a c (E+F) := by
  unfold Within at *; grind

private theorem abs_mul (ha : Within a 0 A) (hb : Within b 0 B) : Within (a*b) 0 (A*B) := by
  have hA := ha.nonneg
  have hB := hb.nonneg
  unfold Within at *
  have ha2 : a*a ≤ A*A := by
    have := OrderedRing.mul_nonneg (show 0 ≤ A-a by grind) (show 0 ≤ A+a by grind)
    grind
  have hb2 : b*b ≤ B*B := by
    have := OrderedRing.mul_nonneg (show 0 ≤ B-b by grind) (show 0 ≤ B+b by grind)
    grind
  have hs := mul_le_mul_nonneg _ _ _ _ ha2 hb2 (mul_self_nonneg' _) (mul_self_nonneg' _)
  have := le_of_sq_le (a*b) _ (OrderedRing.mul_nonneg hA hB) (by grind)
  have := le_of_sq_le (-(a*b)) _ (OrderedRing.mul_nonneg hA hB) (by grind)
  grind

/-- The product includes the cross term even when both inputs have error. -/
theorem Within.mul (ha : Within a b E) (hc : Within c d F)
    (hb : Within b 0 A) (hd : Within d 0 B) : Within (a*c) (b*d) (E*(B+F)+A*F) := by
  have h₁ := abs_mul (a := a-b) (b := c) (A := E) (B := B+F)
    (by unfold Within at *; grind) (by unfold Within at *; grind)
  have h₂ := abs_mul hb (show Within (c-d) 0 F by unfold Within at *; grind)
  unfold Within at *; grind

variable {fl : K → K} {u η : K}

/-- Rounding after an operation with input error `E` and reference magnitude at most `B`. -/
def rounded (u η B E : K) : K := E + (B+E)*u + η

private theorem scalar_error (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η)
    (ha : Within a 0 A) : Within (fl a) a (A*u + η) := by
  obtain ⟨d,e,h,hd,he⟩ := hfl a
  have hd' : Within d 0 u := by
    have := le_of_sq_le d u hu hd
    have := le_of_sq_le (-d) u hu (by grind)
    unfold Within; grind
  have h₁ := abs_mul ha hd'
  have := le_of_sq_le e η hη he
  have := le_of_sq_le (-e) η hη (by grind)
  unfold Within at *; grind

theorem Within.round (ha : Within a b E) (hb : Within b 0 B)
    (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η) :
    Within (fl a) b (rounded u η B E) := by
  have h := scalar_error hfl hu hη (show Within a 0 (B+E) by unfold Within at *; grind)
  unfold rounded Within at *; grind

/-! ## FFT output to one squared modulus -/

variable {z w : K × K}

/-- Squaring a bin with absolute error `D` costs at most `D·(2B+D)` before rounding. -/
theorem square_error (hw : Bnd w B) (hz : Bnd (csub z w) D) :
    Within (sq z) (sq w) (D * (2*B+D)) := by
  have hb : Bnd z (D+B) := bnd_congr (bnd_add hz hw) (by
    unfold cadd csub; apply Prod.ext <;> simp only <;> grind)
  have hc := bnd_add hb hw
  let v := cadd z w
  have hv : Bnd (v.1, -v.2) (D+B+B) := by
    refine ⟨hc.1, ?_⟩
    have := hc.2
    change sq v ≤ _ at this
    unfold sq at *; grind
  have h := bnd_cmul hz hv
  have h₁ : 0 ≤ D * (2*B+D) := by have := h.1; grind
  have h₂ : (sq z - sq w)*(sq z - sq w) ≤ (D*(2*B+D))*(D*(2*B+D)) := by
    have h₃ := h.2
    have h₄ := mul_self_nonneg' (cmul (csub z w) (v.1, -v.2)).2
    unfold v at *
    unfold sq cmul csub cadd at *
    grind
  have := le_of_sq_le _ _ h₁ h₂
  have := le_of_sq_le (sq w - sq z) _ h₁ (by grind)
  unfold Within; grind

/-- Two separately rounded squares followed by a rounded addition. -/
def power (fl : K → K) (z : K × K) : K := fl (fl (z.1*z.1) + fl (z.2*z.2))

def powerError (u η B D : K) : K :=
  let e := D * (2*B+D)
  rounded u η (B*B) (e + ((B*B+e)*u + 2*η))

theorem power_error (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η)
    (hw : Bnd w B) (hz : Bnd (csub z w) D) :
    Within (power fl z) (sq w) (powerError u η B D) := by
  have hs := square_error hw hz
  have each (x : K) := scalar_error hfl hu hη
    (show Within (x*x) 0 (x*x) by have := mul_self_nonneg' x; unfold Within; grind)
  have h := (each z.1).add (each z.2)
  have hw' : Within (sq w) 0 (B*B) := by
    have := hw.2; have := sq_nonneg' w; unfold Within; grind
  have hzu := OrderedRing.mul_le_mul_of_nonneg_right
    (show sq z ≤ B*B + D*(2*B+D) by have := hw.2; have := hs.1; grind) hu
  unfold power powerError
  apply Within.round _ hw' hfl hu hη
  unfold Within sq at *
  grind

/-! ## Sequential accumulation and division by the segment count -/

/-- The index counts segments. Even silent ones advance it. -/
def total (add : K → K → K) (f : Nat → K) : Nat → K
  | 0 => 0
  | n+1 => add (total add f n) (f n)

/-- Power::add_power can skip a zero contribution. -/
def Adds (add : K → K → K) (fl : K → K) : Prop :=
  ∀ s p, add s p = fl (s+p) ∨ (p = 0 ∧ add s p = s)

attribute [local instance] Semiring.natCast

theorem total_bound {f : Nat → K} {n : Nat} (hf : ∀ i, i < n → Within (f i) 0 B) :
    Within (total (· + ·) f n) 0 ((n : K)*B) := by
  induction n with
  | zero => unfold Within; simp [total]; grind
  | succ n ih =>
    have h := (ih (fun i hi => hf i (by omega))).add (hf n (by omega))
    rw [total]
    unfold Within at *; grind

/-- Sufficient local allowance for each of the first `n` additions. -/
def allowance (u η N B E : K) : K := 2 * (E + N*B*u + η)

/-- With `2Nu ≤ 1` this allowance covers one more rounded addition. -/
private theorem allowance_step {N i : K} (hu : 0 ≤ u) (hη : 0 ≤ η) (hB : 0 ≤ B)
    (hE : 0 ≤ E) (hi : 0 ≤ i) (hiN : i+1 ≤ N) (hN : 2*N*u ≤ 1) :
    let Q := allowance u η N B E
    rounded u η ((i+1)*B) (i*Q + E) ≤ (i+1)*Q := by
  have hn : 0 ≤ N := by grind
  have hp := OrderedRing.mul_nonneg (OrderedRing.mul_nonneg hn hB) hu
  have hq : E ≤ allowance u η N B E := by unfold allowance; grind
  have hq₀ : 0 ≤ allowance u η N B E := by grind
  have h₁ := OrderedRing.mul_le_mul_of_nonneg_right hiN (OrderedRing.mul_nonneg hB hu)
  have h₂ := OrderedRing.mul_le_mul_of_nonneg_right hiN
    (OrderedRing.mul_nonneg hq₀ hu)
  have h₃ := OrderedRing.mul_le_mul_of_nonneg_right hN hq₀
  have h₄ := OrderedRing.mul_le_mul_of_nonneg_right hq hu
  unfold rounded allowance at *
  grind

/-- A uniform error per segment gives a linear error for the whole sum. -/
theorem total_error {add : K → K → K} {f g : Nat → K} {n : Nat} {N : K}
    (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η) (hadd : Adds add fl)
    (hN : 2*N*u ≤ 1) (hn : (n : K) ≤ N)
    (hg : ∀ i, i < n → Within (g i) 0 B) (hf : ∀ i, i < n → Within (f i) (g i) E) :
    Within (total add f n) (total (· + ·) g n) ((n : K)*allowance u η N B E) := by
  induction n with
  | zero => unfold Within; simp [total]; grind
  | succ n ih =>
    have hc : (n : K)+1 ≤ N := by grind
    have old := ih (by grind) (fun i hi => hg i (by omega)) (fun i hi => hf i (by omega))
    have step := hf n (by omega)
    have hB := (hg n (by omega)).nonneg
    have h₀ := (show 0 ≤ (n : K) from OrderedRing.natCast_nonneg)
    have hq := allowance_step hu hη hB step.nonneg h₀ hc hN
    have hb := total_bound hg
    rw [total] at hb
    have h := old.add step
    rw [total, total]
    rcases hadd (total add f n) (f n) with he|⟨hz,he⟩
    · rw [he]
      exact (h.round hb hfl hu hη).mono (by grind)
    · rw [he]
      have hp := OrderedRing.mul_nonneg (OrderedRing.mul_nonneg (show 0 ≤ N by grind) hB) hu
      have hE := step.nonneg
      unfold Within allowance at *
      grind

/-- Multiplication by the exact reciprocal of the positive count models
the mathematical division before its single rounding. -/
private theorem divide_count {N : K} (hc : 0 ≤ c) (hcN : c*N = 1)
    (h : Within a b (N*E)) : Within (c*a) (c*b) E := by
  have h₁ := OrderedRing.mul_le_mul_of_nonneg_left h.1 hc
  have h₂ := OrderedRing.mul_le_mul_of_nonneg_left h.2 hc
  have h₃ : c*(N*E) = E := by rw [← Semiring.mul_assoc, hcN, Semiring.one_mul]
  unfold Within; grind

/-- Average with uneven powers, including silence. The count is exact. -/
theorem mean_error {add : K → K → K} {f g : Nat → K} {n : Nat}
    (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η) (hadd : Adds add fl)
    (hN : 2*(n : K)*u ≤ 1) (hc : 0 ≤ c) (hcN : c*(n : K) = 1)
    (hg : ∀ i, i < n → Within (g i) 0 B) (hf : ∀ i, i < n → Within (f i) (g i) E) :
    Within (fl (c * total add f n)) (c * total (· + ·) g n)
      (rounded u η B (allowance u η (n : K) B E)) := by
  have h := total_error hfl hu hη hadd hN (Std.le_refl _) hg hf
  have hm := divide_count hc hcN (total_bound hg)
  exact (divide_count hc hcN h).round (by rw [Semiring.mul_zero] at hm; exact hm) hfl hu hη

def meanError (u η N B D : K) : K :=
  rounded u η (B*B) (allowance u η N (B*B) (powerError u η B D))

/-- The Welch mean from an arbitrary number of approximate complex bins.
The exact bin error hypothesis accepts the FFT proof directly. -/
theorem welch_mean_error {add : K → K → K} {x y : Nat → K × K} {n : Nat}
    (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η) (hadd : Adds add fl)
    (hN : 2*(n : K)*u ≤ 1) (hc : 0 ≤ c) (hcN : c*(n : K) = 1)
    (hy : ∀ i, i < n → Bnd (y i) B) (hx : ∀ i, i < n → Bnd (csub (x i) (y i)) D) :
    Within (fl (c * total add (fun i => power fl (x i)) n))
      (c * total (· + ·) (fun i => sq (y i)) n) (meanError u η (n : K) B D) := by
  apply mean_error hfl hu hη hadd hN hc hcN
  · intro i hi
    have := (hy i hi).2
    have := sq_nonneg' (y i)
    unfold Within; grind
  · exact fun i hi => power_error hfl hu hη (hy i hi) (hx i hi)

/-! ## Accumulator::finish -/

/-- A bound for the difference between two nonnegative roots. Near zero, use
`H² ≥ E`. Away from zero a lower bound for the sum of roots gives a sharper choice. -/
theorem root_error {H : K} (ha : 0 ≤ a) (hb : 0 ≤ b) (h : Within (a*a) (b*b) E)
    (hH : 0 ≤ H) (hchoice : E ≤ H*H ∨ E ≤ H*(a+b)) : Within a b H := by
  have h₁ : (a-b)*(a-b) ≤ H*H := by
    have := OrderedRing.mul_nonneg ha hb
    rcases hchoice with hsq | hsum
    · rcases (Std.le_total : a ≤ b ∨ b ≤ a) with hle | hle
      · have := OrderedRing.mul_le_mul_of_nonneg_left hle ha
        unfold Within at h; grind
      · have := OrderedRing.mul_le_mul_of_nonneg_left hle hb
        unfold Within at h; grind
    · by_cases hp : 0 < a+b
      · have h₂ : a-b ≤ H := by
          apply Std.not_lt.mp
          intro hlt
          have := OrderedRing.mul_pos (show 0 < a-b-H by grind) hp
          unfold Within at h; grind
        have h₃ : b-a ≤ H := by
          apply Std.not_lt.mp
          intro hlt
          have := OrderedRing.mul_pos (show 0 < b-a-H by grind) hp
          unfold Within at h; grind
        have := OrderedRing.mul_nonneg (show 0 ≤ H-(a-b) by grind) (show 0 ≤ H+(a-b) by grind)
        grind
      · have := mul_self_nonneg' H
        have za : a = 0 := by grind
        have zb : b = 0 := by grind
        rw [za, zb]; grind
  have := le_of_sq_le (a-b) _ hH h₁
  have := le_of_sq_le (b-a) _ hH (by grind)
  unfold Within; grind

/-- If the exact quotient is `q` and the computed denominator has exact
reciprocal `c`, its perturbation contributes `c·Q·F` before division rounds. -/
theorem quotient_error {den den' q Q : K}
    (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η)
    (hn : Within a (q * den) E) (hd : Within den' den F) (hq : Within q 0 Q)
    (hc : 0 ≤ c) (hrec : c*den' = 1) :
    Within (fl (c*a)) q (rounded u η Q (c*(E+Q*F))) := by
  have hdq := abs_mul hq (show Within (den'-den) 0 F by unfold Within at *; grind)
  have he : Within (a-q*den') 0 (E+Q*F) := by unfold Within at *; grind
  have hp := abs_mul (show Within c 0 c by unfold Within; grind) he
  have hcancel : c * (q*den') = q := by
    have : c * (q*den') = (c*den') * q := by grind
    rw [this, hrec, Semiring.one_mul]
  apply Within.round _ hq hfl hu hη
  unfold Within at *; grind

def scaledError (u η c Q G E F J : K) : K :=
  let v := rounded u η Q (c*(E+Q*F))
  rounded u η (Q*G) (v*(G+J)+Q*J)

/-- Common final division and multiplication. Use the mean and rate times
window energy for PSD, the rounded root and window sum for amplitude or RMS.
The factor may itself be approximate, in particular the interior RMS factor. -/
theorem scaling_error {den den' q Q g g' G J : K}
    (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η)
    (hn : Within a (q * den) E) (hd : Within den' den F) (hq : Within q 0 Q)
    (hc : 0 ≤ c) (hrec : c*den' = 1) (hg : Within g' g J) (hG : Within g 0 G) :
    Within (fl (fl (c*a) * g')) (q*g) (scaledError u η c Q G E F J) :=
  ((quotient_error hfl hu hη hn hd hq hc hrec).mul hg hq hG).round (abs_mul hq hG) hfl hu hη

/-- For nonnegative roots `a` (input to sqrt rounding) and `q*den`
(reference), compose the root bound with the actual division then multiplication.
DC and Nyquist take `g = 1`. Interior bins use `2` or the exact square root of two. -/
theorem magnitude_error {den den' q Q g g' G J H R : K}
    (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η)
    (ha : 0 ≤ a) (hb : 0 ≤ q*den) (h : Within (a*a) ((q*den)*(q*den)) E)
    (hH : 0 ≤ H) (hchoice : E ≤ H*H ∨ E ≤ H*(a+q*den)) (hr : Within (q*den) 0 R)
    (hd : Within den' den F) (hq : Within q 0 Q)
    (hc : 0 ≤ c) (hrec : c*den' = 1) (hg : Within g' g J) (hG : Within g 0 G) :
    Within (fl (fl (c * fl a) * g')) (q*g)
      (scaledError u η c Q G (rounded u η R H) F J) :=
  scaling_error hfl hu hη ((root_error ha hb h hH hchoice).round hr hfl hu hη)
    hd hq hc hrec hg hG

/-! ## Gain and energy of a window -/

/-- Error in one rounded square of a tap. -/
def tapError (u η W J : K) : K := rounded u η (W*W) (J*(W+J) + W*J)

/-- The two sums in `Accumulator::finish` have different errors. This also
covers windows with negative coefficients. -/
theorem window_sums {add : K → K → K} {x y : Nat → K} {n : Nat} {W J : K}
    (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η) (hadd : Adds add fl)
    (hN : 2*(n : K)*u ≤ 1) (hy : ∀ i, i < n → Within (y i) 0 W)
    (hx : ∀ i, i < n → Within (x i) (y i) J) :
    Within (total add x n) (total (· + ·) y n) ((n : K)*allowance u η (n : K) W J) ∧
    Within (total add (fun i => fl (x i * x i)) n) (total (· + ·) (fun i => y i * y i) n)
      ((n : K)*allowance u η (n : K) (W*W) (tapError u η W J)) := by
  refine ⟨total_error hfl hu hη hadd hN (Std.le_refl _) hy hx, ?_⟩
  apply total_error hfl hu hη hadd hN (Std.le_refl _)
  · exact fun i hi => abs_mul (hy i hi) (hy i hi)
  · intro i hi
    have h := hx i hi
    have h' := hy i hi
    exact (h.mul h h' h').round (abs_mul h' h') hfl hu hη

/-- PSD uses the rounded product of the exact sample rate and the computed
energy. Its reciprocal represents exact division before rounding. -/
theorem psd_error {s s' rate q Q g G R : K}
    (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η)
    (hn : Within a (q * (rate*s)) E) (hs : Within s' s F) (hr : 0 ≤ rate)
    (hd : Within (rate*s) 0 R) (hq : Within q 0 Q)
    (hc : 0 ≤ c) (hrec : c*fl (rate*s') = 1) (hG : Within g 0 G) :
    Within (fl (fl (c*a) * g)) (q*g)
      (scaledError u η c Q G E (rounded u η R (rate*F)) 0) := by
  have h₁ := OrderedRing.mul_le_mul_of_nonneg_left hs.1 hr
  have h₂ := OrderedRing.mul_le_mul_of_nonneg_left hs.2 hr
  have hp : Within (rate*s') (rate*s) (rate*F) := by unfold Within; grind
  exact scaling_error hfl hu hη hn (hp.round hd hfl hu hη) hq hc hrec
    (by unfold Within; grind) hG

/-! ## Fitted trend and window at a single sample -/

/-- The fitted mean offset and slope arrive with their own error bounds.
The base (origin) and the position relative to the midpoint are exact. -/
def sample (fl : K → K) (x base mean slope t w : K) : K :=
  fl (fl (fl (fl (x - base) - mean) - fl (slope*t)) * w)

def sampleError (u η S T W M L J : K) : K :=
  let center := rounded u η S (rounded u η S 0 + M)
  let slope := rounded u η S (L*T)
  let trend := rounded u η S (center+slope)
  rounded u η (S*W) (trend*(W+J) + S*J)

/-- Forward error through the arithmetic of `detrend_window`, conditional on
the quality of the fitted coefficients and window, including signed taps. -/
theorem sample_error {x base mean mean' slope slope' t w w' S T W M L J : K}
    (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η)
    (hm : Within mean' mean M) (hs : Within slope' slope L) (hw : Within w' w J)
    (ht : Within t 0 T) (hW : Within w 0 W)
    (hx : Within (x-base) 0 S) (hc : Within (x-base-mean) 0 S)
    (hl : Within (slope*t) 0 S) (hd : Within (x-base-mean-slope*t) 0 S) :
    Within (sample fl x base mean' slope' t w') ((x-base-mean-slope*t)*w)
      (sampleError u η S T W M L J) := by
  have h₀ : Within (x-base) (x-base) 0 := by unfold Within; grind
  have h₁ := (((h₀.round hx hfl hu hη).sub hm).round hc hfl hu hη)
  have he := abs_mul (show Within (slope'-slope) 0 L by unfold Within at *; grind) ht
  have h₂ : Within (slope'*t) (slope*t) (L*T) := by unfold Within at *; grind
  have h₃ := (h₁.sub (h₂.round hl hfl hu hη)).round hd hfl hu hη
  exact (h₃.mul hw hd hW).round (abs_mul hd hW) hfl hu hη

/-- Turn the real sample error into the FFT input hypothesis with zero imaginary part. -/
theorem Within.real_input (h : Within a b E) : Bnd (csub (a, 0) (b, 0)) E := by
  refine ⟨h.nonneg, ?_⟩
  have := OrderedRing.mul_nonneg (show 0 ≤ E-(a-b) by unfold Within at *; grind)
    (show 0 ≤ E+(a-b) by unfold Within at *; grind)
  unfold sq csub; grind

/-! ## From prepared segments through the FFT to the mean power -/

open Morlet.Fft

/-- Per-bin error for `n` segments of length `2^m` with common, fixed units.
The reference transform uses exact butterflies and unit twiddles. Choose
powers of a unit root satisfying the forward half-turn for the DFT. -/
theorem fft_mean_error {add : K → K → K} {n m k : Nat} {r τ M L H : K}
    (hfl : RoundModel fl u η) (hu : 0 ≤ u) (hη : 0 ≤ η) (hadd : Adds add fl)
    (hN : 2*(n : K)*u ≤ 1) (hc : 0 ≤ c) (hcN : c*(n : K) = 1)
    (hr : 0 ≤ r) (hr2 : 2 ≤ r*r) (hτ : 0 ≤ τ) (hM : 0 ≤ M) (hE : 0 ≤ E)
    (hL : 0 ≤ L) (hH : 0 ≤ H)
    (h₁ : (cA u r τ - 2) * (m : K) * L + cB u r τ ≤ 2 * L)
    (h₂ : (cA u r τ - 2) * (m : K) * H + cC u η r ≤ 2 * H)
    (wt ct : Nat → K × K) (hw : ∀ j, j < 2 ^ m / 2 → sq (wt j) = 1)
    (ht : ∀ j, j < 2 ^ m / 2 → Bnd (csub (ct j) (wt j)) τ)
    (x y : Nat → Arr (K × K))
    (hy : ∀ i, i < n → ∀ t, t < 2^m → Bnd (y i t) M)
    (hx : ∀ i, i < n → ∀ t, t < 2^m → Bnd (csub (x i t) (y i t)) E)
    (hk : k < 2^m) :
    let N := (2 : K)^m
    let D := N * ((m : K) * (L * (M+E) + H)) + N * E
    let z := fun i => fftNew (compBf fl) ct m (FftDft.bitrev m) id (x i) k
    let w := fun i => fftNew exactBf wt m (FftDft.bitrev m) id (y i) k
    Within (fl (c * total add (fun i => power fl (z i)) n))
      (c * total (· + ·) (fun i => sq (w i)) n) (meanError u η (n : K) (N*M) D) := by
  dsimp only
  apply welch_mean_error hfl hu hη hadd hN hc hcN
  · intro i hi
    exact (run_error hfl hu hη hr hr2 M wt ct m hw ht (FftDft.bitrev m (y i))
      (fun j _ => hy i hi _ (FftDft.rev_lt m j)) k hk).2
  · intro i hi
    have hz (t : Nat) (ht' : t < 2^m) : Bnd (x i t) (M+E) := by
      exact bnd_congr (bnd_add (hy i hi t ht') (hx i hi t ht')) (by
        unfold cadd csub; apply Prod.ext <;> simp only <;> grind)
    have h₃ := fft_error_closed hfl hu hη hr hr2 hτ (M+E) L H (by grind) hL hH
      wt ct m h₁ h₂ hw ht (x i) hz k hk
    have h₄ := exact_stability m wt hw E (x i) (y i) (hx i hi) k hk
    apply bnd_congr (bnd_add h₃ h₄)
    unfold cadd csub FftDft.bitrev
    apply Prod.ext <;> simp only <;> grind

end Morlet.WelchError
