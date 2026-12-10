import Std

/-! Models of Grizzbit's wrapping 64-bit arithmetic. No floating-point arithmetic is performed here. -/
namespace Morlet.Codec
abbrev Word := BitVec 64

def orderedBits (bits : Word) : Word :=
  if bits.msb then -(bits &&& 0x7fffffffffffffff) - 1 else bits

def floatBitsFromOrdered (o : Word) : Word :=
  if o.msb then (-(o + 1)) ||| 0x8000000000000000 else o

def zigzag (v : Word) : Word := (v <<< 1) ^^^ (v.sshiftRight 63)
def unzigzag (u : Word) : Word := (u >>> 1) ^^^ -(u &&& 1)

theorem orderedBits_left_inverse (x : Word) : floatBitsFromOrdered (orderedBits x) = x := by
  unfold floatBitsFromOrdered orderedBits
  simp only [Word] at *
  bv_decide

theorem orderedBits_right_inverse (x : Word) : orderedBits (floatBitsFromOrdered x) = x := by
  unfold floatBitsFromOrdered orderedBits
  simp only [Word] at *
  bv_decide

theorem zigzag_left_inverse (x : Word) : unzigzag (zigzag x) = x := by
  unfold zigzag unzigzag
  simp only [Word] at *
  bv_decide

theorem zigzag_right_inverse (x : Word) : zigzag (unzigzag x) = x := by
  unfold zigzag unzigzag
  simp only [Word] at *
  bv_decide

theorem residual_inverse (x prediction : Word) : prediction + (x - prediction) = x := by
  simp only [Word] at *
  bv_decide

/-- Independent of how the grid value was computed, provided both sides use identical bits. -/
theorem correction_restores_bits (sample grid : Word) :
    floatBitsFromOrdered (orderedBits grid + (orderedBits sample - orderedBits grid)) = sample := by
  rw [residual_inverse, orderedBits_left_inverse]

theorem signed_zeros_distinct : orderedBits 0 ≠ orderedBits 0x8000000000000000 := by decide

/-- Newest value first. Any deterministic predictor can be substituted, including fixed-order or LPC. -/
def encodeResiduals (predict : List Word → Word) (history : List Word) : List Word → List Word
  | [] => []
  | x :: xs => zigzag (x - predict history) :: encodeResiduals predict (x :: history) xs

def decodeResiduals (predict : List Word → Word) (history : List Word) : List Word → List Word
  | [] => []
  | r :: rs =>
    let x := predict history + unzigzag r
    x :: decodeResiduals predict (x :: history) rs

/-- Unbounded stream length; no bound on predictor order or on wrapping intermediate values. -/
theorem residual_stream_roundtrip (predict : List Word → Word) (xs history : List Word) :
    decodeResiduals predict history (encodeResiduals predict history xs) = xs := by
  induction xs generalizing history with
  | nil => rfl
  | cons x xs ih =>
    simp only [encodeResiduals, decodeResiduals, zigzag_left_inverse, residual_inverse]
    rw [ih]

/-- Composition over raw IEEE-754 words, including both zeros and every NaN payload.
This is the arithmetic pipeline, not the serialized Grizzbit chunk format. -/
theorem float_word_stream_roundtrip (predict : List Word → Word) (xs : List Word) :
    (decodeResiduals predict [] (encodeResiduals predict [] (xs.map orderedBits))).map
      floatBitsFromOrdered = xs := by
  rw [residual_stream_roundtrip, List.map_map]
  simp [Function.comp_def, orderedBits_left_inverse]

end Morlet.Codec
