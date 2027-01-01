import Morlet.Codec
import Morlet.Envelope
import Morlet.Readback

namespace Morlet.Examples
open Envelope

-- These concrete cases pin the intended denominator and the zero dot-product case.
example : distance [-1, 1] [-1, 1] 0 = 0 := by
  simp [distance, bestThrough, dot] <;> grind
example : distance [0, 1] [1, 0] 1 = (1 / 2 : Rat) := by
  simp [distance, bestThrough, dot] <;> grind
example : distance [0, 0] [0, 0] 0 = 1 := by
  simp [distance, bestThrough, dot] <;> grind
-- Unnormalized envelopes need not have distances in [0,2].
example : distance [2, 2] [2, 2] 0 = -3 := by
  simp [distance, bestThrough, dot] <;> grind

open Readback in
-- [1, 4) crosses a raw chunk, a float chunk, and a grid chunk. The bytes
-- distinguish -0.0 from +0.0 and exclude the sample at the upper endpoint.
example :
    (readEncoded ([
      Chunk.raw [0x3ff0000000000000, 0x8000000000000000],
      Chunk.float (fun _ => 0) [0],
      Chunk.grid (fun _ => 0) (fun _ => 0) (fun _ => 0)
        [(1, 0x4000000000000000), (2, 0x4008000000000000)]
    ].map encodeChunk) 1 4).map (·.flatMap littleEndian) =
      some ([0, 0, 0, 0, 0, 0, 0, 128] ++ [0, 0, 0, 0, 0, 0, 0, 0] ++
        [0, 0, 0, 0, 0, 0, 0, 64]) := by
  decide

end Morlet.Examples
