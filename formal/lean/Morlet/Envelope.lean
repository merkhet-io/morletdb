import Std

/-! Exact rational model of overlap dot products and envelope candidate selection.
This does not model float32/float64 rounding or establish the screener's error bound. -/
namespace Morlet.Envelope

def dot : List Rat → List Rat → Rat
  | x :: xs, y :: ys => x * y + dot xs ys
  | _, _ => 0

theorem dot_comm (q g : List Rat) : dot q g = dot g q := by
  induction q generalizing g with
  | nil => cases g <;> rfl
  | cons x xs ih =>
    cases g with
    | nil => rfl
    | cons y ys => simp only [dot, Rat.mul_comm x y, ih]

/-- Zero lag, then both signs of each additional lag. `dot` stops at the overlap. -/
def bestThrough (q g : List Rat) : Nat → Rat
  | 0 => dot q g
  | l + 1 => max (bestThrough q g l) (max (dot (q.drop (l + 1)) g) (dot (g.drop (l + 1)) q))

/-- The denominator is the full envelope length, not the overlap length. -/
def distance (q g : List Rat) (lag : Nat) : Rat :=
  1 - bestThrough q g lag / (q.length : Rat)

theorem bestThrough_symmetric (q g : List Rat) (lag : Nat) :
    bestThrough q g lag = bestThrough g q lag := by
  induction lag with
  | zero => exact dot_comm q g
  | succ l ih => simp only [bestThrough, ih]; grind

theorem distance_symmetric (q g : List Rat) (lag : Nat) (hlen : q.length = g.length) :
    distance q g lag = distance g q lag := by
  simp only [distance, bestThrough_symmetric q g, hlen]

theorem bestThrough_step (q g : List Rat) (lag : Nat) :
    bestThrough q g lag ≤ bestThrough q g (lag + 1) := by
  simp only [bestThrough]; grind

theorem bestThrough_monotone (q g : List Rat) (a b : Nat) (h : a ≤ b) :
    bestThrough q g a ≤ bestThrough q g b := by
  induction b with
  | zero =>
    have : a = 0 := by omega
    subst a
    exact Rat.le_refl
  | succ b ih =>
    by_cases hab : a ≤ b
    · exact Rat.le_trans (ih hab) (bestThrough_step q g b)
    · have : a = b + 1 := by omega
      subst a
      exact Rat.le_refl

/-- Every permitted positive lag participates in the maximum. -/
theorem lag_sum_le_best (q g : List Rat) (l limit : Nat) (h : l ≤ limit) :
    dot (q.drop l) g ≤ bestThrough q g limit := by
  have at_l : dot (q.drop l) g ≤ bestThrough q g l := by
    cases l with
    | zero => simp [bestThrough]
    | succ k => simp only [bestThrough]; grind
  exact Rat.le_trans at_l (bestThrough_monotone q g l limit h)

/-- A bound for both signs of every allowed lag bounds their maximum. -/
theorem bestThrough_upper (q g : List Rat) (limit : Nat) (bound : Rat)
    (hp : ∀ l, l ≤ limit → dot (q.drop l) g ≤ bound)
    (hn : ∀ l, l ≤ limit → dot (g.drop l) q ≤ bound) :
    bestThrough q g limit ≤ bound := by
  induction limit with
  | zero => simpa [bestThrough] using hp 0 (by omega)
  | succ k ih =>
    have prev := ih (fun l h => hp l (by omega)) (fun l h => hn l (by omega))
    have pos := hp (k + 1) (by omega)
    have neg := hn (k + 1) (by omega)
    simp only [bestThrough]
    grind

theorem score_antitone (a b n : Rat) (h : a ≤ b) (hn : 0 < n) :
    1 - b / n ≤ 1 - a / n := by
  have hi : 0 ≤ n⁻¹ := Rat.le_of_lt (Rat.inv_pos.mpr hn)
  have hm := Rat.mul_le_mul_of_nonneg_right h hi
  simp only [Rat.div_def]
  grind

/-- Enlarging the allowed lag set cannot worsen the exact rational distance. -/
theorem distance_antitone (q g : List Rat) (a b : Nat) (hab : a ≤ b)
    (hn : 0 < (q.length : Rat)) : distance q g b ≤ distance q g a := by
  exact score_antitone _ _ _ (bestThrough_monotone q g a b hab) hn

/-- Abstract error-bound contract. Proving that Rust computes these bounds is a separate obligation. -/
structure Bounds (ι : Type) where
  exactScore : ι → Rat
  lower : ι → Rat
  upper : ι → Rat
  lower_valid : ∀ i, lower i ≤ exactScore i
  upper_valid : ∀ i, exactScore i ≤ upper i

/-- Every threshold witness is strictly closer than a rejected candidate. -/
theorem rejected_has_better_witnesses {ι : Type} (b : Bounds ι) {m : Nat}
    (w : Fin m → ι) (threshold : Rat) (hw : ∀ j, b.upper (w j) ≤ threshold)
    (candidate : ι) (rejected : threshold < b.lower candidate) :
    ∀ j, b.exactScore (w j) < b.exactScore candidate := by
  intro j
  have h₁ := b.upper_valid (w j)
  have h₂ := hw j
  have h₃ := b.lower_valid candidate
  grind

/-- Tie-inclusive top-m: fewer than m distinct candidates have strictly better exact scores. -/
def InTop (score : ι → Rat) (m : Nat) (candidate : ι) : Prop :=
  ∀ w : Fin m → ι, (∀ a b, w a = w b → a = b) → ¬ (∀ j, score (w j) < score candidate)

/-- The modeled screener retains equality at the pruning threshold. -/
def Kept (b : Bounds ι) (candidate : ι) (threshold : Rat) : Prop :=
  b.lower candidate ≤ threshold

/-- With m distinct valid upper-bound witnesses, retaining lower ≤ threshold keeps every top-m item. -/
theorem top_kept {ι : Type} (b : Bounds ι) {m : Nat} (w : Fin m → ι)
    (distinct : ∀ a c, w a = w c → a = c) (threshold : Rat)
    (hw : ∀ j, b.upper (w j) ≤ threshold) (candidate : ι)
    (top : InTop b.exactScore m candidate) : Kept b candidate threshold := by
  change b.lower candidate ≤ threshold
  by_cases h : b.lower candidate ≤ threshold
  · exact h
  · have rejected : threshold < b.lower candidate := by grind
    exact False.elim (top w distinct (rejected_has_better_witnesses b w threshold hw candidate rejected))

/-- Equality is deliberately retained; pruning with ≥ instead of > could discard tied answers. -/
theorem threshold_tie_kept {ι : Type} (b : Bounds ι) (candidate : ι) (threshold : Rat)
    (h : b.lower candidate = threshold) : Kept b candidate threshold := by
  unfold Kept
  grind

end Morlet.Envelope
