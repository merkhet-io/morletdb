import Morlet.Codec
import Morlet.Envelope

namespace Morlet.Examples
open Envelope

-- These concrete cases pin the intended denominator and the zero-variance convention.
example : distance [-1, 1] [-1, 1] 0 = 0 := by
  simp [distance, bestThrough, dot] <;> grind
example : distance [0, 1] [1, 0] 1 = (1 / 2 : Rat) := by
  simp [distance, bestThrough, dot] <;> grind
example : distance [0, 0] [0, 0] 0 = 1 := by
  simp [distance, bestThrough, dot] <;> grind
-- Unnormalized envelopes need not have distances in [0,2].
example : distance [2, 2] [2, 2] 0 = -3 := by
  simp [distance, bestThrough, dot] <;> grind

end Morlet.Examples
